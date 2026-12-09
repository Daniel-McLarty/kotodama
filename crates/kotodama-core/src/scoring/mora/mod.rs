// SPDX-License-Identifier: MPL-2.0

mod ctc;
mod kana;

#[cfg(test)]
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::fmt;

use anyhow::{Result, bail};
use chrono::{DateTime, Utc};

use crate::anki::reader::extract_kana_reading_from_anki_text;
use crate::audio::dsp;
#[cfg(test)]
use crate::models::KanaStats;
use crate::models::{
    AnkiCard, CanonicalUtterance, CtcLogitsMatrix, DecodedAudio, DerivedMoraUnit, MoraAttempt,
    MoraEvaluation, MoraScoreRequest, MoraTargetResolution, MoraTimeSpan, PracticeTargetClip,
    ReferenceMoraAlignment,
};
use crate::scoring::g2p;

use ctc::{
    build_mora_time_spans, compute_frame_log_softmax, greedy_ctc_decode,
    score_ctc_logits_with_plan, validate_ctc_matrix, viterbi_forced_align_units,
};
use kana::{are_kana_equivalent, is_devoicing_environment, is_vowel_symbol, kana_to_openjtalk_phonemes};

pub(crate) use kana::{is_acceptable_pitch_devoicing, phonemes_to_kana};
pub use kana::{mora_equivalence_rule, normalize_to_hiragana, segment_kana_into_morae};

const TARGET_SAMPLE_RATE_HZ: u32 = 16_000;
const EDGE_SILENCE_PAD_MS: u64 = 150;

/// Pluggable boundary for Japanese mora pronunciation classifiers (CTC ONNX or test backends).
pub trait MoraScorer: Send + Sync {
    /// Returns a human-readable identifier for this scorer backend.
    fn name(&self) -> &'static str;

    /// Evaluates a user audio recording against the target kana or canonical G2P sequence.
    fn score_morae(&self, request: &MoraScoreRequest) -> Result<MoraEvaluation>;

    /// Aligns `audio` to `target_kana_sequence` via forced alignment, returning per-mora time spans.
    fn align_morae(
        &self,
        _target_kana_sequence: &str,
        _audio: &DecodedAudio,
        _is_sentence: bool,
    ) -> Result<Option<Vec<MoraTimeSpan>>> {
        Ok(None)
    }

    /// Aligns `audio` to a `jpreprocess` [`CanonicalUtterance`] via forced alignment.
    fn align_canonical_morae(
        &self,
        canonical: &CanonicalUtterance,
        audio: &DecodedAudio,
        is_sentence: bool,
    ) -> Result<Option<Vec<MoraTimeSpan>>> {
        self.align_morae(&canonical.canonical_kana, audio, is_sentence)
    }

    /// Derives target sentence morae and aligned spans directly from native reference `audio` via CTC.
    fn derive_reference_mora_target(
        &self,
        _audio: &DecodedAudio,
    ) -> Result<Option<ReferenceMoraAlignment>> {
        Ok(None)
    }

    /// Aligns `audio` to reference-derived `target_mora_units` via forced alignment.
    fn align_derived_morae(
        &self,
        _target_mora_units: &[DerivedMoraUnit],
        _audio: &DecodedAudio,
        _is_sentence: bool,
    ) -> Result<Option<Vec<MoraTimeSpan>>> {
        Ok(None)
    }
}

/// Acoustic phoneme recognition backend producing frame-level CTC logits for Japanese speech.
pub trait PhonemeCtcBackend: Send + Sync {
    /// Returns a human-readable identifier for this phoneme CTC backend.
    fn name(&self) -> &'static str;

    /// Runs CTC inference over 16 kHz mono audio samples (`[-1.0, 1.0]`) and returns frame logits.
    fn infer_logits(&self, mono_16khz: &[f32]) -> Result<CtcLogitsMatrix>;
}

/// Japanese phoneme CTC LLR-GOP mora pronunciation scorer backed by a [`PhonemeCtcBackend`].
pub struct PhonemeCtcMoraScorer<B: PhonemeCtcBackend> {
    backend: B,
}

impl<B: PhonemeCtcBackend> fmt::Debug for PhonemeCtcMoraScorer<B> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PhonemeCtcMoraScorer")
            .field("backend", &self.backend.name())
            .finish()
    }
}

impl<B: PhonemeCtcBackend> PhonemeCtcMoraScorer<B> {
    /// Wraps `backend` into a [`MoraScorer`] that resamples, silence-pads, and scores CTC logits.
    pub fn new(backend: B) -> Self {
        Self { backend }
    }

    #[cfg(test)]
    fn backend(&self) -> &B {
        &self.backend
    }

    fn infer_padded_ctc_logits(&self, audio: &DecodedAudio) -> Result<(CtcLogitsMatrix, f32)> {
        if audio.sample_rate == 0 || audio.channels == 0 {
            bail!("Audio buffer must have positive sample rate and channel count");
        }
        let mono = audio.to_mono();
        if mono.is_empty() {
            bail!("Audio buffer contains no samples for phoneme CTC alignment");
        }
        let audio_duration_ms = (mono.len() as f32 * 1000.0) / audio.sample_rate as f32;
        let mono_16k = dsp::resample_mono(&mono, audio.sample_rate, TARGET_SAMPLE_RATE_HZ)?;
        let padded = dsp::pad_silence(&mono_16k, TARGET_SAMPLE_RATE_HZ, EDGE_SILENCE_PAD_MS);
        let logits = self.backend.infer_logits(&padded)?;
        Ok((logits, audio_duration_ms))
    }

    fn align_with_plan(
        &self,
        audio: &DecodedAudio,
        build_plan: impl FnOnce(&HashMap<&str, usize>) -> Result<(Vec<TargetPhonemeUnit>, Vec<MoraPlan>)>,
    ) -> Result<Option<Vec<MoraTimeSpan>>> {
        let (logits, audio_duration_ms) = self.infer_padded_ctc_logits(audio)?;
        if logits.frames == 0 {
            return Ok(None);
        }
        validate_ctc_matrix(&logits)?;
        let token_index = build_token_index(&logits.vocab);
        let (units, mora_plans) = build_plan(&token_index)?;
        let (log_probs, _) = compute_frame_log_softmax(&logits);
        let unit_spans = viterbi_forced_align_units(
            logits.frames,
            logits.vocab_size,
            logits.blank_id,
            &log_probs,
            &units,
        );
        Ok(Some(build_mora_time_spans(
            &mora_plans,
            &units,
            &unit_spans,
            logits.frames,
            audio_duration_ms,
            EDGE_SILENCE_PAD_MS as f32,
        )))
    }
}

impl<B: PhonemeCtcBackend> MoraScorer for PhonemeCtcMoraScorer<B> {
    fn name(&self) -> &'static str {
        self.backend.name()
    }

    fn score_morae(&self, request: &MoraScoreRequest) -> Result<MoraEvaluation> {
        let (logits, audio_duration_ms) = self.infer_padded_ctc_logits(&request.user_audio)?;
        validate_ctc_matrix(&logits)?;
        let token_index = build_token_index(&logits.vocab);

        let (units, mora_plans) = if let Some(derived_units) = request
            .target_mora_units
            .as_deref()
            .filter(|units| !units.is_empty())
        {
            build_derived_phoneme_plan(derived_units, &token_index)?
        } else if let Some(canonical) = request
            .canonical_utterance
            .as_ref()
            .filter(|c| !c.morae.is_empty())
        {
            build_canonical_phoneme_plan(canonical, &token_index)?
        } else {
            let morae = segment_kana_into_morae(&request.target_kana_sequence);
            if morae.is_empty() {
                bail!("Target kana sequence contains no scorable morae");
            }
            build_target_phoneme_plan(&morae, &token_index, request.is_sentence)?
        };

        score_ctc_logits_with_plan(
            request.card_id,
            &logits,
            &token_index,
            &units,
            &mora_plans,
            request.recorded_at,
            self.name(),
            Some((audio_duration_ms, EDGE_SILENCE_PAD_MS as f32)),
            Some(&request.user_audio),
        )
    }

    fn align_morae(
        &self,
        target_kana_sequence: &str,
        audio: &DecodedAudio,
        is_sentence: bool,
    ) -> Result<Option<Vec<MoraTimeSpan>>> {
        let morae = segment_kana_into_morae(target_kana_sequence);
        if morae.is_empty() {
            return Ok(None);
        }
        self.align_with_plan(audio, |token_index| {
            build_target_phoneme_plan(&morae, token_index, is_sentence)
        })
    }

    fn align_canonical_morae(
        &self,
        canonical: &CanonicalUtterance,
        audio: &DecodedAudio,
        _is_sentence: bool,
    ) -> Result<Option<Vec<MoraTimeSpan>>> {
        if canonical.morae.is_empty() {
            return Ok(None);
        }
        self.align_with_plan(audio, |token_index| {
            build_canonical_phoneme_plan(canonical, token_index)
        })
    }

    fn derive_reference_mora_target(
        &self,
        audio: &DecodedAudio,
    ) -> Result<Option<ReferenceMoraAlignment>> {
        let (logits, audio_duration_ms) = self.infer_padded_ctc_logits(audio)?;
        if logits.frames == 0 {
            return Ok(None);
        }
        validate_ctc_matrix(&logits)?;
        let (log_probs, probs) = compute_frame_log_softmax(&logits);
        let decoded = greedy_ctc_decode(&logits, &probs);
        if decoded.is_empty() {
            return Ok(None);
        }
        let derived_units = group_ctc_phonemes_into_mora_units(&decoded);
        if derived_units.is_empty() {
            return Ok(None);
        }
        let token_index = build_token_index(&logits.vocab);
        let (units, mora_plans) = build_derived_phoneme_plan(&derived_units, &token_index)?;
        let unit_spans = viterbi_forced_align_units(
            logits.frames,
            logits.vocab_size,
            logits.blank_id,
            &log_probs,
            &units,
        );
        let mora_spans = build_mora_time_spans(
            &mora_plans,
            &units,
            &unit_spans,
            logits.frames,
            audio_duration_ms,
            EDGE_SILENCE_PAD_MS as f32,
        );
        Ok(Some(ReferenceMoraAlignment {
            mora_spans,
            derived_mora_units: Some(derived_units),
        }))
    }

    fn align_derived_morae(
        &self,
        target_mora_units: &[DerivedMoraUnit],
        audio: &DecodedAudio,
        _is_sentence: bool,
    ) -> Result<Option<Vec<MoraTimeSpan>>> {
        if target_mora_units.is_empty() {
            return Ok(None);
        }
        self.align_with_plan(audio, |token_index| {
            build_derived_phoneme_plan(target_mora_units, token_index)
        })
    }
}

#[derive(Debug, Clone)]
pub(super) struct TargetPhonemeUnit {
    canonical_symbol: String,
    allowed_ids: Vec<usize>,
    is_vowel: bool,
    is_devoicable_vowel: bool,
    is_long_vowel_unit: bool,
    is_assimilated_n: bool,
}

#[derive(Debug, Clone)]
pub(super) struct MoraPlan {
    kana: String,
    unit_range: std::ops::Range<usize>,
    is_devoicing_env: bool,
    is_long_vowel_continuation: bool,
    is_geminate: bool,
    next_onset_is_stop_or_affricate: bool,
}

/// Resolves the scorable Japanese kana sequence and canonical G2P target for `card` under `clip`.
pub fn resolve_card_mora_target(card: &AnkiCard, clip: PracticeTargetClip) -> MoraTargetResolution {
    let is_sentence = clip == PracticeTargetClip::Sentence;
    if let Ok(Some(canonical)) = g2p::resolve_canonical_card_target(card, clip)
        && !canonical.morae.is_empty()
    {
        return MoraTargetResolution::Ready {
            kana: canonical.canonical_kana.clone(),
            is_sentence,
            canonical: Some(canonical),
        };
    }

    if clip == PracticeTargetClip::Word {
        let extracted = extract_kana_reading_from_anki_text(&card.kana);
        let fallback = if extracted.trim().is_empty() {
            card.kana.trim().to_string()
        } else {
            extracted
        };
        return MoraTargetResolution::Ready {
            kana: fallback,
            is_sentence: false,
            canonical: None,
        };
    }

    MoraTargetResolution::DeriveFromReferenceAudio {
        sentence_text: card.sentence.clone().unwrap_or_default(),
    }
}

/// Scores precomputed CTC phoneme logits against `target_kana_sequence`.
pub fn score_ctc_logits_for_morae(
    card_id: i64,
    target_kana_sequence: &str,
    matrix: &CtcLogitsMatrix,
    recorded_at: DateTime<Utc>,
    scorer_name: &str,
) -> Result<MoraEvaluation> {
    let morae = segment_kana_into_morae(target_kana_sequence);
    if morae.is_empty() {
        bail!("Target kana sequence contains no scorable morae");
    }
    validate_ctc_matrix(matrix)?;
    let token_index = build_token_index(&matrix.vocab);
    let (units, mora_plans) = build_target_phoneme_plan(&morae, &token_index, false)?;
    score_ctc_logits_with_plan(
        card_id,
        matrix,
        &token_index,
        &units,
        &mora_plans,
        recorded_at,
        scorer_name,
        None,
        None,
    )
}

/// Scores precomputed CTC phoneme logits directly against a `jpreprocess` [`CanonicalUtterance`].
pub fn score_ctc_logits_for_canonical(
    card_id: i64,
    canonical: &CanonicalUtterance,
    matrix: &CtcLogitsMatrix,
    recorded_at: DateTime<Utc>,
    scorer_name: &str,
) -> Result<MoraEvaluation> {
    if canonical.morae.is_empty() {
        bail!("Canonical utterance contains no scorable morae");
    }
    validate_ctc_matrix(matrix)?;
    let token_index = build_token_index(&matrix.vocab);
    let (units, mora_plans) = build_canonical_phoneme_plan(canonical, &token_index)?;
    score_ctc_logits_with_plan(
        card_id,
        matrix,
        &token_index,
        &units,
        &mora_plans,
        recorded_at,
        scorer_name,
        None,
        None,
    )
}

fn normalize_mora_attempt(mut attempt: MoraAttempt) -> MoraAttempt {
    attempt.expected_kana = normalize_to_hiragana(attempt.expected_kana.trim());
    if let Some(heard) = attempt.heard_kana.take() {
        let norm_heard = normalize_to_hiragana(heard.trim());
        attempt.heard_kana = Some(if are_kana_equivalent(&attempt.expected_kana, &norm_heard) {
            attempt.expected_kana.clone()
        } else {
            norm_heard
        });
    }
    attempt
}

fn group_ctc_phonemes_into_mora_units(phonemes: &[String]) -> Vec<DerivedMoraUnit> {
    let mut units = Vec::new();
    let mut i = 0_usize;
    while i < phonemes.len() {
        let p0 = phonemes[i].as_str();
        if i + 1 < phonemes.len() {
            let p1 = phonemes[i + 1].as_str();
            if let Some(kana) = phonemes_to_kana(&[p0, p1]) {
                units.push(DerivedMoraUnit {
                    label: kana.to_string(),
                    phonemes: vec![p0.to_string(), p1.to_string()],
                });
                i += 2;
                continue;
            }
        }
        if let Some(kana) = phonemes_to_kana(&[p0]) {
            units.push(DerivedMoraUnit {
                label: kana.to_string(),
                phonemes: vec![p0.to_string()],
            });
            i += 1;
        } else if i + 1 < phonemes.len() && !is_vowel_symbol(p0) && is_vowel_symbol(&phonemes[i + 1]) {
            let p1 = phonemes[i + 1].as_str();
            units.push(DerivedMoraUnit {
                label: format!("{p0}{p1}"),
                phonemes: vec![p0.to_string(), p1.to_string()],
            });
            i += 2;
        } else {
            units.push(DerivedMoraUnit {
                label: p0.to_string(),
                phonemes: vec![p0.to_string()],
            });
            i += 1;
        }
    }
    units
}

fn build_token_index(vocab: &[String]) -> HashMap<&str, usize> {
    vocab.iter().enumerate().map(|(idx, sym)| (sym.as_str(), idx)).collect()
}

fn append_mora_phoneme_units(
    kana: &str,
    phonemes: &[&str],
    next_onset: Option<&str>,
    devoicing_env: bool,
    is_long_vowel_continuation: bool,
    is_geminate: bool,
    allow_particle_ha: bool,
    token_index: &HashMap<&str, usize>,
    units: &mut Vec<TargetPhonemeUnit>,
) -> Result<MoraPlan> {
    let start_unit = units.len();
    for (pos, &sym) in phonemes.iter().enumerate() {
        let is_vowel = is_vowel_symbol(sym);
        let base_sym = canonical_base_symbol(sym);
        let mut allowed = vec![base_sym.clone()];
        let mut is_devoicable_vowel = matches!(sym, "I" | "U");
        let is_assimilated_n = sym == "N";

        if is_assimilated_n {
            push_assimilated_n_symbols(&mut allowed, next_onset);
        } else if is_vowel && devoicing_env && pos + 1 == phonemes.len() {
            if matches!(sym, "i" | "I") {
                push_unique(&mut allowed, "I");
                is_devoicable_vowel = true;
            } else if matches!(sym, "u" | "U") {
                push_unique(&mut allowed, "U");
                is_devoicable_vowel = true;
            }
        } else if allow_particle_ha && sym == "h" && pos == 0 {
            push_unique(&mut allowed, "w");
        } else if !is_vowel
            && let Some(alt) = consonant_allophone(sym, phonemes.get(pos + 1).copied())
        {
            push_unique(&mut allowed, alt);
        }
        if matches!(sym, "I" | "U") {
            push_unique(&mut allowed, sym);
        }

        units.push(TargetPhonemeUnit {
            canonical_symbol: base_sym,
            allowed_ids: resolve_token_ids(&allowed, token_index)?,
            is_vowel,
            is_devoicable_vowel,
            is_long_vowel_unit: is_long_vowel_continuation && is_vowel,
            is_assimilated_n,
        });
    }

    Ok(MoraPlan {
        kana: kana.to_string(),
        unit_range: start_unit..units.len(),
        is_devoicing_env: devoicing_env,
        is_long_vowel_continuation,
        is_geminate,
        next_onset_is_stop_or_affricate: is_stop_or_affricate_onset(next_onset),
    })
}

fn build_canonical_phoneme_plan(
    canonical: &CanonicalUtterance,
    token_index: &HashMap<&str, usize>,
) -> Result<(Vec<TargetPhonemeUnit>, Vec<MoraPlan>)> {
    let mut units = Vec::new();
    let mut plans = Vec::with_capacity(canonical.morae.len());
    let kana_seq: Vec<String> = canonical.morae.iter().map(|m| m.kana.clone()).collect();

    for (idx, mora) in canonical.morae.iter().enumerate() {
        let next_onset = canonical.morae.get(idx + 1).and_then(|n| n.phonemes.first().map(String::as_str));
        let phoneme_refs: Vec<&str> = mora.phonemes.iter().map(String::as_str).collect();
        let devoicing_env = mora.is_devoiced_canonical || is_devoicing_environment(&kana_seq, idx);
        plans.push(append_mora_phoneme_units(
            &mora.kana,
            &phoneme_refs,
            next_onset,
            devoicing_env,
            mora.is_long_vowel_continuation,
            mora.is_geminate,
            false,
            token_index,
            &mut units,
        )?);
    }
    Ok((units, plans))
}

fn build_target_phoneme_plan(
    morae: &[String],
    token_index: &HashMap<&str, usize>,
    is_sentence: bool,
) -> Result<(Vec<TargetPhonemeUnit>, Vec<MoraPlan>)> {
    let mut units = Vec::new();
    let mut plans = Vec::with_capacity(morae.len());
    let mut last_vowel: Option<&'static str> = None;

    for (idx, mora) in morae.iter().enumerate() {
        let next_onset = morae
            .get(idx + 1)
            .and_then(|k| kana_to_openjtalk_phonemes(k))
            .and_then(|p| p.first().copied());
        let devoicing_env = is_devoicing_environment(morae, idx);

        if mora == "ー" {
            let vowel = last_vowel.unwrap_or("a");
            plans.push(append_mora_phoneme_units(
                mora,
                &[vowel],
                next_onset,
                false,
                true,
                false,
                false,
                token_index,
                &mut units,
            )?);
            continue;
        }
        let Some(phonemes) = kana_to_openjtalk_phonemes(mora) else {
            bail!("Unsupported Japanese mora '{mora}' in phoneme target mapping");
        };
        let is_long = phonemes.len() == 1 && is_vowel_symbol(phonemes[0]) && last_vowel == Some(phonemes[0]);
        for &sym in phonemes {
            if is_vowel_symbol(sym) {
                last_vowel = Some(sym);
            }
        }
        plans.push(append_mora_phoneme_units(
            mora,
            phonemes,
            next_onset,
            devoicing_env,
            is_long,
            phonemes == ["cl"],
            is_sentence && mora == "は",
            token_index,
            &mut units,
        )?);
    }
    Ok((units, plans))
}

fn build_derived_phoneme_plan(
    derived_units: &[DerivedMoraUnit],
    token_index: &HashMap<&str, usize>,
) -> Result<(Vec<TargetPhonemeUnit>, Vec<MoraPlan>)> {
    let labels: Vec<String> = derived_units.iter().map(|u| u.label.clone()).collect();
    let mut units = Vec::new();
    let mut plans = Vec::with_capacity(derived_units.len());

    for (idx, derived) in derived_units.iter().enumerate() {
        if derived.phonemes.is_empty() {
            bail!("Empty phoneme cluster for derived unit '{}'", derived.label);
        }
        let next_onset = derived_units.get(idx + 1).and_then(|u| u.phonemes.first().map(String::as_str));
        let devoicing_env = is_devoicing_environment(&labels, idx)
            || derived.phonemes.iter().any(|s| matches!(s.as_str(), "I" | "U"));
        let phoneme_refs: Vec<&str> = derived.phonemes.iter().map(String::as_str).collect();
        plans.push(append_mora_phoneme_units(
            &derived.label,
            &phoneme_refs,
            next_onset,
            devoicing_env,
            false,
            phoneme_refs.as_slice() == ["cl"],
            false,
            token_index,
            &mut units,
        )?);
    }
    Ok((units, plans))
}

fn canonical_base_symbol(sym: &str) -> String {
    match sym {
        "I" => "i".to_string(),
        "U" => "u".to_string(),
        other => other.to_string(),
    }
}

fn push_unique(list: &mut Vec<String>, item: &str) {
    if !list.iter().any(|existing| existing == item) {
        list.push(item.to_string());
    }
}

fn push_assimilated_n_symbols(allowed: &mut Vec<String>, next_onset: Option<&str>) {
    if let Some(onset) = next_onset {
        if matches!(onset, "p" | "b" | "m" | "py" | "by" | "my") {
            push_unique(allowed, "m");
        } else if matches!(onset, "t" | "d" | "n" | "r" | "ts" | "ty" | "dy" | "ny" | "ry" | "ch") {
            push_unique(allowed, "n");
        }
    }
}

fn is_stop_or_affricate_onset(onset: Option<&str>) -> bool {
    matches!(onset, Some("k" | "ky" | "kw" | "t" | "ty" | "ts" | "ch" | "p" | "py"))
}

fn resolve_token_ids(symbols: &[String], token_index: &HashMap<&str, usize>) -> Result<Vec<usize>> {
    let ids: Vec<usize> = symbols
        .iter()
        .filter_map(|sym| token_index.get(sym.as_str()).copied())
        .collect();
    if ids.is_empty() {
        bail!("Phoneme model vocabulary does not contain any required symbols from {symbols:?}");
    }
    Ok(ids)
}

fn consonant_allophone(consonant: &str, next_vowel: Option<&str>) -> Option<&'static str> {
    if matches!(next_vowel, Some("i" | "I")) {
        return match consonant {
            "k" => Some("ky"),
            "g" => Some("gy"),
            "h" => Some("hy"),
            "b" => Some("by"),
            "p" => Some("py"),
            "m" => Some("my"),
            "n" => Some("ny"),
            "r" => Some("ry"),
            "f" => Some("fy"),
            _ => None,
        };
    }
    (consonant == "v").then_some("b")
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;
    use std::path::PathBuf;
    use std::sync::Mutex;

    use chrono::{DateTime, TimeZone, Utc};

    use super::*;
    use crate::models::DecodedAudio;
    use crate::scoring::model_manager::{
        OrtPhonemeCtcBackend, download_default_model, inspect_cached_model,
    };

    const FULL_OPENJTALK_VOCAB: [&str; 48] = [
        "PAD", "UNK", "SOS", "EOS", "a", "i", "u", "e", "o", "I", "U", "k", "g", "s", "z", "t",
        "d", "n", "h", "b", "p", "m", "y", "r", "w", "f", "j", "v", "N", "cl", "sh", "ch", "ts",
        "ky", "gy", "hy", "by", "py", "my", "ny", "ry", "fy", "ty", "dy", "kw", "gw", "pau",
        "sil",
    ];

    fn now_ts() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 29, 8, 0, 0)
            .single()
            .unwrap_or_else(Utc::now)
    }

    fn full_vocab() -> Vec<String> {
        FULL_OPENJTALK_VOCAB.iter().map(|s| (*s).to_string()).collect()
    }

    fn synthesize_ctc_logits(sequence: &[(&str, usize)]) -> CtcLogitsMatrix {
        let vocab = full_vocab();
        let vocab_size = vocab.len();
        let blank_id = 0_usize;
        let mut frame_tokens = vec![blank_id; 4];
        for &(sym, repeat) in sequence {
            let id = vocab
                .iter()
                .position(|tok| tok == sym)
                .expect("test phoneme token should exist in OpenJTalk vocab");
            frame_tokens.extend(std::iter::repeat_n(id, repeat));
            frame_tokens.extend([blank_id, blank_id]);
        }
        frame_tokens.extend([blank_id; 4]);
        let frames = frame_tokens.len();
        let mut logits = vec![-6.0_f32; frames * vocab_size];
        for (t, &tok_id) in frame_tokens.iter().enumerate() {
            logits[t * vocab_size + tok_id] = 6.0;
        }
        CtcLogitsMatrix::new(frames, vocab_size, logits, vocab, blank_id)
            .expect("synthetic logits matrix should be valid")
    }

    struct RecordingMockCtcBackend {
        response_logits: CtcLogitsMatrix,
        observed_inputs: Mutex<Vec<Vec<f32>>>,
    }

    impl PhonemeCtcBackend for RecordingMockCtcBackend {
        fn name(&self) -> &'static str {
            "mock-ctc-backend"
        }

        fn infer_logits(&self, mono_16khz: &[f32]) -> Result<CtcLogitsMatrix> {
            self.observed_inputs
                .lock()
                .expect("lock test inputs")
                .push(mono_16khz.to_vec());
            Ok(self.response_logits.clone())
        }
    }

    fn aggregate_kana_stats(attempts: &[MoraAttempt]) -> BTreeMap<String, KanaStats> {
        let mut map: BTreeMap<String, KanaStats> = BTreeMap::new();
        for attempt in attempts {
            let normalized = normalize_mora_attempt(attempt.clone());
            let stats = map
                .entry(normalized.expected_kana.clone())
                .or_insert_with(|| KanaStats::new(&normalized.expected_kana));
            stats.record_attempt(&normalized);
        }
        map
    }

    #[test]
    fn kana_normalization_and_mora_segmentation_handle_digraphs_and_katakana() {
        assert_eq!(normalize_to_hiragana("コーヒー"), "こーひー");
        assert_eq!(segment_kana_into_morae("しゃしん"), vec!["しゃ", "し", "ん"]);
        assert_eq!(
            segment_kana_into_morae("がっこう・コーヒー！"),
            vec!["が", "っ", "こ", "う", "こ", "ー", "ひ", "ー"]
        );
        assert_eq!(segment_kana_into_morae("ファックス"), vec!["ふぁ", "っ", "く", "す"]);
    }

    #[test]
    fn ctc_scorer_resamples_pads_and_passes_accurate_japanese_words() -> Result<()> {
        let nihongo_logits = synthesize_ctc_logits(&[
            ("n", 2), ("i", 3), ("h", 2), ("o", 3), ("N", 3), ("g", 2), ("o", 3),
        ]);
        let backend = RecordingMockCtcBackend {
            response_logits: nihongo_logits,
            observed_inputs: Mutex::new(Vec::new()),
        };
        let scorer = PhonemeCtcMoraScorer::new(backend);
        let samples_48k: Vec<f32> = (0..(48_000 * 200 / 1000))
            .map(|i| (TAU * 200.0 * i as f32 / 48_000.0).sin() * 0.3)
            .collect();
        let eval = scorer.score_morae(&MoraScoreRequest {
            card_id: 1,
            target_kana_sequence: "にほんご".to_string(),
            is_sentence: false,
            target_mora_units: None,
            canonical_utterance: None,
            user_audio: DecodedAudio { samples: samples_48k, sample_rate: 48_000, channels: 1 },
            recorded_at: now_ts(),
        })?;
        assert!((eval.mora_accuracy_percent - 100.0).abs() < 1e-4);
        assert_eq!(eval.recognized_phonemes, vec!["n", "i", "h", "o", "N", "g", "o"]);
        assert!(eval.accepted_allophone_notes.iter().any(|n| n.contains("[g]/[ŋ]")));
        let recorded = scorer.backend().observed_inputs.lock().expect("lock");
        assert_eq!(recorded[0].len(), 3_200 + 2_400 * 2);

        for (word, seq) in [
            ("くつ", vec![("k", 2), ("u", 3), ("ts", 2), ("u", 3)]),
            ("がっこう", vec![("g", 2), ("a", 3), ("cl", 3), ("k", 2), ("o", 3), ("u", 3)]),
            ("しゃしん", vec![("sh", 2), ("a", 3), ("sh", 2), ("i", 3), ("N", 3)]),
            ("コーヒー", vec![("k", 2), ("o", 8), ("h", 2), ("i", 8)]),
        ] {
            let matrix = synthesize_ctc_logits(&seq);
            let res = score_ctc_logits_for_morae(2, word, &matrix, now_ts(), "test")?;
            assert!((res.mora_accuracy_percent - 100.0).abs() < 1e-4, "{word}: {:?}", res.attempts);
        }
        Ok(())
    }

    #[test]
    fn llr_gop_catches_minimal_pairs_and_dropped_morae() -> Result<()> {
        let kusu_logits = synthesize_ctc_logits(&[("k", 2), ("u", 3), ("s", 2), ("u", 3)]);
        let eval = score_ctc_logits_for_morae(9, "くつ", &kusu_logits, now_ts(), "test")?;
        assert!((eval.mora_accuracy_percent - 50.0).abs() < 1e-4);
        assert_eq!(eval.attempts[1].heard_kana.as_deref(), Some("す"));
        let stats = aggregate_kana_stats(&eval.attempts);
        assert_eq!(stats["つ"].format_breakdown(), "つ: 0% correct — 100% す");
        assert_eq!(stats["つ"].top_mistakes(5).len(), 1);

        let zu_logits = synthesize_ctc_logits(&[("z", 2), ("u", 3)]);
        assert!(!score_ctc_logits_for_morae(10, "じ", &zu_logits, now_ts(), "test")?.attempts[0].is_correct());

        let nihogo_logits = synthesize_ctc_logits(&[("n", 2), ("i", 3), ("h", 2), ("o", 3), ("g", 2), ("o", 3)]);
        let dropped_n = score_ctc_logits_for_morae(11, "にほんご", &nihogo_logits, now_ts(), "test")?;
        assert!(dropped_n.attempts[0].is_correct() && dropped_n.attempts[1].is_correct());
        assert!(!dropped_n.attempts[2].is_correct());
        assert_eq!(dropped_n.attempts[2].expected_kana, "ん");
        assert!(dropped_n.attempts[3].is_correct());
        Ok(())
    }

    #[test]
    fn duration_ratios_distinguish_long_vowels_and_geminates_across_speeds() -> Result<()> {
        let obaasan = g2p::analyze_japanese_text("おばあさん")?;
        let obasan = g2p::analyze_japanese_text("おばさん")?;
        for (reg, long) in [(3_usize, 6_usize), (6_usize, 12_usize)] {
            let logits = synthesize_ctc_logits(&[("o", reg), ("b", 2), ("a", long), ("s", 2), ("a", reg), ("N", reg)]);
            let eval = score_ctc_logits_for_canonical(20, &obaasan, &logits, now_ts(), "test")?;
            assert!((eval.mora_accuracy_percent - 100.0).abs() < 1e-4);
        }
        let short_logits = synthesize_ctc_logits(&[("o", 3), ("b", 2), ("a", 3), ("s", 2), ("a", 3), ("N", 3)]);
        assert!(!score_ctc_logits_for_canonical(21, &obaasan, &short_logits, now_ts(), "test")?.attempts[2].is_correct());

        let long_logits = synthesize_ctc_logits(&[("o", 3), ("b", 2), ("a", 6), ("s", 2), ("a", 3), ("N", 3)]);
        assert!(!score_ctc_logits_for_canonical(22, &obasan, &long_logits, now_ts(), "test")?.attempts[1].is_correct());

        let kitte = g2p::analyze_japanese_text("切手")?;
        let kitte_logits = synthesize_ctc_logits(&[("k", 2), ("i", 4), ("cl", 4), ("t", 2), ("e", 4)]);
        let duration_ms = ((kitte_logits.frames as f32) * 20.0 - 300.0).max(200.0);
        let rate = 16_000_u32;
        let total_samples = (rate as f32 * duration_ms / 1000.0) as usize;
        let mut silent_gap_pcm = Vec::with_capacity(total_samples);
        let mut continuous_pcm = Vec::with_capacity(total_samples);
        for i in 0..total_samples {
            let frac = i as f32 / total_samples.max(1) as f32;
            let s = (TAU * 220.0 * i as f32 / rate as f32).sin() * 0.4;
            continuous_pcm.push(s);
            silent_gap_pcm.push(if (0.35..=0.64).contains(&frac) { 0.0 } else { s });
        }

        let kitte_pass = PhonemeCtcMoraScorer::new(RecordingMockCtcBackend {
            response_logits: kitte_logits.clone(),
            observed_inputs: Mutex::new(Vec::new()),
        })
        .score_morae(&MoraScoreRequest {
            card_id: 23,
            target_kana_sequence: kitte.canonical_kana.clone(),
            is_sentence: false,
            target_mora_units: None,
            canonical_utterance: Some(kitte.clone()),
            user_audio: DecodedAudio { samples: silent_gap_pcm, sample_rate: rate, channels: 1 },
            recorded_at: now_ts(),
        })?;
        assert!((kitte_pass.mora_accuracy_percent - 100.0).abs() < 1e-4);

        let kitte_fail = PhonemeCtcMoraScorer::new(RecordingMockCtcBackend {
            response_logits: kitte_logits,
            observed_inputs: Mutex::new(Vec::new()),
        })
        .score_morae(&MoraScoreRequest {
            card_id: 24,
            target_kana_sequence: kitte.canonical_kana.clone(),
            is_sentence: false,
            target_mora_units: None,
            canonical_utterance: Some(kitte),
            user_audio: DecodedAudio { samples: continuous_pcm, sample_rate: rate, channels: 1 },
            recorded_at: now_ts(),
        })?;
        assert!(!kitte_fail.attempts[1].is_correct());

        let kite_logits = synthesize_ctc_logits(&[("k", 2), ("i", 4), ("t", 2), ("e", 4)]);
        assert!(!score_ctc_logits_for_morae(25, "きって", &kite_logits, now_ts(), "test")?.attempts[1].is_correct());
        Ok(())
    }

    #[test]
    fn ctc_scorer_honors_devoicing_assimilated_n_and_yotsugana_allophones() -> Result<()> {
        let desu_devoiced = synthesize_ctc_logits(&[("d", 2), ("e", 3), ("s", 3), ("U", 2)]);
        let desu_eval = score_ctc_logits_for_morae(10, "です", &desu_devoiced, now_ts(), "test")?;
        assert!((desu_eval.mora_accuracy_percent - 100.0).abs() < 1e-4);
        assert!(desu_eval.accepted_allophone_notes.iter().any(|n| n.contains("devoiced 'す'")));

        let suki_dropped_u = synthesize_ctc_logits(&[("s", 4), ("k", 2), ("i", 3)]);
        assert!((score_ctc_logits_for_morae(11, "すき", &suki_dropped_u, now_ts(), "test")?.mora_accuracy_percent - 100.0).abs() < 1e-4);

        let saki_logits = synthesize_ctc_logits(&[("s", 2), ("a", 3), ("k", 2), ("i", 3)]);
        assert!(!score_ctc_logits_for_morae(111, "すき", &saki_logits, now_ts(), "test")?.attempts[0].is_correct());

        let suzu_devoiced = synthesize_ctc_logits(&[("s", 2), ("U", 2), ("z", 2), ("u", 3)]);
        assert!(!score_ctc_logits_for_morae(12, "すず", &suzu_devoiced, now_ts(), "test")?.attempts[0].is_correct());

        let sanpo = synthesize_ctc_logits(&[("s", 2), ("a", 3), ("m", 3), ("p", 2), ("o", 3)]);
        let sanpo_eval = score_ctc_logits_for_morae(13, "さんぽ", &sanpo, now_ts(), "test")?;
        assert!((sanpo_eval.mora_accuracy_percent - 100.0).abs() < 1e-4);
        assert!(sanpo_eval.accepted_allophone_notes.iter().any(|n| n.contains("assimilated")));

        let hontou = synthesize_ctc_logits(&[("h", 2), ("o", 3), ("n", 3), ("t", 2), ("o", 3), ("u", 3)]);
        assert!((score_ctc_logits_for_morae(14, "ほんとう", &hontou, now_ts(), "test")?.mora_accuracy_percent - 100.0).abs() < 1e-4);

        let chijimu = synthesize_ctc_logits(&[("ch", 2), ("i", 3), ("j", 2), ("i", 3), ("m", 2), ("u", 3)]);
        assert!((score_ctc_logits_for_morae(15, "ちぢむ", &chijimu, now_ts(), "test")?.mora_accuracy_percent - 100.0).abs() < 1e-4);

        let tsuzuku = synthesize_ctc_logits(&[("ts", 2), ("u", 3), ("z", 2), ("u", 3), ("k", 2), ("u", 3)]);
        assert!((score_ctc_logits_for_morae(16, "つづく", &tsuzuku, now_ts(), "test")?.mora_accuracy_percent - 100.0).abs() < 1e-4);
        Ok(())
    }

    #[test]
    fn mismatched_english_wrong_japanese_and_silence_fail_near_zero_percent() -> Result<()> {
        let english = synthesize_ctc_logits(&[("s", 2), ("a", 2), ("m", 2), ("s", 2), ("i", 2), ("N", 2), ("e", 2), ("r", 2), ("s", 2)]);
        assert!(score_ctc_logits_for_morae(101, "にほんご", &english, now_ts(), "test")?.mora_accuracy_percent <= 1.0);

        let wrong_jp = synthesize_ctc_logits(&[("a", 2), ("r", 2), ("i", 2), ("g", 2), ("a", 2), ("t", 2), ("o", 2), ("u", 2)]);
        assert!(score_ctc_logits_for_morae(102, "にほんご", &wrong_jp, now_ts(), "test")?.mora_accuracy_percent <= 1.0);

        let silent = synthesize_ctc_logits(&[]);
        assert!((score_ctc_logits_for_morae(103, "みず", &silent, now_ts(), "test")?.mora_accuracy_percent - 0.0).abs() < 1e-4);
        Ok(())
    }

    #[test]
    fn resolve_card_mora_target_uses_canonical_g2p_for_kanji_sentences_and_particles() {
        let card = AnkiCard {
            card_id: 1,
            note_id: 10,
            deck_name: "Core 2k".to_string(),
            word: "靴".to_string(),
            kana: "くつ".to_string(),
            sentence: Some("昨日新しい靴を買いました。".to_string()),
            sentence_kana: None,
            word_audio: "kutsu.mp3".to_string(),
            word_audio_sha256: None,
            sentence_audio: Some("kutsu_ex.mp3".to_string()),
            sentence_audio_sha256: None,
            anki_queue: AnkiCard::LEARNED_QUEUE,
            audio_issues: Vec::new(),
            last_pitch_error_percent: None,
        };
        assert!(matches!(
            resolve_card_mora_target(&card, PracticeTargetClip::Word),
            MoraTargetResolution::Ready { kana, is_sentence: false, canonical: Some(_) } if kana == "くつ"
        ));
        assert!(matches!(
            resolve_card_mora_target(&card, PracticeTargetClip::Sentence),
            MoraTargetResolution::Ready { kana, is_sentence: true, canonical: Some(_) } if kana.contains("あたらしいくつおかいました")
        ));
        let no_sentence = AnkiCard { sentence: None, sentence_kana: None, ..card };
        assert!(matches!(
            resolve_card_mora_target(&no_sentence, PracticeTargetClip::Sentence),
            MoraTargetResolution::DeriveFromReferenceAudio { .. }
        ));
    }

    #[test]
    fn align_morae_and_derive_reference_mora_target_work_cleanly() -> Result<()> {
        let hashi_logits = synthesize_ctc_logits(&[("h", 2), ("a", 4), ("sh", 2), ("i", 4)]);
        let scorer = PhonemeCtcMoraScorer::new(RecordingMockCtcBackend {
            response_logits: hashi_logits,
            observed_inputs: Mutex::new(Vec::new()),
        });
        let audio = DecodedAudio { samples: vec![0.1; 16_000 * 600 / 1000], sample_rate: 16_000, channels: 1 };
        let aligned = scorer.align_morae("はし", &audio, false)?.expect("mora spans");
        assert_eq!(aligned.len(), 2);
        assert!(aligned[0].end_ms <= aligned[1].start_ms + 1e-3);

        let unmapped_seq = [("sh", 2), ("t", 2), ("e", 3), ("ky", 2), ("e", 3)];
        let unmapped_scorer = PhonemeCtcMoraScorer::new(RecordingMockCtcBackend {
            response_logits: synthesize_ctc_logits(&unmapped_seq),
            observed_inputs: Mutex::new(Vec::new()),
        });
        let derived = unmapped_scorer.derive_reference_mora_target(&audio)?.expect("derived");
        let units = derived.derived_mora_units.expect("units");
        let eval = unmapped_scorer.score_morae(&MoraScoreRequest {
            card_id: 302,
            target_kana_sequence: units.iter().map(|u| u.label.as_str()).collect(),
            is_sentence: true,
            target_mora_units: Some(units),
            canonical_utterance: None,
            user_audio: audio,
            recorded_at: now_ts(),
        })?;
        assert!((eval.mora_accuracy_percent - 100.0).abs() < 1e-4);
        Ok(())
    }

    #[test]
    #[ignore = "Requires network on first run to download the ~63 MB Hugging Face ONNX model"]
    fn real_onnx_japanese_hubert_scores_japanese_and_rejects_mismatched_speech() -> Result<()> {
        let cache_dir: PathBuf = std::env::temp_dir().join("kotodama_live_onnx_test_cache");
        if !inspect_cached_model(&cache_dir).is_ready() {
            download_default_model(&cache_dir, None)
                .map_err(|err| anyhow::anyhow!("Live model download failed: {}", err.message))?;
        }
        let backend = OrtPhonemeCtcBackend::load_from_dir(&cache_dir)?;
        let scorer = PhonemeCtcMoraScorer::new(backend);
        let sample_rate = 16_000_u32;
        let tone_samples: Vec<f32> = (0..(sample_rate / 2))
            .map(|i| (TAU * 440.0 * i as f32 / sample_rate as f32).sin() * 0.25)
            .collect();
        let tone_eval = scorer.score_morae(&MoraScoreRequest {
            card_id: 999,
            target_kana_sequence: "にほんご".to_string(),
            is_sentence: false,
            target_mora_units: None,
            canonical_utterance: None,
            user_audio: DecodedAudio { samples: tone_samples, sample_rate, channels: 1 },
            recorded_at: now_ts(),
        })?;
        assert!(tone_eval.mora_accuracy_percent <= 1.0);
        Ok(())
    }
}
