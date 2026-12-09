// SPDX-License-Identifier: MPL-2.0

#[cfg(test)]
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::fmt;

use anyhow::{Result, bail};
use chrono::{DateTime, Utc};

use crate::anki::reader::{contains_kanji, extract_kana_reading_from_anki_text};
use crate::audio::dsp;
#[cfg(test)]
use crate::models::{KanaMistakeEntry, KanaStats};
use crate::models::{
    AnkiCard, CtcLogitsMatrix, DecodedAudio, DerivedMoraUnit, MoraAttempt, MoraEquivalenceRule,
    MoraEvaluation, MoraScoreRequest, MoraTargetResolution, MoraTimeSpan, PhoneticRealization,
    PracticeTargetClip, ReferenceMoraAlignment,
};

const TARGET_SAMPLE_RATE_HZ: u32 = 16_000;
const EDGE_SILENCE_PAD_MS: u64 = 150;

const MIN_UNIT_TARGET_PROB: f32 = 0.15;
const MIN_UNIT_POSTERIOR_RATIO: f32 = 0.25;
const MIN_UNIT_GOP_SCORE: f32 = 0.30;
const MIN_DEVOICED_CONSONANT_PROB: f32 = 0.25;
const MIN_DEVOICED_CONSONANT_GOP: f32 = 0.45;
const MAX_CONFLICTING_VOWEL_PROB: f32 = 0.45;
const MIN_CHOONPU_DURATION_RATIO: f32 = 1.35;
const MIN_UTTERANCE_MATCH_RATIO_FOR_ISOLATED_MORA: f32 = 0.35;

/// Pluggable boundary for Japanese mora pronunciation classifiers (CTC ONNX or test backends).
pub trait MoraScorer: Send + Sync {
    /// Returns a human-readable identifier for this scorer backend.
    fn name(&self) -> &'static str;

    /// Evaluates a user audio recording against the target kana sequence.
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

    /// Aligns reference `audio` to `target_kana_sequence`, returning mora spans and observed phonemes.
    fn analyze_reference_morae(
        &self,
        _target_kana_sequence: &str,
        _audio: &DecodedAudio,
        _is_sentence: bool,
    ) -> Result<Option<ReferenceMoraAlignment>> {
        Ok(None)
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

/// Japanese phoneme CTC-GOP mora pronunciation scorer backed by a [`PhonemeCtcBackend`].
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
        let mono_16k =
            dsp::resample_mono(&mono, audio.sample_rate, TARGET_SAMPLE_RATE_HZ)?;
        let padded = dsp::pad_silence(&mono_16k, TARGET_SAMPLE_RATE_HZ, EDGE_SILENCE_PAD_MS);
        let logits = self.backend.infer_logits(&padded)?;
        Ok((logits, audio_duration_ms))
    }
}

impl<B: PhonemeCtcBackend> MoraScorer for PhonemeCtcMoraScorer<B> {
    fn name(&self) -> &'static str {
        self.backend.name()
    }

    fn score_morae(&self, request: &MoraScoreRequest) -> Result<MoraEvaluation> {
        let (logits, audio_duration_ms) = self.infer_padded_ctc_logits(&request.user_audio)?;

        if let Some(derived_units) = request
            .target_mora_units
            .as_deref()
            .filter(|units| !units.is_empty())
        {
            return score_ctc_logits_for_derived_mora_units(
                request.card_id,
                derived_units,
                &logits,
                request.recorded_at,
                self.name(),
                request.is_sentence,
                Some((audio_duration_ms, EDGE_SILENCE_PAD_MS as f32)),
            );
        }

        let morae = segment_kana_into_morae(&request.target_kana_sequence);
        if morae.is_empty() {
            bail!("Target kana sequence contains no scorable morae");
        }

        score_ctc_logits_for_segmented_morae(
            request.card_id,
            &morae,
            &logits,
            request.recorded_at,
            self.name(),
            request.is_sentence,
            request.reference_mora_phonemes.as_deref(),
            Some((audio_duration_ms, EDGE_SILENCE_PAD_MS as f32)),
        )
    }

    fn align_morae(
        &self,
        target_kana_sequence: &str,
        audio: &DecodedAudio,
        is_sentence: bool,
    ) -> Result<Option<Vec<MoraTimeSpan>>> {
        Ok(self
            .analyze_reference_morae(target_kana_sequence, audio, is_sentence)?
            .map(|alignment| alignment.mora_spans))
    }

    fn analyze_reference_morae(
        &self,
        target_kana_sequence: &str,
        audio: &DecodedAudio,
        is_sentence: bool,
    ) -> Result<Option<ReferenceMoraAlignment>> {
        let morae = segment_kana_into_morae(target_kana_sequence);
        if morae.is_empty() {
            return Ok(None);
        }

        let (logits, audio_duration_ms) = self.infer_padded_ctc_logits(audio)?;
        if logits.frames == 0 {
            return Ok(None);
        }

        let token_index = build_token_index(&logits.vocab);
        let (units, mora_plans) =
            build_target_phoneme_plan(&morae, &token_index, is_sentence, None)?;
        let (log_probs, probs) = compute_frame_log_softmax(&logits);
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
        let observed_mora_phonemes = extract_observed_mora_phonemes(
            &mora_plans,
            &unit_spans,
            &logits,
            &probs,
        );

        Ok(Some(ReferenceMoraAlignment {
            mora_spans,
            observed_mora_phonemes,
            derived_mora_units: None,
        }))
    }

    fn derive_reference_mora_target(
        &self,
        audio: &DecodedAudio,
    ) -> Result<Option<ReferenceMoraAlignment>> {
        let (logits, audio_duration_ms) = self.infer_padded_ctc_logits(audio)?;
        if logits.frames == 0 {
            return Ok(None);
        }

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
        let (units, mora_plans) = build_derived_phoneme_plan(&derived_units, &token_index, true)?;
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
        let observed_mora_phonemes = derived_units.iter().map(|u| u.phonemes.clone()).collect();

        Ok(Some(ReferenceMoraAlignment {
            mora_spans,
            observed_mora_phonemes,
            derived_mora_units: Some(derived_units),
        }))
    }

    fn align_derived_morae(
        &self,
        target_mora_units: &[DerivedMoraUnit],
        audio: &DecodedAudio,
        is_sentence: bool,
    ) -> Result<Option<Vec<MoraTimeSpan>>> {
        if target_mora_units.is_empty() {
            return Ok(None);
        }

        let (logits, audio_duration_ms) = self.infer_padded_ctc_logits(audio)?;
        if logits.frames == 0 {
            return Ok(None);
        }

        let token_index = build_token_index(&logits.vocab);
        let (units, mora_plans) =
            build_derived_phoneme_plan(target_mora_units, &token_index, is_sentence)?;
        let (log_probs, _) = compute_frame_log_softmax(&logits);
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
        Ok(Some(mora_spans))
    }
}

fn extract_observed_mora_phonemes(
    mora_plans: &[MoraPlan],
    unit_spans: &[(usize, usize)],
    matrix: &CtcLogitsMatrix,
    probs: &[f32],
) -> Vec<Vec<String>> {
    if matrix.frames == 0 {
        return vec![Vec::new(); mora_plans.len()];
    }

    mora_plans
        .iter()
        .map(|plan| {
            let start_frame = unit_spans
                .get(plan.unit_range.start)
                .map_or(0, |s| s.0);
            let end_frame = plan
                .unit_range
                .end
                .checked_sub(1)
                .and_then(|idx| unit_spans.get(idx))
                .map_or(start_frame, |s| s.1)
                .min(matrix.frames.saturating_sub(1));

            let mut collapsed = Vec::new();
            for t in start_frame..=end_frame {
                let row = &probs[t * matrix.vocab_size..(t + 1) * matrix.vocab_size];
                let (best_id, best_prob) = argmax_prob(row, matrix.blank_id);
                if best_id != matrix.blank_id
                    && !is_non_speech_symbol(&matrix.vocab[best_id])
                    && best_prob >= 0.35
                {
                    let sym = &matrix.vocab[best_id];
                    if collapsed.last() != Some(sym) {
                        collapsed.push(sym.clone());
                    }
                }
            }
            if (1..=2).contains(&collapsed.len()) {
                collapsed
            } else {
                Vec::new()
            }
        })
        .collect()
}

#[derive(Debug, Clone)]
struct TargetPhonemeUnit {
    canonical_symbol: String,
    allowed_symbols: Vec<String>,
    allowed_ids: Vec<usize>,
    is_vowel: bool,
    is_devoicable_vowel: bool,
    is_choonpu: bool,
    is_assimilated_n: bool,
    is_optional_onset: bool,
    is_particle_ha_onset: bool,
}

#[derive(Debug, Clone)]
struct MoraPlan {
    kana: String,
    unit_range: std::ops::Range<usize>,
    is_ga_row: bool,
    is_devoicing_env: bool,
    allows_particle_ha: bool,
    allows_onset_elision: bool,
    allows_coda_elision: bool,
}

#[derive(Debug, Clone)]
struct UnitAlignmentStats {
    start_frame: usize,
    end_frame: usize,
    peak_frame: usize,
    active_frames: usize,
    peak_target_prob: f32,
    gop_score: f32,
    best_symbol: Option<String>,
    passed: bool,
}

/// Resolves the scorable Japanese kana sequence for `card` under the selected `clip` (`Word` or `Sentence`).
pub fn resolve_card_mora_target(card: &AnkiCard, clip: PracticeTargetClip) -> MoraTargetResolution {
    let word_kana = {
        let extracted = extract_kana_reading_from_anki_text(&card.kana);
        if extracted.trim().is_empty() {
            card.kana.trim().to_string()
        } else {
            extracted
        }
    };

    if clip == PracticeTargetClip::Word {
        return MoraTargetResolution::Ready {
            kana: word_kana,
            is_sentence: false,
            canonical: None,
        };
    }

    if let Some(sk) = card.sentence_kana.as_deref() {
        let extracted = extract_kana_reading_from_anki_text(sk);
        if !segment_kana_into_morae(&extracted).is_empty() && !contains_kanji(&extracted) {
            return MoraTargetResolution::Ready {
                kana: normalize_wo_to_o(&extracted),
                is_sentence: true,
                canonical: None,
            };
        }
    }

    if let Some(sentence) = card
        .sentence
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let mut candidate = extract_kana_reading_from_anki_text(sentence);
        if contains_kanji(&candidate) && !card.word.trim().is_empty() && !word_kana.is_empty() {
            candidate = candidate.replace(card.word.trim(), &word_kana);
        }
        if !contains_kanji(&candidate) && !segment_kana_into_morae(&candidate).is_empty() {
            return MoraTargetResolution::Ready {
                kana: normalize_wo_to_o(&candidate),
                is_sentence: true,
                canonical: None,
            };
        }
        return MoraTargetResolution::DeriveFromReferenceAudio {
            sentence_text: sentence.to_string(),
        };
    }

    MoraTargetResolution::DeriveFromReferenceAudio {
        sentence_text: String::new(),
    }
}

fn normalize_wo_to_o(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            'を' | 'ヲ' => 'お',
            _ => ch,
        })
        .collect()
}

/// Returns `true` when an unvoiced `F0` contour on `morae[index]` represents valid Japanese devoicing or gemination.
pub(crate) fn is_acceptable_pitch_devoicing(morae: &[String], index: usize) -> bool {
    let Some(curr) = morae.get(index) else {
        return false;
    };
    if matches!(
        curr.as_str(),
        "k" | "ky"
            | "kw"
            | "s"
            | "sh"
            | "t"
            | "ty"
            | "ch"
            | "ts"
            | "h"
            | "hy"
            | "f"
            | "fy"
            | "p"
            | "py"
            | "cl"
    ) {
        return true;
    }
    if curr == "っ" || is_devoicing_environment(morae, index) {
        return true;
    }
    if index > 0 && has_voiceless_onset(curr) {
        let prev = &morae[index - 1];
        return prev == "っ" || is_devoicing_environment(morae, index - 1);
    }
    false
}

/// Scores precomputed CTC phoneme logits against `target_kana_sequence`.
pub fn score_ctc_logits_for_morae(
    card_id: i64,
    target_kana_sequence: &str,
    matrix: &CtcLogitsMatrix,
    recorded_at: DateTime<Utc>,
    scorer_name: &str,
) -> Result<MoraEvaluation> {
    score_ctc_logits_for_morae_with_context(
        card_id,
        target_kana_sequence,
        matrix,
        recorded_at,
        scorer_name,
        false,
    )
}

pub(crate) fn score_ctc_logits_for_morae_with_context(
    card_id: i64,
    target_kana_sequence: &str,
    matrix: &CtcLogitsMatrix,
    recorded_at: DateTime<Utc>,
    scorer_name: &str,
    is_sentence: bool,
) -> Result<MoraEvaluation> {
    let morae = segment_kana_into_morae(target_kana_sequence);
    if morae.is_empty() {
        bail!("Target kana sequence contains no scorable morae");
    }

    score_ctc_logits_for_segmented_morae(
        card_id,
        &morae,
        matrix,
        recorded_at,
        scorer_name,
        is_sentence,
        None,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn score_ctc_logits_for_segmented_morae(
    card_id: i64,
    morae: &[String],
    matrix: &CtcLogitsMatrix,
    recorded_at: DateTime<Utc>,
    scorer_name: &str,
    is_sentence: bool,
    reference_mora_phonemes: Option<&[Vec<String>]>,
    timing: Option<(f32, f32)>,
) -> Result<MoraEvaluation> {
    if morae.is_empty() {
        bail!("Target kana sequence contains no scorable morae");
    }
    validate_ctc_matrix(matrix)?;
    let token_index = build_token_index(&matrix.vocab);
    let (units, mora_plans) = build_target_phoneme_plan(
        morae,
        &token_index,
        is_sentence,
        reference_mora_phonemes,
    )?;
    score_ctc_logits_with_plan(
        card_id,
        matrix,
        &token_index,
        &units,
        &mora_plans,
        recorded_at,
        scorer_name,
        timing,
    )
}

#[allow(clippy::too_many_arguments)]
fn score_ctc_logits_for_derived_mora_units(
    card_id: i64,
    derived_units: &[DerivedMoraUnit],
    matrix: &CtcLogitsMatrix,
    recorded_at: DateTime<Utc>,
    scorer_name: &str,
    is_sentence: bool,
    timing: Option<(f32, f32)>,
) -> Result<MoraEvaluation> {
    if derived_units.is_empty() {
        bail!("Reference-derived mora sequence contains no scorable morae");
    }
    validate_ctc_matrix(matrix)?;
    let token_index = build_token_index(&matrix.vocab);
    let (units, mora_plans) = build_derived_phoneme_plan(derived_units, &token_index, is_sentence)?;
    score_ctc_logits_with_plan(
        card_id,
        matrix,
        &token_index,
        &units,
        &mora_plans,
        recorded_at,
        scorer_name,
        timing,
    )
}

fn validate_ctc_matrix(matrix: &CtcLogitsMatrix) -> Result<()> {
    if matrix.vocab_size == 0 || matrix.vocab.len() != matrix.vocab_size {
        bail!(
            "Invalid CTC logits vocabulary: size {} with {} entries",
            matrix.vocab_size,
            matrix.vocab.len()
        );
    }
    if matrix.blank_id >= matrix.vocab_size {
        bail!(
            "Invalid CTC blank token ID {} for vocabulary size {}",
            matrix.blank_id,
            matrix.vocab_size
        );
    }
    let expected_logits_len = matrix
        .frames
        .checked_mul(matrix.vocab_size)
        .ok_or_else(|| anyhow::anyhow!("CTC logits dimensions overflowed usize"))?;
    if matrix.logits.len() != expected_logits_len {
        bail!(
            "CTC logits length {} does not match {} frames x {} vocab",
            matrix.logits.len(),
            matrix.frames,
            matrix.vocab_size
        );
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn score_ctc_logits_with_plan(
    card_id: i64,
    matrix: &CtcLogitsMatrix,
    token_index: &HashMap<&str, usize>,
    units: &[TargetPhonemeUnit],
    mora_plans: &[MoraPlan],
    recorded_at: DateTime<Utc>,
    scorer_name: &str,
    timing: Option<(f32, f32)>,
) -> Result<MoraEvaluation> {
    if mora_plans.is_empty() {
        bail!("Target kana sequence contains no scorable morae");
    }

    let (log_probs, probs) = compute_frame_log_softmax(matrix);
    let recognized_phonemes = greedy_ctc_decode(matrix, &probs);

    if recognized_phonemes.is_empty() || matrix.frames == 0 {
        let attempts = mora_plans
            .iter()
            .map(|plan| {
                normalize_mora_attempt(MoraAttempt {
                    event_id: None,
                    device_id: None,
                    card_id,
                    expected_kana: plan.kana.clone(),
                    heard_kana: None,
                    confidence: 0.0,
                    recorded_at,
                })
            })
            .collect();
        return Ok(MoraEvaluation {
            attempts,
            mora_accuracy_percent: 0.0,
            scorer_name: scorer_name.to_string(),
            accepted_allophone_notes: Vec::new(),
            recognized_phonemes,
            mora_spans: Vec::new(),
        });
    }

    let unit_spans = viterbi_forced_align_units(
        matrix.frames,
        matrix.vocab_size,
        matrix.blank_id,
        &log_probs,
        units,
    );
    let (audio_duration_ms, edge_pad_ms) = timing.unwrap_or((matrix.frames as f32 * 20.0, 0.0));
    let mora_spans = build_mora_time_spans(
        mora_plans,
        units,
        &unit_spans,
        matrix.frames,
        audio_duration_ms,
        edge_pad_ms,
    );

    let mut unit_stats = Vec::with_capacity(units.len());
    for (unit, span) in units.iter().zip(unit_spans.iter()) {
        unit_stats.push(evaluate_unit_span(
            unit,
            *span,
            matrix.vocab_size,
            matrix.blank_id,
            &matrix.vocab,
            &probs,
        ));
    }

    let avg_regular_vowel_frames = average_regular_vowel_frames(units, &unit_stats);
    let global_match_ratio = compute_utterance_match_ratio(&recognized_phonemes, units);

    let mut mora_prelim_pass = Vec::with_capacity(mora_plans.len());
    let mut mora_devoiced_used = vec![false; mora_plans.len()];
    let mut mora_particle_e_used = vec![false; mora_plans.len()];
    let mut accepted_allophone_notes = Vec::new();

    for (mora_idx, plan) in mora_plans.iter().enumerate() {
        let slice_units = &units[plan.unit_range.clone()];
        let slice_stats = &unit_stats[plan.unit_range.clone()];
        let prev_unit = plan
            .unit_range
            .start
            .checked_sub(1)
            .and_then(|idx| units.get(idx).zip(unit_stats.get(idx)));
        let (passed, used_devoiced, used_particle_e) = evaluate_mora_preliminary(
            plan,
            slice_units,
            slice_stats,
            prev_unit,
            avg_regular_vowel_frames,
            &probs,
            matrix.vocab_size,
            matrix.blank_id,
            &matrix.vocab,
            token_index,
        );
        mora_prelim_pass.push(passed);
        mora_devoiced_used[mora_idx] = used_devoiced;
        mora_particle_e_used[mora_idx] = used_particle_e;
    }

    let mut attempts = Vec::with_capacity(mora_plans.len());
    let mut correct_count = 0_usize;

    for (mora_idx, plan) in mora_plans.iter().enumerate() {
        let slice_units = &units[plan.unit_range.clone()];
        let slice_stats = &unit_stats[plan.unit_range.clone()];
        let mut passed = mora_prelim_pass[mora_idx];

        // Reject isolated single-phoneme coincidences (e.g. stray 'N' in English) on globally mismatched speech.
        if passed && slice_units.len() == 1 && global_match_ratio < MIN_UTTERANCE_MATCH_RATIO_FOR_ISOLATED_MORA {
            let left_passed = mora_idx > 0 && mora_prelim_pass[mora_idx - 1];
            let right_passed = mora_idx + 1 < mora_prelim_pass.len() && mora_prelim_pass[mora_idx + 1];
            if !left_passed && !right_passed {
                passed = false;
            }
        }

        let avg_gop = if slice_stats.is_empty() {
            0.0
        } else {
            slice_stats.iter().map(|s| s.gop_score).sum::<f32>() / slice_stats.len() as f32
        };

        let (heard_kana, confidence) = if passed {
            if mora_devoiced_used[mora_idx] {
                accepted_allophone_notes.push(format!(
                    "Accepted devoiced '{}' in voiceless context",
                    plan.kana
                ));
            }
            if plan.is_ga_row {
                accepted_allophone_notes.push(format!(
                    "Accepted standard [g]/[ŋ] realization for '{}'",
                    plan.kana
                ));
            }
            if slice_units.iter().any(|u| u.is_assimilated_n) {
                let matched_assimilated = slice_stats
                    .iter()
                    .filter_map(|s| s.best_symbol.as_deref())
                    .any(|sym| sym == "m" || sym == "n");
                if matched_assimilated {
                    accepted_allophone_notes
                        .push("Accepted assimilated syllabic nasal for 'ん'".to_string());
                } else {
                    accepted_allophone_notes
                        .push("Accepted standard syllabic nasal realization for 'ん'".to_string());
                }
            }
            if plan.allows_particle_ha
                && slice_stats
                    .first()
                    .and_then(|s| s.best_symbol.as_deref())
                    == Some("w")
            {
                accepted_allophone_notes
                    .push("Accepted topic particle [wa] realization for 'は'".to_string());
            }
            if mora_particle_e_used[mora_idx] && plan.kana == "へ" {
                accepted_allophone_notes
                    .push("Accepted directional particle [e] realization for 'へ'".to_string());
            }
            let conf = if mora_devoiced_used[mora_idx] {
                slice_stats
                    .first()
                    .map_or(avg_gop, |s| s.gop_score)
                    .clamp(0.55, 0.98)
            } else if mora_particle_e_used[mora_idx] {
                slice_stats
                    .last()
                    .map_or(avg_gop, |s| s.gop_score)
                    .clamp(0.55, 0.99)
            } else {
                avg_gop.clamp(0.0, 0.99)
            };
            (Some(plan.kana.clone()), conf)
        } else {
            let inferred_kana = infer_competing_kana_for_mora(
                &plan.kana,
                slice_stats,
                matrix,
                &probs,
            );
            let conf = if global_match_ratio < MIN_UTTERANCE_MATCH_RATIO_FOR_ISOLATED_MORA {
                (avg_gop * 0.2).clamp(0.0, 0.25)
            } else {
                avg_gop.clamp(0.0, 0.49)
            };
            (inferred_kana, conf)
        };

        let attempt = normalize_mora_attempt(MoraAttempt {
            event_id: None,
            device_id: None,
            card_id,
            expected_kana: plan.kana.clone(),
            heard_kana,
            confidence,
            recorded_at,
        });
        if attempt.is_correct() {
            correct_count = correct_count.saturating_add(1);
        }
        attempts.push(attempt);
    }

    let mora_accuracy_percent = (correct_count as f32 / mora_plans.len() as f32) * 100.0;
    Ok(MoraEvaluation {
        attempts,
        mora_accuracy_percent,
        scorer_name: scorer_name.to_string(),
        accepted_allophone_notes,
        recognized_phonemes,
        mora_spans,
    })
}

/// Converts katakana characters (`ァ..ヶ`) into hiragana while preserving other characters.
pub fn normalize_to_hiragana(input: &str) -> String {
    input
        .chars()
        .map(|ch| {
            let code = ch as u32;
            if (0x30A1..=0x30F6).contains(&code) {
                char::from_u32(code - 0x60).unwrap_or(ch)
            } else {
                ch
            }
        })
        .collect()
}

/// Segments a Japanese kana string into normalized hiragana morae, combining yōon digraphs.
pub fn segment_kana_into_morae(reading: &str) -> Vec<String> {
    let normalized = normalize_to_hiragana(reading);
    let mut morae: Vec<String> = Vec::new();

    for ch in normalized.chars() {
        if !is_scorable_kana_char(ch) {
            continue;
        }
        if is_combining_small_kana(ch)
            && let Some(prev) = morae.last_mut()
            && prev != "っ"
            && prev != "ん"
            && prev != "ー"
        {
            let mut combined = String::with_capacity(prev.len() + ch.len_utf8());
            combined.push_str(prev);
            combined.push(ch);
            if kana_to_openjtalk_phonemes(&combined).is_some() {
                *prev = combined;
                continue;
            }
        }
        morae.push(ch.to_string());
    }

    morae
}

fn are_kana_equivalent(expected: &str, heard: &str) -> bool {
    let left = normalize_to_hiragana(expected.trim());
    let right = normalize_to_hiragana(heard.trim());
    if left == right {
        return true;
    }

    matches!(
        (left.as_str(), right.as_str()),
        ("じ", "ぢ")
            | ("ぢ", "じ")
            | ("ず", "づ")
            | ("づ", "ず")
            | ("じゃ", "ぢゃ")
            | ("ぢゃ", "じゃ")
            | ("じゅ", "ぢゅ")
            | ("ぢゅ", "じゅ")
            | ("じょ", "ぢょ")
            | ("ぢょ", "じょ")
    )
}

/// Returns the standard Japanese allophone, equivalence, and devoicing rule for `kana`.
pub fn mora_equivalence_rule(kana: &str) -> MoraEquivalenceRule {
    let norm = normalize_to_hiragana(kana.trim());
    match norm.as_str() {
        "が" | "ぎ" | "ぐ" | "げ" | "ご" | "ぎゃ" | "ぎゅ" | "ぎょ" => {
            let (oral, nasal, approx) = ga_row_ipa(&norm);
            MoraEquivalenceRule {
                canonical_kana: norm.clone(),
                equivalent_kana: vec![norm],
                valid_realizations: vec![
                    realization(oral, "Standard oral voiced velar stop [g]", false),
                    realization(nasal, "Standard velar nasal allophone [ŋ] (bidakuon)", false),
                    realization(approx, "Intervocalic velar fricative [ɣ]", false),
                ],
                allows_vowel_devoicing: false,
            }
        }
        "ん" => MoraEquivalenceRule {
            canonical_kana: "ん".to_string(),
            equivalent_kana: vec!["ん".to_string()],
            valid_realizations: vec![
                realization("[m]", "Bilabial nasal assimilation before p/b/m", false),
                realization("[n]", "Alveolar nasal assimilation before t/d/n/r", false),
                realization("[ŋ]", "Velar nasal assimilation before k/g", false),
                realization("[ɴ]", "Word-final uvular nasal", false),
                realization("[ɰ̃]", "Nasalized glide before vowels/semivowels/fricatives", false),
            ],
            allows_vowel_devoicing: false,
        },
        "じ" | "ぢ" => MoraEquivalenceRule {
            canonical_kana: "じ".to_string(),
            equivalent_kana: vec!["じ".to_string(), "ぢ".to_string()],
            valid_realizations: vec![
                realization("[dʑi]", "Alveolo-palatal affricate realization", false),
                realization("[ʑi]", "Intervocalic alveolo-palatal fricative realization", false),
            ],
            allows_vowel_devoicing: false,
        },
        "ず" | "づ" => MoraEquivalenceRule {
            canonical_kana: "ず".to_string(),
            equivalent_kana: vec!["ず".to_string(), "づ".to_string()],
            valid_realizations: vec![
                realization("[dzɯ]", "Alveolar affricate realization", false),
                realization("[zɯ]", "Intervocalic alveolar fricative realization", false),
            ],
            allows_vowel_devoicing: false,
        },
        "じゃ" | "ぢゃ" => MoraEquivalenceRule {
            canonical_kana: "じゃ".to_string(),
            equivalent_kana: vec!["じゃ".to_string(), "ぢゃ".to_string()],
            valid_realizations: vec![
                realization("[dʑa]", "Alveolo-palatal affricate realization", false),
                realization("[ʑa]", "Intervocalic alveolo-palatal fricative realization", false),
            ],
            allows_vowel_devoicing: false,
        },
        "じゅ" | "ぢゅ" => MoraEquivalenceRule {
            canonical_kana: "じゅ".to_string(),
            equivalent_kana: vec!["じゅ".to_string(), "ぢゅ".to_string()],
            valid_realizations: vec![
                realization("[dʑɯ]", "Alveolo-palatal affricate realization", false),
                realization("[ʑɯ]", "Intervocalic alveolo-palatal fricative realization", false),
            ],
            allows_vowel_devoicing: false,
        },
        "じょ" | "ぢょ" => MoraEquivalenceRule {
            canonical_kana: "じょ".to_string(),
            equivalent_kana: vec!["じょ".to_string(), "ぢょ".to_string()],
            valid_realizations: vec![
                realization("[dʑo]", "Alveolo-palatal affricate realization", false),
                realization("[ʑo]", "Intervocalic alveolo-palatal fricative realization", false),
            ],
            allows_vowel_devoicing: false,
        },
        _ => {
            if let Some((voiced_ipa, devoiced_ipa)) = devoicable_high_vowel_ipa(&norm) {
                MoraEquivalenceRule {
                    canonical_kana: norm.clone(),
                    equivalent_kana: vec![norm],
                    valid_realizations: vec![
                        realization(voiced_ipa, "Standard voiced high-vowel realization", false),
                        realization(
                            devoiced_ipa,
                            "Standard devoiced mora with sustained voiceless consonant beat",
                            true,
                        ),
                    ],
                    allows_vowel_devoicing: true,
                }
            } else {
                MoraEquivalenceRule {
                    canonical_kana: norm.clone(),
                    equivalent_kana: vec![norm.clone()],
                    valid_realizations: vec![realization(
                        &format!("/{norm}/"),
                        "Standard modal mora realization",
                        false,
                    )],
                    allows_vowel_devoicing: false,
                }
            }
        }
    }
}

fn is_devoicing_environment(morae: &[String], index: usize) -> bool {
    let Some(current) = morae.get(index) else {
        return false;
    };
    if !mora_equivalence_rule(current).allows_vowel_devoicing {
        return false;
    }

    match morae.get(index + 1) {
        None => true,
        Some(next) => has_voiceless_onset(next),
    }
}

#[cfg(test)]
fn accepts_devoiced_realization(
    morae: &[String],
    index: usize,
    segment_duration_ms: f32,
    expected_mora_duration_ms: f32,
    unvoiced_rms: f32,
) -> bool {
    if !is_devoicing_environment(morae, index) {
        return false;
    }
    if !segment_duration_ms.is_finite()
        || !expected_mora_duration_ms.is_finite()
        || expected_mora_duration_ms <= 0.0
        || !unvoiced_rms.is_finite()
    {
        return false;
    }

    segment_duration_ms >= expected_mora_duration_ms * 0.65 && unvoiced_rms >= 0.008
}

#[cfg(test)]
fn accepts_phonetic_realization(
    expected_kana: &str,
    realization_ipa: &str,
    next_mora: Option<&str>,
) -> bool {
    let norm_expected = normalize_to_hiragana(expected_kana.trim());
    let rule = mora_equivalence_rule(&norm_expected);
    let trimmed_ipa = realization_ipa.trim();

    let Some(matched) = rule
        .valid_realizations
        .iter()
        .find(|entry| entry.ipa == trimmed_ipa)
    else {
        return false;
    };

    if !matched.is_devoiced {
        return true;
    }

    let morae = match next_mora {
        Some(next) => vec![norm_expected, normalize_to_hiragana(next.trim())],
        None => vec![norm_expected],
    };
    is_devoicing_environment(&morae, 0)
}

fn normalize_mora_attempt(mut attempt: MoraAttempt) -> MoraAttempt {
    attempt.expected_kana = normalize_to_hiragana(attempt.expected_kana.trim());
    if let Some(heard) = attempt.heard_kana.take() {
        let norm_heard = normalize_to_hiragana(heard.trim());
        if are_kana_equivalent(&attempt.expected_kana, &norm_heard) {
            attempt.heard_kana = Some(attempt.expected_kana.clone());
        } else {
            attempt.heard_kana = Some(norm_heard);
        }
    }
    attempt
}

#[cfg(test)]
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

#[cfg(test)]
fn top_mistakes_for_kana(stats: &KanaStats) -> Vec<KanaMistakeEntry> {
    stats.top_mistakes(5)
}

#[cfg(test)]
fn format_kana_breakdown(stats: &KanaStats) -> String {
    stats.format_breakdown()
}

fn kana_to_openjtalk_phonemes(kana: &str) -> Option<&'static [&'static str]> {
    let slice: &'static [&'static str] = match kana {
        "あ" => &["a"],
        "い" => &["i"],
        "う" => &["u"],
        "え" => &["e"],
        "お" => &["o"],
        "ぁ" => &["a"],
        "ぃ" => &["i"],
        "ぅ" => &["u"],
        "ぇ" => &["e"],
        "ぉ" => &["o"],
        "か" => &["k", "a"],
        "き" => &["k", "i"],
        "く" => &["k", "u"],
        "け" => &["k", "e"],
        "こ" => &["k", "o"],
        "が" => &["g", "a"],
        "ぎ" => &["g", "i"],
        "ぐ" => &["g", "u"],
        "げ" => &["g", "e"],
        "ご" => &["g", "o"],
        "さ" => &["s", "a"],
        "し" => &["sh", "i"],
        "す" => &["s", "u"],
        "せ" => &["s", "e"],
        "そ" => &["s", "o"],
        "ざ" => &["z", "a"],
        "じ" | "ぢ" => &["j", "i"],
        "ず" | "づ" => &["z", "u"],
        "ぜ" => &["z", "e"],
        "ぞ" => &["z", "o"],
        "た" => &["t", "a"],
        "ち" => &["ch", "i"],
        "つ" => &["ts", "u"],
        "て" => &["t", "e"],
        "と" => &["t", "o"],
        "だ" => &["d", "a"],
        "で" => &["d", "e"],
        "ど" => &["d", "o"],
        "な" => &["n", "a"],
        "に" => &["n", "i"],
        "ぬ" => &["n", "u"],
        "ね" => &["n", "e"],
        "の" => &["n", "o"],
        "は" => &["h", "a"],
        "ひ" => &["h", "i"],
        "ふ" => &["f", "u"],
        "へ" => &["h", "e"],
        "ほ" => &["h", "o"],
        "ば" => &["b", "a"],
        "び" => &["b", "i"],
        "ぶ" => &["b", "u"],
        "べ" => &["b", "e"],
        "ぼ" => &["b", "o"],
        "ぱ" => &["p", "a"],
        "ぴ" => &["p", "i"],
        "ぷ" => &["p", "u"],
        "ぺ" => &["p", "e"],
        "ぽ" => &["p", "o"],
        "ま" => &["m", "a"],
        "み" => &["m", "i"],
        "む" => &["m", "u"],
        "め" => &["m", "e"],
        "も" => &["m", "o"],
        "や" | "ゃ" => &["y", "a"],
        "ゆ" | "ゅ" => &["y", "u"],
        "よ" | "ょ" => &["y", "o"],
        "ら" => &["r", "a"],
        "り" => &["r", "i"],
        "る" => &["r", "u"],
        "れ" => &["r", "e"],
        "ろ" => &["r", "o"],
        "わ" | "ゎ" => &["w", "a"],
        "ゐ" => &["i"],
        "ゑ" => &["e"],
        "を" => &["o"],
        "ん" => &["N"],
        "っ" => &["cl"],
        "ゔ" => &["v", "u"],
        "きゃ" => &["ky", "a"],
        "きゅ" => &["ky", "u"],
        "きょ" => &["ky", "o"],
        "ぎゃ" => &["gy", "a"],
        "ぎゅ" => &["gy", "u"],
        "ぎょ" => &["gy", "o"],
        "しゃ" => &["sh", "a"],
        "しゅ" => &["sh", "u"],
        "しぇ" => &["sh", "e"],
        "しょ" => &["sh", "o"],
        "じゃ" | "ぢゃ" => &["j", "a"],
        "じゅ" | "ぢゅ" => &["j", "u"],
        "じぇ" | "ぢぇ" => &["j", "e"],
        "じょ" | "ぢょ" => &["j", "o"],
        "ちゃ" => &["ch", "a"],
        "ちゅ" => &["ch", "u"],
        "ちぇ" => &["ch", "e"],
        "ちょ" => &["ch", "o"],
        "にゃ" => &["ny", "a"],
        "にゅ" => &["ny", "u"],
        "にょ" => &["ny", "o"],
        "ひゃ" => &["hy", "a"],
        "ひゅ" => &["hy", "u"],
        "ひょ" => &["hy", "o"],
        "びゃ" => &["by", "a"],
        "びゅ" => &["by", "u"],
        "びょ" => &["by", "o"],
        "ぴゃ" => &["py", "a"],
        "ぴゅ" => &["py", "u"],
        "ぴょ" => &["py", "o"],
        "みゃ" => &["my", "a"],
        "みゅ" => &["my", "u"],
        "みょ" => &["my", "o"],
        "りゃ" => &["ry", "a"],
        "りゅ" => &["ry", "u"],
        "りょ" => &["ry", "o"],
        "ふぁ" => &["f", "a"],
        "ふぃ" => &["f", "i"],
        "ふぇ" => &["f", "e"],
        "ふぉ" => &["f", "o"],
        "てぃ" => &["ty", "i"],
        "てゅ" => &["ty", "u"],
        "でぃ" => &["dy", "i"],
        "でゅ" => &["dy", "u"],
        "すぃ" => &["s", "i"],
        "ずぃ" => &["z", "i"],
        "とぅ" => &["t", "u"],
        "どぅ" => &["d", "u"],
        "うぁ" => &["w", "a"],
        "うぃ" => &["w", "i"],
        "うぇ" => &["w", "e"],
        "うぉ" => &["w", "o"],
        "いぇ" => &["y", "e"],
        "つぁ" => &["ts", "a"],
        "つぃ" => &["ts", "i"],
        "つぇ" => &["ts", "e"],
        "つぉ" => &["ts", "o"],
        "くぁ" => &["kw", "a"],
        "くぃ" => &["kw", "i"],
        "くぇ" => &["kw", "e"],
        "くぉ" => &["kw", "o"],
        "ぐぁ" => &["gw", "a"],
        "ぐぃ" => &["gw", "i"],
        "ぐぇ" => &["gw", "e"],
        "ぐぉ" => &["gw", "o"],
        "ふゅ" => &["fy", "u"],
        "ゔぁ" => &["v", "a"],
        "ゔぃ" => &["v", "i"],
        "ゔぇ" => &["v", "e"],
        "ゔぉ" => &["v", "o"],
        "ゔゅ" => &["by", "u"],
        _ => return None,
    };
    Some(slice)
}

pub(crate) fn phonemes_to_kana(phonemes: &[&str]) -> Option<&'static str> {
    match phonemes {
        ["a"] => Some("あ"),
        ["i"] | ["I"] => Some("い"),
        ["u"] | ["U"] => Some("う"),
        ["e"] => Some("え"),
        ["o"] => Some("お"),
        ["N"] | ["m"] | ["n"] => Some("ん"),
        ["cl"] => Some("っ"),
        ["k", "a"] => Some("か"),
        ["k", "i"] | ["k", "I"] | ["ky", "i"] | ["ky", "I"] => Some("き"),
        ["k", "u"] | ["k", "U"] => Some("く"),
        ["k", "e"] => Some("け"),
        ["k", "o"] => Some("こ"),
        ["g", "a"] => Some("が"),
        ["g", "i"] | ["gy", "i"] => Some("ぎ"),
        ["g", "u"] => Some("ぐ"),
        ["g", "e"] => Some("げ"),
        ["g", "o"] => Some("ご"),
        ["s", "a"] => Some("さ"),
        ["sh", "i"] | ["sh", "I"] => Some("し"),
        ["s", "u"] | ["s", "U"] => Some("す"),
        ["s", "e"] => Some("せ"),
        ["s", "o"] => Some("そ"),
        ["z", "a"] => Some("ざ"),
        ["j", "i"] | ["j", "I"] => Some("じ"),
        ["z", "u"] | ["z", "U"] => Some("ず"),
        ["z", "e"] => Some("ぜ"),
        ["z", "o"] => Some("ぞ"),
        ["t", "a"] => Some("た"),
        ["ch", "i"] | ["ch", "I"] => Some("ち"),
        ["ts", "u"] | ["ts", "U"] => Some("つ"),
        ["t", "e"] => Some("て"),
        ["t", "o"] => Some("と"),
        ["d", "a"] => Some("だ"),
        ["d", "e"] => Some("で"),
        ["d", "o"] => Some("ど"),
        ["n", "a"] => Some("な"),
        ["n", "i"] | ["ny", "i"] => Some("に"),
        ["n", "u"] => Some("ぬ"),
        ["n", "e"] => Some("ね"),
        ["n", "o"] => Some("の"),
        ["h", "a"] => Some("は"),
        ["h", "i"] | ["h", "I"] | ["hy", "i"] | ["hy", "I"] => Some("ひ"),
        ["f", "u"] | ["f", "U"] => Some("ふ"),
        ["h", "e"] => Some("へ"),
        ["h", "o"] => Some("ほ"),
        ["b", "a"] => Some("ば"),
        ["b", "i"] | ["by", "i"] => Some("び"),
        ["b", "u"] => Some("ぶ"),
        ["b", "e"] => Some("べ"),
        ["b", "o"] => Some("ぼ"),
        ["p", "a"] => Some("ぱ"),
        ["p", "i"] | ["p", "I"] | ["py", "i"] | ["py", "I"] => Some("ぴ"),
        ["p", "u"] | ["p", "U"] => Some("ぷ"),
        ["p", "e"] => Some("ぺ"),
        ["p", "o"] => Some("ぽ"),
        ["m", "a"] => Some("ま"),
        ["m", "i"] | ["my", "i"] => Some("み"),
        ["m", "u"] => Some("む"),
        ["m", "e"] => Some("め"),
        ["m", "o"] => Some("も"),
        ["y", "a"] => Some("や"),
        ["y", "u"] => Some("ゆ"),
        ["y", "o"] => Some("よ"),
        ["r", "a"] => Some("ら"),
        ["r", "i"] | ["ry", "i"] => Some("り"),
        ["r", "u"] => Some("る"),
        ["r", "e"] => Some("れ"),
        ["r", "o"] => Some("ろ"),
        ["w", "a"] => Some("わ"),
        ["v", "u"] => Some("ゔ"),
        ["ky", "a"] => Some("きゃ"),
        ["ky", "u"] => Some("きゅ"),
        ["ky", "o"] => Some("きょ"),
        ["gy", "a"] => Some("ぎゃ"),
        ["gy", "u"] => Some("ぎゅ"),
        ["gy", "o"] => Some("ぎょ"),
        ["sh", "a"] => Some("しゃ"),
        ["sh", "u"] => Some("しゅ"),
        ["sh", "e"] => Some("しぇ"),
        ["sh", "o"] => Some("しょ"),
        ["j", "a"] => Some("じゃ"),
        ["j", "u"] => Some("じゅ"),
        ["j", "e"] => Some("じぇ"),
        ["j", "o"] => Some("じょ"),
        ["ch", "a"] => Some("ちゃ"),
        ["ch", "u"] => Some("ちゅ"),
        ["ch", "e"] => Some("ちぇ"),
        ["ch", "o"] => Some("ちょ"),
        ["ny", "a"] => Some("にゃ"),
        ["ny", "u"] => Some("にゅ"),
        ["ny", "o"] => Some("にょ"),
        ["hy", "a"] => Some("ひゃ"),
        ["hy", "u"] => Some("ひゅ"),
        ["hy", "o"] => Some("ひょ"),
        ["by", "a"] => Some("びゃ"),
        ["by", "u"] => Some("びゅ"),
        ["by", "o"] => Some("びょ"),
        ["py", "a"] => Some("ぴゃ"),
        ["py", "u"] => Some("ぴゅ"),
        ["py", "o"] => Some("ぴょ"),
        ["my", "a"] => Some("みゃ"),
        ["my", "u"] => Some("みゅ"),
        ["my", "o"] => Some("みょ"),
        ["ry", "a"] => Some("りゃ"),
        ["ry", "u"] => Some("りゅ"),
        ["ry", "o"] => Some("りょ"),
        ["f", "a"] => Some("ふぁ"),
        ["f", "i"] | ["fy", "i"] => Some("ふぃ"),
        ["f", "e"] => Some("ふぇ"),
        ["f", "o"] => Some("ふぉ"),
        ["ty", "i"] | ["ty", "I"] => Some("てぃ"),
        ["ty", "u"] | ["ty", "U"] => Some("てゅ"),
        ["dy", "i"] | ["dy", "I"] => Some("でぃ"),
        ["dy", "u"] | ["dy", "U"] => Some("でゅ"),
        ["s", "i"] | ["s", "I"] => Some("すぃ"),
        ["z", "i"] => Some("ずぃ"),
        ["t", "u"] | ["t", "U"] => Some("とぅ"),
        ["d", "u"] => Some("どぅ"),
        ["w", "i"] => Some("うぃ"),
        ["w", "e"] => Some("うぇ"),
        ["w", "o"] => Some("うぉ"),
        ["y", "e"] => Some("いぇ"),
        ["ts", "a"] => Some("つぁ"),
        ["ts", "i"] | ["ts", "I"] => Some("つぃ"),
        ["ts", "e"] => Some("つぇ"),
        ["ts", "o"] => Some("つぉ"),
        ["kw", "a"] => Some("くぁ"),
        ["kw", "i"] => Some("くぃ"),
        ["kw", "e"] => Some("くぇ"),
        ["kw", "o"] => Some("くぉ"),
        ["gw", "a"] => Some("ぐぁ"),
        ["gw", "i"] => Some("ぐぃ"),
        ["gw", "e"] => Some("ぐぇ"),
        ["gw", "o"] => Some("ぐぉ"),
        ["fy", "u"] => Some("ふゅ"),
        ["v", "a"] => Some("ゔぁ"),
        ["v", "i"] => Some("ゔぃ"),
        ["v", "e"] => Some("ゔぇ"),
        ["v", "o"] => Some("ゔぉ"),
        _ => None,
    }
}

/// Groups decoded HuBERT CTC phoneme tokens into Japanese morae, falling back to raw phoneme clusters when unmapped.
pub(crate) fn group_ctc_phonemes_into_mora_units(phonemes: &[String]) -> Vec<DerivedMoraUnit> {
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
            continue;
        }

        if i + 1 < phonemes.len() && !is_vowel_symbol(p0) && is_vowel_symbol(&phonemes[i + 1]) {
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
    vocab
        .iter()
        .enumerate()
        .map(|(idx, sym)| (sym.as_str(), idx))
        .collect()
}

fn build_target_phoneme_plan(
    morae: &[String],
    token_index: &HashMap<&str, usize>,
    is_sentence: bool,
    reference_mora_phonemes: Option<&[Vec<String>]>,
) -> Result<(Vec<TargetPhonemeUnit>, Vec<MoraPlan>)> {
    let mut units = Vec::new();
    let mut plans = Vec::with_capacity(morae.len());
    let mut last_vowel: Option<&'static str> = None;

    for (mora_idx, mora) in morae.iter().enumerate() {
        let ref_mora_syms = reference_mora_phonemes
            .and_then(|list| list.get(mora_idx))
            .filter(|syms| !syms.is_empty())
            .map(Vec::as_slice);
        let plan = append_kana_mora_units(
            mora,
            morae.get(mora_idx + 1).map(String::as_str),
            is_devoicing_environment(morae, mora_idx),
            is_sentence,
            ref_mora_syms,
            token_index,
            &mut last_vowel,
            &mut units,
        )?;
        plans.push(plan);
    }

    Ok((units, plans))
}

fn build_derived_phoneme_plan(
    derived_units: &[DerivedMoraUnit],
    token_index: &HashMap<&str, usize>,
    is_sentence: bool,
) -> Result<(Vec<TargetPhonemeUnit>, Vec<MoraPlan>)> {
    let labels: Vec<String> = derived_units.iter().map(|u| u.label.clone()).collect();
    let mut units = Vec::new();
    let mut plans = Vec::with_capacity(derived_units.len());
    let mut last_vowel: Option<&'static str> = None;

    for (mora_idx, derived) in derived_units.iter().enumerate() {
        let ref_syms = (!derived.phonemes.is_empty()).then_some(derived.phonemes.as_slice());
        if kana_to_openjtalk_phonemes(&derived.label).is_some() || derived.label == "ー" {
            let plan = append_kana_mora_units(
                &derived.label,
                labels.get(mora_idx + 1).map(String::as_str),
                is_devoicing_environment(&labels, mora_idx),
                is_sentence,
                ref_syms,
                token_index,
                &mut last_vowel,
                &mut units,
            )?;
            plans.push(plan);
        } else {
            let plan = append_raw_phoneme_cluster_units(
                &derived.label,
                &derived.phonemes,
                token_index,
                &mut last_vowel,
                &mut units,
            )?;
            plans.push(plan);
        }
    }

    Ok((units, plans))
}

#[allow(clippy::too_many_arguments)]
fn append_kana_mora_units(
    mora: &str,
    next_mora: Option<&str>,
    devoicing_env: bool,
    is_sentence: bool,
    ref_mora_syms: Option<&[String]>,
    token_index: &HashMap<&str, usize>,
    last_vowel: &mut Option<&'static str>,
    units: &mut Vec<TargetPhonemeUnit>,
) -> Result<MoraPlan> {
    let start_unit = units.len();
    let ga_row = is_ga_row(mora);
    let allows_particle_ha = is_sentence && mora == "は";
    let allows_particle_e = is_sentence && mora == "へ";

    if mora == "ー" {
        let vowel = last_vowel.unwrap_or("a");
        let mut allowed_symbols = vec![vowel.to_string()];
        if let Some(ref_syms) = ref_mora_syms
            && ref_syms.len() == 1
            && token_index.contains_key(ref_syms[0].as_str())
            && !allowed_symbols.contains(&ref_syms[0])
        {
            allowed_symbols.push(ref_syms[0].clone());
        }
        let allowed_ids = resolve_token_ids(&allowed_symbols, token_index)?;
        units.push(TargetPhonemeUnit {
            canonical_symbol: vowel.to_string(),
            allowed_symbols,
            allowed_ids,
            is_vowel: true,
            is_devoicable_vowel: false,
            is_choonpu: true,
            is_assimilated_n: false,
            is_optional_onset: false,
            is_particle_ha_onset: false,
        });
        return Ok(MoraPlan {
            kana: mora.to_string(),
            unit_range: start_unit..units.len(),
            is_ga_row: false,
            is_devoicing_env: false,
            allows_particle_ha: false,
            allows_onset_elision: false,
            allows_coda_elision: false,
        });
    }

    let Some(phonemes) = kana_to_openjtalk_phonemes(mora) else {
        bail!("Unsupported Japanese mora '{mora}' in phoneme target mapping");
    };

    let mut allows_onset_elision = allows_particle_e;
    let mut allows_coda_elision = false;
    let ref_single_sym = ref_mora_syms.and_then(|syms| (syms.len() == 1).then(|| &syms[0]));
    if phonemes.len() == 2
        && let Some(single) = ref_single_sym
        && token_index.contains_key(single.as_str())
    {
        if is_vowel_symbol(single) {
            allows_onset_elision = true;
        } else {
            allows_coda_elision = true;
        }
    }

    let ref_has_devoiced_vowel = ref_mora_syms
        .is_some_and(|syms| syms.iter().any(|s| s == "I" || s == "U"));

    for (pos, &sym) in phonemes.iter().enumerate() {
        let is_vowel = is_vowel_symbol(sym);
        if is_vowel {
            *last_vowel = Some(sym);
        }

        let mut allowed_symbols = vec![sym.to_string()];
        let mut is_devoicable_vowel = false;
        let mut is_assimilated_n = false;
        let mut is_optional_onset = false;
        let mut is_particle_ha_onset = false;

        if sym == "N" {
            is_assimilated_n = true;
            if let Some(next_kana) = next_mora
                && let Some(next_phonemes) = kana_to_openjtalk_phonemes(next_kana)
                && let Some(&next_onset) = next_phonemes.first()
            {
                if matches!(next_onset, "p" | "b" | "m" | "py" | "by" | "my") {
                    allowed_symbols.push("m".to_string());
                } else if matches!(
                    next_onset,
                    "t" | "d" | "n" | "r" | "ts" | "ty" | "dy" | "ny" | "ry" | "ch"
                ) {
                    allowed_symbols.push("n".to_string());
                }
            }
        } else if is_vowel && (devoicing_env || ref_has_devoiced_vowel) && pos + 1 == phonemes.len()
        {
            if sym == "i" {
                allowed_symbols.push("I".to_string());
                is_devoicable_vowel = true;
            } else if sym == "u" {
                allowed_symbols.push("U".to_string());
                is_devoicable_vowel = true;
            }
        } else if allows_particle_ha && sym == "h" && pos == 0 {
            allowed_symbols.push("w".to_string());
            is_particle_ha_onset = true;
        } else if allows_onset_elision && pos == 0 && !is_vowel {
            is_optional_onset = true;
        } else if !is_vowel
            && let Some(alt_consonant) = consonant_allophone(sym, phonemes.get(pos + 1).copied())
        {
            allowed_symbols.push(alt_consonant.to_string());
        }

        if let Some(ref_syms) = ref_mora_syms {
            if ref_syms.len() == phonemes.len() {
                let ref_sym = &ref_syms[pos];
                if token_index.contains_key(ref_sym.as_str())
                    && !allowed_symbols.contains(ref_sym)
                {
                    allowed_symbols.push(ref_sym.clone());
                }
            } else if phonemes.len() == 2
                && let Some(single) = ref_single_sym
                && token_index.contains_key(single.as_str())
                && ((is_vowel_symbol(single) && pos == 1)
                    || (!is_vowel_symbol(single) && pos == 0))
                && !allowed_symbols.contains(single)
            {
                allowed_symbols.push(single.clone());
            }
        }

        let allowed_ids = resolve_token_ids(&allowed_symbols, token_index)?;
        units.push(TargetPhonemeUnit {
            canonical_symbol: sym.to_string(),
            allowed_symbols,
            allowed_ids,
            is_vowel,
            is_devoicable_vowel,
            is_choonpu: false,
            is_assimilated_n,
            is_optional_onset,
            is_particle_ha_onset,
        });
    }

    Ok(MoraPlan {
        kana: mora.to_string(),
        unit_range: start_unit..units.len(),
        is_ga_row: ga_row,
        is_devoicing_env: devoicing_env || ref_has_devoiced_vowel,
        allows_particle_ha,
        allows_onset_elision,
        allows_coda_elision,
    })
}

fn append_raw_phoneme_cluster_units(
    label: &str,
    phonemes: &[String],
    token_index: &HashMap<&str, usize>,
    last_vowel: &mut Option<&'static str>,
    units: &mut Vec<TargetPhonemeUnit>,
) -> Result<MoraPlan> {
    if phonemes.is_empty() {
        bail!("Empty phoneme cluster for derived unit '{label}'");
    }
    let start_unit = units.len();
    for (pos, sym) in phonemes.iter().enumerate() {
        let is_vowel = is_vowel_symbol(sym);
        if let Some(canonical_v) = match sym.as_str() {
            "a" => Some("a"),
            "i" | "I" => Some("i"),
            "u" | "U" => Some("u"),
            "e" => Some("e"),
            "o" => Some("o"),
            _ => None,
        } {
            *last_vowel = Some(canonical_v);
        }

        let mut allowed_symbols = vec![sym.clone()];
        let is_devoicable_vowel = matches!(sym.as_str(), "i" | "I" | "u" | "U");
        match sym.as_str() {
            "i" => allowed_symbols.push("I".to_string()),
            "I" => allowed_symbols.push("i".to_string()),
            "u" => allowed_symbols.push("U".to_string()),
            "U" => allowed_symbols.push("u".to_string()),
            _ => {}
        }
        if !is_vowel
            && let Some(alt) =
                consonant_allophone(sym, phonemes.get(pos + 1).map(String::as_str))
            && !allowed_symbols.iter().any(|s| s == alt)
        {
            allowed_symbols.push(alt.to_string());
        }

        let allowed_ids = resolve_token_ids(&allowed_symbols, token_index)?;
        units.push(TargetPhonemeUnit {
            canonical_symbol: sym.clone(),
            allowed_symbols,
            allowed_ids,
            is_vowel,
            is_devoicable_vowel,
            is_choonpu: false,
            is_assimilated_n: sym == "N",
            is_optional_onset: false,
            is_particle_ha_onset: false,
        });
    }

    Ok(MoraPlan {
        kana: label.to_string(),
        unit_range: start_unit..units.len(),
        is_ga_row: false,
        is_devoicing_env: phonemes.iter().any(|s| matches!(s.as_str(), "I" | "U")),
        allows_particle_ha: false,
        allows_onset_elision: false,
        allows_coda_elision: false,
    })
}

fn resolve_token_ids(
    symbols: &[String],
    token_index: &HashMap<&str, usize>,
) -> Result<Vec<usize>> {
    let mut ids = Vec::new();
    for sym in symbols {
        if let Some(&id) = token_index.get(sym.as_str()) {
            ids.push(id);
        }
    }
    if ids.is_empty() {
        bail!(
            "Phoneme model vocabulary does not contain any required symbols from {symbols:?}"
        );
    }
    Ok(ids)
}

fn consonant_allophone(consonant: &str, next_vowel: Option<&str>) -> Option<&'static str> {
    if next_vowel == Some("i") {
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
    match consonant {
        "v" => Some("b"),
        _ => None,
    }
}

fn is_vowel_symbol(sym: &str) -> bool {
    matches!(sym, "a" | "i" | "u" | "e" | "o" | "I" | "U")
}

fn is_non_speech_symbol(sym: &str) -> bool {
    matches!(sym, "PAD" | "UNK" | "SOS" | "EOS" | "pau" | "sil")
}

fn compute_frame_log_softmax(matrix: &CtcLogitsMatrix) -> (Vec<f32>, Vec<f32>) {
    let total = matrix.frames * matrix.vocab_size;
    let mut log_probs = vec![f32::NEG_INFINITY; total];
    let mut probs = vec![0.0_f32; total];

    for t in 0..matrix.frames {
        let row_start = t * matrix.vocab_size;
        let row = &matrix.logits[row_start..row_start + matrix.vocab_size];
        let max_logit = row
            .iter()
            .copied()
            .filter(|v| v.is_finite())
            .fold(f32::NEG_INFINITY, f32::max);
        if !max_logit.is_finite() {
            probs[row_start + matrix.blank_id] = 1.0;
            log_probs[row_start + matrix.blank_id] = 0.0;
            continue;
        }

        let mut exp_sum = 0.0_f64;
        for &val in row {
            if val.is_finite() {
                exp_sum += f64::from(val - max_logit).exp();
            }
        }
        let log_norm = max_logit + (exp_sum.max(1e-30).ln() as f32);

        for c in 0..matrix.vocab_size {
            let val = row[c];
            if val.is_finite() {
                let lp = val - log_norm;
                log_probs[row_start + c] = lp;
                probs[row_start + c] = lp.exp();
            }
        }
    }

    (log_probs, probs)
}

fn argmax_prob(row: &[f32], default_id: usize) -> (usize, f32) {
    let mut best_id = default_id;
    let mut best_prob = -1.0_f32;
    for (id, &p) in row.iter().enumerate() {
        if p > best_prob {
            best_prob = p;
            best_id = id;
        }
    }
    (best_id, best_prob)
}

fn greedy_ctc_decode(matrix: &CtcLogitsMatrix, probs: &[f32]) -> Vec<String> {
    let mut decoded = Vec::new();
    let mut prev_id: Option<usize> = None;

    for t in 0..matrix.frames {
        let row = &probs[t * matrix.vocab_size..(t + 1) * matrix.vocab_size];
        let (best_id, _) = argmax_prob(row, matrix.blank_id);

        if best_id != matrix.blank_id && Some(best_id) != prev_id {
            let sym = matrix.vocab[best_id].as_str();
            if !is_non_speech_symbol(sym) {
                decoded.push(sym.to_string());
            }
        }
        prev_id = Some(best_id);
    }

    decoded
}

fn log_sum_exp_slice(values: &[f32]) -> f32 {
    let max_v = values
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .fold(f32::NEG_INFINITY, f32::max);
    if !max_v.is_finite() {
        return -60.0;
    }
    let sum: f64 = values
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .map(|v| f64::from(v - max_v).exp())
        .sum();
    (max_v + (sum.max(1e-30).ln() as f32)).max(-60.0)
}

fn viterbi_forced_align_units(
    frames: usize,
    vocab_size: usize,
    blank_id: usize,
    log_probs: &[f32],
    units: &[TargetPhonemeUnit],
) -> Vec<(usize, usize)> {
    if units.is_empty() || frames == 0 {
        return vec![(0, 0); units.len()];
    }

    let num_states = 2 * units.len() + 1;
    let mut emission = vec![-60.0_f32; frames * num_states];
    let mut allowed_scratch = Vec::with_capacity(4);

    for t in 0..frames {
        let row = &log_probs[t * vocab_size..(t + 1) * vocab_size];
        let blank_lp = row[blank_id].max(-60.0);
        for k in 0..=units.len() {
            emission[t * num_states + 2 * k] = blank_lp;
        }
        for (k, unit) in units.iter().enumerate() {
            allowed_scratch.clear();
            for &id in &unit.allowed_ids {
                allowed_scratch.push(row[id]);
            }
            emission[t * num_states + (2 * k + 1)] = log_sum_exp_slice(&allowed_scratch);
        }
    }

    let mut dp = vec![f32::NEG_INFINITY; frames * num_states];
    let mut back = vec![0_usize; frames * num_states];
    dp[0] = emission[0];
    if num_states > 1 {
        dp[1] = emission[1];
    }
    if units.first().is_some_and(|u| u.is_optional_onset) && num_states > 3 {
        dp[3] = emission[3];
    }

    for t in 1..frames {
        let prev_row = (t - 1) * num_states;
        let curr_row = t * num_states;

        for s in 0..num_states {
            let mut best_prev = dp[prev_row + s];
            let mut best_idx = s;

            if s >= 1 && dp[prev_row + s - 1] > best_prev {
                best_prev = dp[prev_row + s - 1];
                best_idx = s - 1;
            }

            if s >= 2 && s % 2 == 1 {
                let unit_idx = (s - 1) / 2;
                let prev_unit_idx = unit_idx - 1;
                let prev_distinct = if units[unit_idx].is_particle_ha_onset
                    || units[prev_unit_idx].is_particle_ha_onset
                {
                    true
                } else {
                    units[unit_idx].canonical_symbol != units[prev_unit_idx].canonical_symbol
                };
                let allow_choonpu_merge = units[unit_idx].is_choonpu;
                if (prev_distinct || allow_choonpu_merge) && dp[prev_row + s - 2] > best_prev {
                    best_prev = dp[prev_row + s - 2];
                    best_idx = s - 2;
                }

                if units[prev_unit_idx].is_optional_onset {
                    if s >= 3 && dp[prev_row + s - 3] > best_prev {
                        best_prev = dp[prev_row + s - 3];
                        best_idx = s - 3;
                    }
                    if s >= 4 {
                        let skip_prev_idx = unit_idx - 2;
                        let skip_distinct = units[unit_idx].canonical_symbol
                            != units[skip_prev_idx].canonical_symbol;
                        if skip_distinct && dp[prev_row + s - 4] > best_prev {
                            best_prev = dp[prev_row + s - 4];
                            best_idx = s - 4;
                        }
                    }
                }
            }

            if best_prev.is_finite() {
                dp[curr_row + s] = best_prev + emission[curr_row + s];
                back[curr_row + s] = best_idx;
            }
        }
    }

    let last_row = (frames - 1) * num_states;
    let mut state = if num_states >= 2 && dp[last_row + num_states - 2] > dp[last_row + num_states - 1] {
        num_states - 2
    } else {
        num_states - 1
    };

    if !dp[last_row + state].is_finite() {
        return proportional_fallback_spans(frames, units.len());
    }

    let mut path = vec![0_usize; frames];
    for t in (0..frames).rev() {
        path[t] = state;
        if t > 0 {
            state = back[t * num_states + state];
        }
    }

    let mut spans = vec![(usize::MAX, 0_usize); units.len()];
    for (t, &s) in path.iter().enumerate() {
        if s % 2 == 1 {
            let unit_idx = (s - 1) / 2;
            let entry = &mut spans[unit_idx];
            entry.0 = entry.0.min(t);
            entry.1 = entry.1.max(t);
        }
    }

    for k in 0..spans.len() {
        if spans[k].0 == usize::MAX {
            if units[k].is_optional_onset
                && k + 1 < spans.len()
                && spans[k + 1].0 != usize::MAX
            {
                let next_start = spans[k + 1].0;
                spans[k] = (next_start, next_start);
            } else {
                let fallback = (k * frames) / units.len().max(1);
                spans[k] = (fallback, fallback);
            }
        }
    }

    spans
}

fn build_mora_time_spans(
    mora_plans: &[MoraPlan],
    units: &[TargetPhonemeUnit],
    unit_spans: &[(usize, usize)],
    total_frames: usize,
    audio_duration_ms: f32,
    edge_pad_ms: f32,
) -> Vec<MoraTimeSpan> {
    if total_frames == 0 || mora_plans.is_empty() {
        return Vec::new();
    }

    let safe_duration_ms = audio_duration_ms.max(0.0);
    let padded_duration_ms = safe_duration_ms + 2.0 * edge_pad_ms.max(0.0);
    let frame_dur_ms = if padded_duration_ms > 0.0 {
        padded_duration_ms / total_frames as f32
    } else {
        0.0
    };

    let frames_to_ms = |sf: usize, ef: usize| -> (f32, f32) {
        let start_ms = (sf as f32 * frame_dur_ms - edge_pad_ms).clamp(0.0, safe_duration_ms);
        let end_ms =
            ((ef + 1) as f32 * frame_dur_ms - edge_pad_ms).clamp(start_ms, safe_duration_ms);
        (start_ms, end_ms)
    };

    mora_plans
        .iter()
        .map(|plan| {
            let start_frame = unit_spans
                .get(plan.unit_range.start)
                .map_or(0, |s| s.0);
            let end_frame = plan
                .unit_range
                .end
                .checked_sub(1)
                .and_then(|idx| unit_spans.get(idx))
                .map_or(start_frame, |s| s.1);
            let (start_ms, end_ms) = frames_to_ms(start_frame, end_frame);

            let mut nuc_start_frame: Option<usize> = None;
            let mut nuc_end_frame: Option<usize> = None;
            for unit_idx in plan.unit_range.clone() {
                if units.get(unit_idx).is_some_and(|u| u.is_vowel)
                    && let Some(&(sf, ef)) = unit_spans.get(unit_idx)
                {
                    nuc_start_frame = Some(nuc_start_frame.map_or(sf, |cur| cur.min(sf)));
                    nuc_end_frame = Some(nuc_end_frame.map_or(ef, |cur| cur.max(ef)));
                }
            }
            let (nucleus_start_ms, nucleus_end_ms) = match (nuc_start_frame, nuc_end_frame) {
                (Some(nsf), Some(nef)) => frames_to_ms(nsf, nef),
                _ => (start_ms, end_ms),
            };

            MoraTimeSpan {
                kana: plan.kana.clone(),
                start_ms,
                end_ms,
                nucleus_start_ms,
                nucleus_end_ms,
                start_frame,
                end_frame,
                total_frames,
            }
        })
        .collect()
}

fn proportional_fallback_spans(frames: usize, unit_count: usize) -> Vec<(usize, usize)> {
    (0..unit_count)
        .map(|idx| {
            let start = (idx * frames) / unit_count.max(1);
            let end = (((idx + 1) * frames) / unit_count.max(1))
                .saturating_sub(1)
                .max(start)
                .min(frames - 1);
            (start, end)
        })
        .collect()
}

fn evaluate_unit_span(
    unit: &TargetPhonemeUnit,
    span: (usize, usize),
    vocab_size: usize,
    blank_id: usize,
    vocab: &[String],
    probs: &[f32],
) -> UnitAlignmentStats {
    let (start_frame, end_frame) = span;
    let mut peak_target_prob = 0.0_f32;
    let mut peak_ratio = 0.0_f32;
    let mut peak_gop = 0.0_f32;
    let mut peak_frame = start_frame;
    let mut active_frames = 0_usize;
    let mut best_symbol: Option<&str> = None;

    for t in start_frame..=end_frame {
        let row = &probs[t * vocab_size..(t + 1) * vocab_size];
        let mut target_prob = 0.0_f32;
        let mut best_target_sym_prob = 0.0_f32;
        let mut best_target_sym: Option<&str> = None;

        for &id in &unit.allowed_ids {
            let p = row[id];
            target_prob += p;
            if p > best_target_sym_prob {
                best_target_sym_prob = p;
                best_target_sym = Some(vocab[id].as_str());
            }
        }
        target_prob = target_prob.clamp(0.0, 1.0);

        let max_phoneme_prob = row
            .iter()
            .enumerate()
            .filter(|&(id, _)| id != blank_id && !is_non_speech_symbol(&vocab[id]))
            .map(|(_, &p)| p)
            .fold(0.0_f32, f32::max);

        if target_prob >= 0.15 {
            active_frames = active_frames.saturating_add(1);
        }

        let ratio = if max_phoneme_prob > 1e-6 {
            (target_prob / max_phoneme_prob).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let gop = (target_prob * ratio).sqrt().clamp(0.0, 1.0);

        if gop >= peak_gop {
            peak_gop = gop;
            peak_frame = t;
            best_symbol = best_target_sym;
        }
        if target_prob > peak_target_prob {
            peak_target_prob = target_prob;
        }
        if ratio > peak_ratio {
            peak_ratio = ratio;
        }
    }

    let passed = peak_target_prob >= MIN_UNIT_TARGET_PROB
        && peak_ratio >= MIN_UNIT_POSTERIOR_RATIO
        && peak_gop >= MIN_UNIT_GOP_SCORE;

    UnitAlignmentStats {
        start_frame,
        end_frame,
        peak_frame,
        active_frames,
        peak_target_prob,
        gop_score: peak_gop,
        best_symbol: best_symbol.map(str::to_string),
        passed,
    }
}

fn average_regular_vowel_frames(
    units: &[TargetPhonemeUnit],
    stats: &[UnitAlignmentStats],
) -> Option<f32> {
    let mut sum = 0_usize;
    let mut count = 0_usize;
    for (unit, stat) in units.iter().zip(stats.iter()) {
        if unit.is_vowel && !unit.is_choonpu && !unit.is_devoicable_vowel && stat.passed {
            sum = sum.saturating_add(stat.active_frames.max(1));
            count = count.saturating_add(1);
        }
    }
    if count > 0 {
        return Some(sum as f32 / count as f32);
    }

    for (unit, stat) in units.iter().zip(stats.iter()) {
        if unit.is_vowel && !unit.is_choonpu && stat.passed {
            sum = sum.saturating_add(stat.active_frames.max(1));
            count = count.saturating_add(1);
        }
    }
    (count > 0).then(|| sum as f32 / count as f32)
}

#[allow(clippy::too_many_arguments)]
fn evaluate_mora_preliminary(
    plan: &MoraPlan,
    slice_units: &[TargetPhonemeUnit],
    slice_stats: &[UnitAlignmentStats],
    prev_unit: Option<(&TargetPhonemeUnit, &UnitAlignmentStats)>,
    avg_regular_vowel_frames: Option<f32>,
    probs: &[f32],
    vocab_size: usize,
    blank_id: usize,
    vocab: &[String],
    token_index: &HashMap<&str, usize>,
) -> (bool, bool, bool) {
    if slice_units.is_empty() || slice_units.len() != slice_stats.len() {
        return (false, false, false);
    }

    if slice_units.len() == 1 && slice_units[0].is_choonpu {
        let stat = &slice_stats[0];
        if !stat.passed {
            return (false, false, false);
        }
        let combined_vowel_frames = prev_unit
            .map_or(0, |(_, prev)| prev.active_frames)
            .saturating_add(stat.active_frames) as f32;
        if let Some(avg_frames) = avg_regular_vowel_frames {
            return (
                combined_vowel_frames >= avg_frames * MIN_CHOONPU_DURATION_RATIO,
                false,
                false,
            );
        }
        return (combined_vowel_frames >= 3.0, false, false);
    }

    if slice_units.len() == 1 {
        let stat = &slice_stats[0];
        let devoiced = slice_units[0].is_devoicable_vowel
            && stat.passed
            && stat
                .best_symbol
                .as_deref()
                .is_some_and(|s| s == "I" || s == "U");
        return (stat.passed, devoiced, false);
    }

    // Standard CV / CGV mora: require consonant and vowel (with no intervening foreign phoneme), or valid devoiced voiceless consonant.
    let consonant_unit = &slice_units[0];
    let consonant_stat = &slice_stats[0];
    let vowel_unit = &slice_units[slice_units.len() - 1];
    let vowel_stat = &slice_stats[slice_stats.len() - 1];

    if !consonant_stat.passed {
        if plan.allows_onset_elision && vowel_stat.passed {
            let check_start = prev_unit.map_or(0, |(_, ps)| ps.peak_frame.saturating_add(1));
            let prev_allowed = prev_unit.map_or(&[][..], |(pu, _)| pu.allowed_ids.as_slice());
            let mut blocked = false;
            if vowel_stat.peak_frame > check_start {
                for t in check_start..vowel_stat.peak_frame {
                    let row = &probs[t * vocab_size..(t + 1) * vocab_size];
                    let (best_id, best_prob) = argmax_prob(row, blank_id);
                    if best_id != blank_id
                        && !is_non_speech_symbol(&vocab[best_id])
                        && !prev_allowed.contains(&best_id)
                        && !consonant_unit.allowed_ids.contains(&best_id)
                        && !vowel_unit.allowed_ids.contains(&best_id)
                        && best_prob >= 0.35
                    {
                        blocked = true;
                        break;
                    }
                }
            }
            if !blocked {
                return (true, false, true);
            }
        }
        return (false, false, false);
    }

    if vowel_stat.passed {
        if has_intervening_foreign_phoneme(
            consonant_stat.peak_frame,
            vowel_stat.peak_frame,
            &consonant_unit.allowed_ids,
            &vowel_unit.allowed_ids,
            vocab_size,
            blank_id,
            vocab,
            probs,
        ) {
            return (false, false, false);
        }
        let devoiced = vowel_unit.is_devoicable_vowel
            && vowel_stat
                .best_symbol
                .as_deref()
                .is_some_and(|s| s == "I" || s == "U");
        return (true, devoiced, false);
    }

    if (plan.is_devoicing_env && vowel_unit.is_devoicable_vowel || plan.allows_coda_elision)
        && consonant_stat.peak_target_prob >= MIN_DEVOICED_CONSONANT_PROB
        && consonant_stat.gop_score >= MIN_DEVOICED_CONSONANT_GOP
    {
        let window_end = vowel_stat.end_frame.max(consonant_stat.end_frame);
        let max_conflicting_vowel = max_conflicting_vowel_prob(
            consonant_stat.start_frame,
            window_end,
            &vowel_unit.allowed_ids,
            vocab_size,
            probs,
            token_index,
        );
        if max_conflicting_vowel < MAX_CONFLICTING_VOWEL_PROB {
            return (true, true, false);
        }
    }

    (false, false, false)
}

#[allow(clippy::too_many_arguments)]
fn has_intervening_foreign_phoneme(
    consonant_peak_frame: usize,
    vowel_peak_frame: usize,
    consonant_ids: &[usize],
    vowel_ids: &[usize],
    vocab_size: usize,
    blank_id: usize,
    vocab: &[String],
    probs: &[f32],
) -> bool {
    if vowel_peak_frame <= consonant_peak_frame + 1 {
        return false;
    }

    for t in (consonant_peak_frame + 1)..vowel_peak_frame {
        let row = &probs[t * vocab_size..(t + 1) * vocab_size];
        let (best_id, best_prob) = argmax_prob(row, blank_id);
        if best_id != blank_id
            && !is_non_speech_symbol(&vocab[best_id])
            && !consonant_ids.contains(&best_id)
            && !vowel_ids.contains(&best_id)
            && best_prob >= 0.35
        {
            return true;
        }
    }
    false
}

fn max_conflicting_vowel_prob(
    start_frame: usize,
    end_frame: usize,
    allowed_vowel_ids: &[usize],
    vocab_size: usize,
    probs: &[f32],
    token_index: &HashMap<&str, usize>,
) -> f32 {
    let all_vowels = ["a", "i", "u", "e", "o", "I", "U"];
    let conflicting_ids: Vec<usize> = all_vowels
        .iter()
        .filter_map(|sym| token_index.get(*sym).copied())
        .filter(|id| !allowed_vowel_ids.contains(id))
        .collect();

    let mut max_prob = 0.0_f32;
    for t in start_frame..=end_frame {
        let row = &probs[t * vocab_size..(t + 1) * vocab_size];
        for &id in &conflicting_ids {
            if row[id] > max_prob {
                max_prob = row[id];
            }
        }
    }
    max_prob
}

fn compute_utterance_match_ratio(
    decoded: &[String],
    units: &[TargetPhonemeUnit],
) -> f32 {
    if decoded.is_empty() || units.is_empty() {
        return 0.0;
    }

    let n = decoded.len();
    let m = units.len();
    let mut dp = vec![0_usize; (n + 1) * (m + 1)];
    let width = m + 1;

    for i in 1..=n {
        for j in 1..=m {
            let is_match = units[j - 1]
                .allowed_symbols
                .iter()
                .any(|sym| sym == &decoded[i - 1]);
            let diag = dp[(i - 1) * width + (j - 1)] + usize::from(is_match);
            let up = dp[(i - 1) * width + j];
            let left = dp[i * width + (j - 1)];
            dp[i * width + j] = diag.max(up).max(left);
        }
    }

    let lcs_matches = dp[n * width + m] as f32;
    lcs_matches / (n.max(m) as f32)
}

fn infer_competing_kana_for_mora(
    expected_kana: &str,
    slice_stats: &[UnitAlignmentStats],
    matrix: &CtcLogitsMatrix,
    probs: &[f32],
) -> Option<String> {
    let start_frame = slice_stats.iter().map(|s| s.start_frame).min()?;
    let end_frame = slice_stats.iter().map(|s| s.end_frame).max()?;

    let mut collapsed = Vec::new();
    let mut prev_sym: Option<&str> = None;

    for t in start_frame..=end_frame.min(matrix.frames.saturating_sub(1)) {
        let row = &probs[t * matrix.vocab_size..(t + 1) * matrix.vocab_size];
        let mut best_id = matrix.blank_id;
        let mut best_prob = 0.0_f32;
        for (id, &p) in row.iter().enumerate() {
            if id != matrix.blank_id && !is_non_speech_symbol(&matrix.vocab[id]) && p > best_prob {
                best_prob = p;
                best_id = id;
            }
        }
        if best_id != matrix.blank_id && best_prob >= 0.25 {
            let sym = matrix.vocab[best_id].as_str();
            if prev_sym != Some(sym) {
                collapsed.push(sym);
                prev_sym = Some(sym);
            }
        }
    }

    if collapsed.is_empty() {
        return None;
    }

    let mapped = if collapsed.len() <= 2 {
        phonemes_to_kana(&collapsed)
    } else {
        collapsed.windows(2).find_map(phonemes_to_kana)
    };

    mapped.and_then(|heard| {
        if are_kana_equivalent(expected_kana, heard) {
            None
        } else {
            Some(heard.to_string())
        }
    })
}

fn realization(ipa: &str, label: &str, is_devoiced: bool) -> PhoneticRealization {
    PhoneticRealization {
        ipa: ipa.to_string(),
        label: label.to_string(),
        is_devoiced,
    }
}

fn ga_row_ipa(kana: &str) -> (&'static str, &'static str, &'static str) {
    match kana {
        "が" => ("[ga]", "[ŋa]", "[ɣa]"),
        "ぎ" => ("[ɡʲi]", "[ŋʲi]", "[ɣʲi]"),
        "ぐ" => ("[gɯ]", "[ŋɯ]", "[ɣɯ]"),
        "げ" => ("[ge]", "[ŋe]", "[ɣe]"),
        "ご" => ("[go]", "[ŋo]", "[ɣo]"),
        "ぎゃ" => ("[ɡʲa]", "[ŋʲa]", "[ɣʲa]"),
        "ぎゅ" => ("[ɡʲɯ]", "[ŋʲɯ]", "[ɣʲɯ]"),
        "ぎょ" => ("[ɡʲo]", "[ŋʲo]", "[ɣʲo]"),
        _ => ("[g]", "[ŋ]", "[ɣ]"),
    }
}

fn devoicable_high_vowel_ipa(kana: &str) -> Option<(&'static str, &'static str)> {
    match kana {
        "き" => Some(("[kʲi]", "[kʲi̥]")),
        "く" => Some(("[kɯ]", "[kɯ̥]")),
        "し" => Some(("[ɕi]", "[ɕi̥]")),
        "す" => Some(("[sɯ]", "[sɯ̥]")),
        "ち" => Some(("[tɕi]", "[tɕi̥]")),
        "つ" => Some(("[tsɯ]", "[tsɯ̥]")),
        "ひ" => Some(("[çi]", "[çi̥]")),
        "ふ" => Some(("[ɸɯ]", "[ɸɯ̥]")),
        "ぴ" => Some(("[pʲi]", "[pʲi̥]")),
        "ぷ" => Some(("[pɯ]", "[pɯ̥]")),
        "きゅ" => Some(("[kʲɯ]", "[kʲɯ̥]")),
        "しゅ" => Some(("[ɕɯ]", "[ɕɯ̥]")),
        "ちゅ" => Some(("[tɕɯ]", "[tɕɯ̥]")),
        "ひゅ" => Some(("[çɯ]", "[çɯ̥]")),
        "ぴゅ" => Some(("[pʲɯ]", "[pʲɯ̥]")),
        _ => None,
    }
}

fn is_ga_row(kana: &str) -> bool {
    matches!(
        kana,
        "が" | "ぎ" | "ぐ" | "げ" | "ご" | "ぎゃ" | "ぎゅ" | "ぎょ"
    )
}

fn has_voiceless_onset(mora: &str) -> bool {
    let norm = normalize_to_hiragana(mora.trim());
    let Some(first) = norm.chars().next() else {
        return false;
    };
    matches!(
        first,
        'か' | 'き' | 'く' | 'け' | 'こ'
            | 'さ' | 'し' | 'す' | 'せ' | 'そ'
            | 'た' | 'ち' | 'つ' | 'て' | 'と'
            | 'は' | 'ひ' | 'ふ' | 'へ' | 'ほ'
            | 'ぱ' | 'ぴ' | 'ぷ' | 'ぺ' | 'ぽ'
            | 'っ'
    )
}

fn is_scorable_kana_char(ch: char) -> bool {
    let code = ch as u32;
    (0x3041..=0x3096).contains(&code) || ch == 'ー'
}

fn is_combining_small_kana(ch: char) -> bool {
    matches!(
        ch,
        'ゃ' | 'ゅ' | 'ょ' | 'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ' | 'ゎ'
    )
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
            for _ in 0..repeat {
                frame_tokens.push(id);
            }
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

    #[test]
    fn kana_normalization_and_mora_segmentation_handle_digraphs_and_katakana() {
        assert_eq!(normalize_to_hiragana("コーヒー"), "こーひー");
        assert_eq!(
            segment_kana_into_morae("しゃしん"),
            vec!["しゃ", "し", "ん"]
        );
        assert_eq!(
            segment_kana_into_morae("がっこう・コーヒー！"),
            vec!["が", "っ", "こ", "う", "こ", "ー", "ひ", "ー"]
        );
        assert_eq!(
            segment_kana_into_morae("ファックス"),
            vec!["ふぁ", "っ", "く", "す"]
        );
    }

    #[test]
    fn kana_to_openjtalk_mapping_covers_standard_digraphs_and_special_morae() {
        assert_eq!(kana_to_openjtalk_phonemes("つ"), Some(&["ts", "u"][..]));
        assert_eq!(kana_to_openjtalk_phonemes("しゃ"), Some(&["sh", "a"][..]));
        assert_eq!(kana_to_openjtalk_phonemes("じ"), Some(&["j", "i"][..]));
        assert_eq!(kana_to_openjtalk_phonemes("ぢ"), Some(&["j", "i"][..]));
        assert_eq!(kana_to_openjtalk_phonemes("ず"), Some(&["z", "u"][..]));
        assert_eq!(kana_to_openjtalk_phonemes("づ"), Some(&["z", "u"][..]));
        assert_eq!(kana_to_openjtalk_phonemes("ん"), Some(&["N"][..]));
        assert_eq!(kana_to_openjtalk_phonemes("っ"), Some(&["cl"][..]));
        assert_eq!(kana_to_openjtalk_phonemes("を"), Some(&["o"][..]));
    }

    #[test]
    fn allophone_rules_cover_ga_row_assimilated_n_and_yotsugana_equivalence() {
        assert!(accepts_phonetic_realization("が", "[ga]", None));
        assert!(accepts_phonetic_realization("が", "[ŋa]", None));
        assert!(accepts_phonetic_realization("ご", "[ŋo]", None));

        for nasal_ipa in ["[m]", "[n]", "[ŋ]", "[ɴ]"] {
            assert!(accepts_phonetic_realization("ん", nasal_ipa, None));
        }

        assert!(are_kana_equivalent("じ", "ぢ"));
        assert!(are_kana_equivalent("ず", "づ"));
        assert!(are_kana_equivalent("ヂ", "じ"));
        assert!(are_kana_equivalent("ヅ", "ず"));
        assert!(!are_kana_equivalent("す", "ず"));
    }

    #[test]
    fn devoicing_rules_accept_voiceless_beat_and_reject_dropped_or_voiced_contexts() {
        let desu = segment_kana_into_morae("です");
        assert!(is_devoicing_environment(&desu, 1));
        assert!(accepts_devoiced_realization(&desu, 1, 140.0, 150.0, 0.03));
        assert!(!accepts_devoiced_realization(&desu, 1, 40.0, 150.0, 0.03));
        assert!(!accepts_devoiced_realization(&desu, 1, 140.0, 150.0, 0.001));

        let suki = segment_kana_into_morae("すき");
        assert!(is_devoicing_environment(&suki, 0));
        assert!(accepts_phonetic_realization("す", "[sɯ̥]", Some("き")));

        let suzu = segment_kana_into_morae("すず");
        assert!(!is_devoicing_environment(&suzu, 0));
        assert!(!accepts_phonetic_realization("す", "[sɯ̥]", Some("ず")));
    }

    struct StubMoraScorer {
        heard_sequence: Vec<Option<String>>,
    }

    impl MoraScorer for StubMoraScorer {
        fn name(&self) -> &'static str {
            "stub-test-scorer"
        }

        fn score_morae(&self, request: &MoraScoreRequest) -> Result<MoraEvaluation> {
            let morae = segment_kana_into_morae(&request.target_kana_sequence);
            let mut attempts = Vec::with_capacity(morae.len());
            let mut correct = 0_usize;
            for (idx, expected) in morae.iter().enumerate() {
                let heard = self.heard_sequence.get(idx).cloned().flatten();
                let attempt = normalize_mora_attempt(MoraAttempt {
                    event_id: None,
                    device_id: None,
                    card_id: request.card_id,
                    expected_kana: expected.clone(),
                    heard_kana: heard,
                    confidence: 0.9,
                    recorded_at: request.recorded_at,
                });
                if attempt.is_correct() {
                    correct += 1;
                }
                attempts.push(attempt);
            }
            Ok(MoraEvaluation {
                mora_accuracy_percent: (correct as f32 / morae.len().max(1) as f32) * 100.0,
                attempts,
                scorer_name: self.name().to_string(),
                accepted_allophone_notes: Vec::new(),
                recognized_phonemes: Vec::new(),
                mora_spans: Vec::new(),
            })
        }
    }

    #[test]
    fn pluggable_mora_scorer_trait_supports_swappable_backends_and_top_five_aggregation() -> Result<()> {
        let scorer: Box<dyn MoraScorer> = Box::new(StubMoraScorer {
            heard_sequence: vec![Some("く".to_string()), Some("ぢ".to_string())],
        });
        let req = MoraScoreRequest {
            card_id: 7,
            target_kana_sequence: "くじ".to_string(),
            is_sentence: false,
            reference_mora_phonemes: None,
            target_mora_units: None,
            canonical_utterance: None,
            user_audio: DecodedAudio {
                samples: vec![0.1; 1600],
                sample_rate: 16_000,
                channels: 1,
            },
            recorded_at: now_ts(),
        };

        let eval = scorer.score_morae(&req)?;
        assert_eq!(eval.scorer_name, "stub-test-scorer");
        assert!((eval.mora_accuracy_percent - 100.0).abs() < 1e-4);
        assert_eq!(eval.attempts[1].heard_kana.as_deref(), Some("じ"));

        let stats_map = aggregate_kana_stats(&eval.attempts);
        assert_eq!(format_kana_breakdown(&stats_map["じ"]), "じ: 100% correct");
        assert!(top_mistakes_for_kana(&stats_map["じ"]).is_empty());
        Ok(())
    }

    #[test]
    fn ctc_scorer_resamples_pads_and_passes_accurate_japanese_words() -> Result<()> {
        let nihongo_logits = synthesize_ctc_logits(&[
            ("n", 2),
            ("i", 3),
            ("h", 2),
            ("o", 3),
            ("N", 3),
            ("g", 2),
            ("o", 3),
        ]);
        let backend = RecordingMockCtcBackend {
            response_logits: nihongo_logits,
            observed_inputs: Mutex::new(Vec::new()),
        };
        let scorer = PhonemeCtcMoraScorer::new(backend);

        // 48 kHz 200ms audio -> resampled to 3200 samples + 2400*2 padding = 8000 samples.
        let samples_48k: Vec<f32> = (0..(48_000 * 200 / 1000))
            .map(|i| (TAU * 200.0 * i as f32 / 48_000.0).sin() * 0.3)
            .collect();
        let eval = scorer.score_morae(&MoraScoreRequest {
            card_id: 1,
            target_kana_sequence: "にほんご".to_string(),
            is_sentence: false,
            reference_mora_phonemes: None,
            target_mora_units: None,
            canonical_utterance: None,
            user_audio: DecodedAudio {
                samples: samples_48k,
                sample_rate: 48_000,
                channels: 1,
            },
            recorded_at: now_ts(),
        })?;

        assert!((eval.mora_accuracy_percent - 100.0).abs() < 1e-4);
        assert_eq!(
            eval.recognized_phonemes,
            vec!["n", "i", "h", "o", "N", "g", "o"]
        );
        assert!(
            eval.accepted_allophone_notes
                .iter()
                .any(|note| note.contains("[g]/[ŋ]"))
        );

        let recorded = scorer
            .backend()
            .observed_inputs
            .lock()
            .expect("read recorded inputs");
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].len(), 3_200 + 2_400 * 2);
        assert!(recorded[0][..2_400].iter().all(|&s| s == 0.0));
        assert!(recorded[0][5_600..].iter().all(|&s| s == 0.0));

        // Additional accurate Japanese words: くつ, がっこう, しゃしん, コーヒー.
        for (word, seq) in [
            ("くつ", vec![("k", 2), ("u", 3), ("ts", 2), ("u", 3)]),
            (
                "がっこう",
                vec![("g", 2), ("a", 3), ("cl", 3), ("k", 2), ("o", 3), ("u", 3)],
            ),
            ("しゃしん", vec![("sh", 2), ("a", 3), ("sh", 2), ("i", 3), ("N", 3)]),
            ("コーヒー", vec![("k", 2), ("o", 8), ("h", 2), ("i", 8)]),
        ] {
            let matrix = synthesize_ctc_logits(&seq);
            let res = score_ctc_logits_for_morae(2, word, &matrix, now_ts(), "test")?;
            assert!(
                (res.mora_accuracy_percent - 100.0).abs() < 1e-4,
                "expected 100% for '{word}', got {}% ({:?})",
                res.mora_accuracy_percent,
                res.attempts
            );
        }
        Ok(())
    }

    #[test]
    fn ctc_scorer_detects_single_mora_confusion_and_populates_confusion_matrix() -> Result<()> {
        // User pronounces くす instead of くつ.
        let kusu_logits = synthesize_ctc_logits(&[("k", 2), ("u", 3), ("s", 2), ("u", 3)]);
        let eval = score_ctc_logits_for_morae(9, "くつ", &kusu_logits, now_ts(), "test")?;

        assert!((eval.mora_accuracy_percent - 50.0).abs() < 1e-4);
        assert!(eval.attempts[0].is_correct());
        assert!(!eval.attempts[1].is_correct());
        assert_eq!(eval.attempts[1].expected_kana, "つ");
        assert_eq!(eval.attempts[1].heard_kana.as_deref(), Some("す"));

        let stats = aggregate_kana_stats(&eval.attempts);
        assert_eq!(format_kana_breakdown(&stats["つ"]), "つ: 0% correct — 100% す");
        Ok(())
    }

    #[test]
    fn ctc_scorer_honors_devoicing_assimilated_n_and_yotsugana_allophones() -> Result<()> {
        // Explicit devoiced vowel token 'U' in です.
        let desu_devoiced = synthesize_ctc_logits(&[("d", 2), ("e", 3), ("s", 3), ("U", 2)]);
        let desu_eval = score_ctc_logits_for_morae(10, "です", &desu_devoiced, now_ts(), "test")?;
        assert!((desu_eval.mora_accuracy_percent - 100.0).abs() < 1e-4);
        assert!(
            desu_eval
                .accepted_allophone_notes
                .iter()
                .any(|n| n.contains("devoiced 'す'"))
        );

        // Sustained voiceless consonant without explicit vowel in すき.
        let suki_dropped_u = synthesize_ctc_logits(&[("s", 4), ("k", 2), ("i", 3)]);
        let suki_eval = score_ctc_logits_for_morae(11, "すき", &suki_dropped_u, now_ts(), "test")?;
        assert!((suki_eval.mora_accuracy_percent - 100.0).abs() < 1e-4);

        // Voiced context (すず) MUST reject devoiced 'U'.
        let suzu_devoiced = synthesize_ctc_logits(&[("s", 2), ("U", 2), ("z", 2), ("u", 3)]);
        let suzu_eval = score_ctc_logits_for_morae(12, "すず", &suzu_devoiced, now_ts(), "test")?;
        assert!((suzu_eval.mora_accuracy_percent - 50.0).abs() < 1e-4);
        assert!(!suzu_eval.attempts[0].is_correct());

        // Assimilated nasal ん before ぱ ([m]) and た ([n]).
        let sanpo = synthesize_ctc_logits(&[("s", 2), ("a", 3), ("m", 3), ("p", 2), ("o", 3)]);
        let sanpo_eval = score_ctc_logits_for_morae(13, "さんぽ", &sanpo, now_ts(), "test")?;
        assert!((sanpo_eval.mora_accuracy_percent - 100.0).abs() < 1e-4);
        assert!(
            sanpo_eval
                .accepted_allophone_notes
                .iter()
                .any(|n| n.contains("assimilated"))
        );

        let hontou =
            synthesize_ctc_logits(&[("h", 2), ("o", 3), ("n", 3), ("t", 2), ("o", 3), ("u", 3)]);
        let hontou_eval =
            score_ctc_logits_for_morae(14, "ほんとう", &hontou, now_ts(), "test")?;
        assert!((hontou_eval.mora_accuracy_percent - 100.0).abs() < 1e-4);

        // Yotsugana equivalence: ぢ/じ and づ/ず.
        let chijimu =
            synthesize_ctc_logits(&[("ch", 2), ("i", 3), ("j", 2), ("i", 3), ("m", 2), ("u", 3)]);
        let chijimu_eval =
            score_ctc_logits_for_morae(15, "ちぢむ", &chijimu, now_ts(), "test")?;
        assert!((chijimu_eval.mora_accuracy_percent - 100.0).abs() < 1e-4);

        let tsuzuku =
            synthesize_ctc_logits(&[("ts", 2), ("u", 3), ("z", 2), ("u", 3), ("k", 2), ("u", 3)]);
        let tsuzuku_eval =
            score_ctc_logits_for_morae(16, "つづく", &tsuzuku, now_ts(), "test")?;
        assert!((tsuzuku_eval.mora_accuracy_percent - 100.0).abs() < 1e-4);
        Ok(())
    }

    #[test]
    fn mismatched_english_wrong_japanese_and_silence_fail_near_zero_percent() -> Result<()> {
        // English "something else" spoken against target にほんご (日本語).
        let english_something_else = synthesize_ctc_logits(&[
            ("s", 2),
            ("a", 2),
            ("m", 2),
            ("s", 2),
            ("i", 2),
            ("N", 2),
            ("e", 2),
            ("r", 2),
            ("s", 2),
        ]);
        let english_eval = score_ctc_logits_for_morae(
            101,
            "にほんご",
            &english_something_else,
            now_ts(),
            "test",
        )?;
        assert!(
            english_eval.mora_accuracy_percent <= 1.0,
            "English 'something else' against 'にほんご' must fail near 0%, got {}% ({:?})",
            english_eval.mora_accuracy_percent,
            english_eval.attempts
        );
        assert!(english_eval.attempts.iter().all(|a| !a.is_correct()));

        // Wrong Japanese word ありがとう spoken against にほんご.
        let wrong_japanese = synthesize_ctc_logits(&[
            ("a", 2),
            ("r", 2),
            ("i", 2),
            ("g", 2),
            ("a", 2),
            ("t", 2),
            ("o", 2),
            ("u", 2),
        ]);
        let wrong_jp_eval =
            score_ctc_logits_for_morae(102, "にほんご", &wrong_japanese, now_ts(), "test")?;
        assert!(
            wrong_jp_eval.mora_accuracy_percent <= 1.0,
            "Wrong Japanese word against 'にほんご' must fail near 0%, got {}% ({:?})",
            wrong_jp_eval.mora_accuracy_percent,
            wrong_jp_eval.attempts
        );

        // Pure blank / silence logits.
        let silent = synthesize_ctc_logits(&[]);
        let silent_eval = score_ctc_logits_for_morae(103, "みず", &silent, now_ts(), "test")?;
        assert!((silent_eval.mora_accuracy_percent - 0.0).abs() < 1e-4);
        assert!(silent_eval.attempts.iter().all(|a| a.heard_kana.is_none()));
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

        // Pure non-speech 440 Hz sine wave must fail at 0% against にほんご.
        let sample_rate = 16_000_u32;
        let tone_samples: Vec<f32> = (0..(sample_rate / 2))
            .map(|i| (TAU * 440.0 * i as f32 / sample_rate as f32).sin() * 0.25)
            .collect();
        let tone_eval = scorer.score_morae(&MoraScoreRequest {
            card_id: 999,
            target_kana_sequence: "にほんご".to_string(),
            is_sentence: false,
            reference_mora_phonemes: None,
            target_mora_units: None,
            canonical_utterance: None,
            user_audio: DecodedAudio {
                samples: tone_samples,
                sample_rate,
                channels: 1,
            },
            recorded_at: now_ts(),
        })?;
        assert!(
            tone_eval.mora_accuracy_percent <= 1.0,
            "440 Hz tone should fail near 0%, got {}%",
            tone_eval.mora_accuracy_percent
        );
        Ok(())
    }

    #[test]
    fn resolve_card_mora_target_handles_word_sentence_kana_furigana_and_missing_kana() {
        let with_sentence_kana = AnkiCard {
            card_id: 1,
            note_id: 10,
            deck_name: "Core 2k".to_string(),
            word: "靴".to_string(),
            kana: "くつ".to_string(),
            sentence: Some("新しい靴を買った。".to_string()),
            sentence_kana: Some("あたらしいくつをかった。".to_string()),
            word_audio: "kutsu.mp3".to_string(),
            word_audio_sha256: None,
            sentence_audio: Some("kutsu_ex.mp3".to_string()),
            sentence_audio_sha256: None,
            anki_queue: AnkiCard::LEARNED_QUEUE,
            audio_issues: Vec::new(),
            last_pitch_error_percent: None,
        };
        assert_eq!(
            resolve_card_mora_target(&with_sentence_kana, PracticeTargetClip::Word),
            MoraTargetResolution::Ready {
                kana: "くつ".to_string(),
                is_sentence: false,
                canonical: None,
            }
        );
        assert_eq!(
            resolve_card_mora_target(&with_sentence_kana, PracticeTargetClip::Sentence),
            MoraTargetResolution::Ready {
                kana: "あたらしいくつおかった。".to_string(),
                is_sentence: true,
                canonical: None,
            }
        );

        let ruby_sentence = AnkiCard {
            sentence: Some("<ruby>新<rt>あたら</rt></ruby>しい<ruby>靴<rt>くつ</rt></ruby>".to_string()),
            sentence_kana: None,
            ..with_sentence_kana.clone()
        };
        assert_eq!(
            resolve_card_mora_target(&ruby_sentence, PracticeTargetClip::Sentence),
            MoraTargetResolution::Ready {
                kana: "あたらしいくつ".to_string(),
                is_sentence: true,
                canonical: None,
            }
        );

        let word_sub_sentence = AnkiCard {
            sentence: Some("これは靴です。".to_string()),
            sentence_kana: None,
            ..with_sentence_kana.clone()
        };
        assert_eq!(
            resolve_card_mora_target(&word_sub_sentence, PracticeTargetClip::Sentence),
            MoraTargetResolution::Ready {
                kana: "これはくつです。".to_string(),
                is_sentence: true,
                canonical: None,
            }
        );

        // Sentence with unannotated kanji must NOT fall back to word_kana — it derives from reference audio via CTC.
        let unannotated_kanji_with_word = AnkiCard {
            sentence: Some("昨日新しい靴を買いました。".to_string()),
            sentence_kana: None,
            ..with_sentence_kana.clone()
        };
        assert_eq!(
            resolve_card_mora_target(&unannotated_kanji_with_word, PracticeTargetClip::Sentence),
            MoraTargetResolution::DeriveFromReferenceAudio {
                sentence_text: "昨日新しい靴を買いました。".to_string(),
            }
        );

        let unannotated_without_word_kana = AnkiCard {
            kana: String::new(),
            sentence: Some("昨日新しい靴を買いました。".to_string()),
            sentence_kana: None,
            ..with_sentence_kana
        };
        assert_eq!(
            resolve_card_mora_target(&unannotated_without_word_kana, PracticeTargetClip::Sentence),
            MoraTargetResolution::DeriveFromReferenceAudio {
                sentence_text: "昨日新しい靴を買いました。".to_string(),
            }
        );
    }

    #[test]
    fn sentence_mora_scoring_evaluates_full_sentence_and_colloquial_kana() -> Result<()> {
        let morae = segment_kana_into_morae("ねぇ、はぁ、くぉーてゅ！");
        assert_eq!(morae, vec!["ね", "ぇ", "は", "ぁ", "くぉ", "ー", "てゅ"]);

        // Full sentence: みずを のむ (6 morae, not just 2-mora word みず).
        let sentence_logits = synthesize_ctc_logits(&[
            ("m", 2),
            ("i", 3),
            ("z", 2),
            ("u", 3),
            ("o", 3),
            ("n", 2),
            ("o", 3),
            ("m", 2),
            ("u", 3),
        ]);
        let eval = score_ctc_logits_for_morae(
            77,
            "みずをのむ",
            &sentence_logits,
            now_ts(),
            "test-sentence",
        )?;
        assert_eq!(eval.attempts.len(), 5);
        assert!((eval.mora_accuracy_percent - 100.0).abs() < 1e-4);

        let malformed = CtcLogitsMatrix {
            frames: 4,
            vocab_size: 2,
            logits: vec![0.0; 3],
            vocab: vec!["PAD".to_string(), "a".to_string()],
            blank_id: 0,
        };
        assert!(score_ctc_logits_for_morae(1, "あ", &malformed, now_ts(), "bad").is_err());
        Ok(())
    }

    #[test]
    fn align_morae_and_mora_evaluation_emit_ordered_unpadded_time_spans() -> Result<()> {
        let hashi_logits = synthesize_ctc_logits(&[("h", 2), ("a", 4), ("sh", 2), ("i", 4)]);
        let backend = RecordingMockCtcBackend {
            response_logits: hashi_logits,
            observed_inputs: Mutex::new(Vec::new()),
        };
        let scorer = PhonemeCtcMoraScorer::new(backend);
        let audio = DecodedAudio {
            samples: vec![0.1; 16_000 * 600 / 1000],
            sample_rate: 16_000,
            channels: 1,
        };

        let aligned = scorer
            .align_morae("はし", &audio, false)?
            .expect("phoneme CTC scorer should return mora spans");
        assert_eq!(aligned.len(), 2);
        assert_eq!(aligned[0].kana, "は");
        assert_eq!(aligned[1].kana, "し");

        for span in &aligned {
            assert!(span.start_ms >= 0.0 && span.end_ms <= 600.0 + 1e-3);
            assert!(span.start_ms <= span.nucleus_start_ms);
            assert!(span.nucleus_start_ms <= span.nucleus_end_ms);
            assert!(span.nucleus_end_ms <= span.end_ms + 1e-3);
            assert!(span.start_frame <= span.end_frame);
            assert!(span.end_frame < span.total_frames);
        }
        assert!(aligned[0].end_ms <= aligned[1].start_ms + 1e-3);

        let eval = scorer.score_morae(&MoraScoreRequest {
            card_id: 42,
            target_kana_sequence: "はし".to_string(),
            is_sentence: false,
            reference_mora_phonemes: None,
            target_mora_units: None,
            canonical_utterance: None,
            user_audio: audio,
            recorded_at: now_ts(),
        })?;
        assert_eq!(eval.mora_spans, aligned);
        Ok(())
    }

    #[test]
    fn sentence_particle_wa_e_wo_equivalence_reference_realizations_and_word_mode() -> Result<()> {
        // 1. Sentence resolution normalizes を->お without fragile kanji-preceding particle heuristics.
        let sentence_card = AnkiCard {
            card_id: 201,
            note_id: 2010,
            deck_name: "Core 2k".to_string(),
            word: "私".to_string(),
            kana: "わたし".to_string(),
            sentence: Some("私は日本へ本を買いに行く。".to_string()),
            sentence_kana: Some("わたしはにほんへほんをかいにいく。".to_string()),
            word_audio: "watashi.mp3".to_string(),
            word_audio_sha256: None,
            sentence_audio: Some("watashi_sent.mp3".to_string()),
            sentence_audio_sha256: None,
            anki_queue: AnkiCard::LEARNED_QUEUE,
            audio_issues: Vec::new(),
            last_pitch_error_percent: None,
        };
        assert_eq!(
            resolve_card_mora_target(&sentence_card, PracticeTargetClip::Sentence),
            MoraTargetResolution::Ready {
                kana: "わたしはにほんへほんおかいにいく。".to_string(),
                is_sentence: true,
                canonical: None,
            }
        );

        // 2. Sentence mode unconditionally accepts 'は' as [w, a] and 'へ' as [e] (and [h, a]/[h, e]).
        let watashi_wa_nihon_e_logits = synthesize_ctc_logits(&[
            ("w", 2),
            ("a", 3),
            ("t", 2),
            ("a", 3),
            ("sh", 2),
            ("i", 3),
            ("w", 2),
            ("a", 3),
            ("n", 2),
            ("i", 3),
            ("h", 2),
            ("o", 3),
            ("N", 3),
            ("e", 3),
            ("i", 3),
            ("k", 2),
            ("u", 3),
        ]);
        let sentence_eval = score_ctc_logits_for_morae_with_context(
            202,
            "わたしはにほんへいく",
            &watashi_wa_nihon_e_logits,
            now_ts(),
            "test-particle-sentence",
            true,
        )?;
        assert!(
            (sentence_eval.mora_accuracy_percent - 100.0).abs() < 1e-4,
            "sentence with [wa]/[e] particles should score 100%, got {}% ({:?})",
            sentence_eval.mora_accuracy_percent,
            sentence_eval.attempts
        );
        assert!(
            sentence_eval
                .accepted_allophone_notes
                .iter()
                .any(|n| n.contains("[wa] realization for 'は'"))
        );
        assert!(
            sentence_eval
                .accepted_allophone_notes
                .iter()
                .any(|n| n.contains("[e] realization for 'へ'"))
        );

        // Reference audio phoneme realizations extracted from reference logits are accepted on matching morae.
        let ref_audio = DecodedAudio {
            samples: vec![0.1; 16_000 * 500 / 1000],
            sample_rate: 16_000,
            channels: 1,
        };
        let ref_backend = RecordingMockCtcBackend {
            response_logits: synthesize_ctc_logits(&[("w", 2), ("a", 3), ("n", 2), ("a", 3)]),
            observed_inputs: Mutex::new(Vec::new()),
        };
        let ref_scorer = PhonemeCtcMoraScorer::new(ref_backend);
        let ref_align = ref_scorer
            .analyze_reference_morae("はな", &ref_audio, false)?
            .expect("reference alignment should exist");
        let ref_guided_eval = ref_scorer.score_morae(&MoraScoreRequest {
            card_id: 206,
            target_kana_sequence: "はな".to_string(),
            is_sentence: false,
            reference_mora_phonemes: Some(ref_align.observed_mora_phonemes),
            target_mora_units: None,
            canonical_utterance: None,
            user_audio: ref_audio,
            recorded_at: now_ts(),
        })?;
        assert!((ref_guided_eval.mora_accuracy_percent - 100.0).abs() < 1e-4);

        // Wrong consonant 'け' (k e) in place of 'へ' must still fail in sentence mode.
        let nihon_ke_logits = synthesize_ctc_logits(&[
            ("n", 2),
            ("i", 3),
            ("h", 2),
            ("o", 3),
            ("N", 3),
            ("k", 2),
            ("e", 3),
            ("i", 3),
            ("k", 2),
            ("u", 3),
        ]);
        let wrong_ke_eval = score_ctc_logits_for_morae_with_context(
            203,
            "にほんへいく",
            &nihon_ke_logits,
            now_ts(),
            "test-wrong-ke",
            true,
        )?;
        assert!(!wrong_ke_eval.attempts[3].is_correct());

        // 3. Word mode remains strict: pronouncing はな as [w, a, n, a] must fail on は.
        let wana_logits = synthesize_ctc_logits(&[("w", 2), ("a", 3), ("n", 2), ("a", 3)]);
        let word_fail_eval = score_ctc_logits_for_morae_with_context(
            204,
            "はな",
            &wana_logits,
            now_ts(),
            "test-word-strict",
            false,
        )?;
        assert!((word_fail_eval.mora_accuracy_percent - 50.0).abs() < 1e-4);
        assert!(!word_fail_eval.attempts[0].is_correct());
        assert_eq!(word_fail_eval.attempts[0].expected_kana, "は");
        assert_eq!(word_fail_eval.attempts[0].heard_kana.as_deref(), Some("わ"));

        let hana_logits = synthesize_ctc_logits(&[("h", 2), ("a", 3), ("n", 2), ("a", 3)]);
        let word_pass_eval = score_ctc_logits_for_morae_with_context(
            205,
            "はな",
            &hana_logits,
            now_ts(),
            "test-word-strict",
            false,
        )?;
        assert!((word_pass_eval.mora_accuracy_percent - 100.0).abs() < 1e-4);

        Ok(())
    }

    #[test]
    fn derive_reference_mora_target_decodes_full_sentence_and_unmapped_phoneme_clusters() -> Result<()> {
        // Native sentence audio for: 私は日本語を勉強しています。
        // Decodes as: w a t a sh i w a n i h o N g o o b e N ky o o sh i t e i m a s U (18 morae).
        let benkyou_sentence_seq = [
            ("w", 2),
            ("a", 3),
            ("t", 2),
            ("a", 3),
            ("sh", 2),
            ("i", 3),
            ("w", 2),
            ("a", 3),
            ("n", 2),
            ("i", 3),
            ("h", 2),
            ("o", 3),
            ("N", 3),
            ("g", 2),
            ("o", 3),
            ("o", 3),
            ("b", 2),
            ("e", 3),
            ("N", 3),
            ("ky", 2),
            ("o", 3),
            ("o", 3),
            ("sh", 2),
            ("i", 3),
            ("t", 2),
            ("e", 3),
            ("i", 3),
            ("m", 2),
            ("a", 3),
            ("s", 2),
            ("U", 3),
        ];
        let ref_logits = synthesize_ctc_logits(&benkyou_sentence_seq);
        let audio = DecodedAudio {
            samples: vec![0.1; 16_000 * 2],
            sample_rate: 16_000,
            channels: 1,
        };
        let scorer = PhonemeCtcMoraScorer::new(RecordingMockCtcBackend {
            response_logits: ref_logits,
            observed_inputs: Mutex::new(Vec::new()),
        });

        let derived = scorer
            .derive_reference_mora_target(&audio)?
            .expect("derived sentence alignment should succeed");
        let units = derived
            .derived_mora_units
            .as_ref()
            .expect("derived_mora_units should be populated");
        let joined: String = units.iter().map(|u| u.label.as_str()).collect();
        assert_eq!(joined, "わたしわにほんごおべんきょおしています");
        assert_eq!(units.len(), 18);
        assert_eq!(derived.mora_spans.len(), 18);
        for pair in derived.mora_spans.windows(2) {
            assert!(pair[0].end_ms <= pair[1].start_ms + 1e-3);
        }

        // Scoring user audio directly against the derived units produces 18 attempts at 100%.
        let eval = scorer.score_morae(&MoraScoreRequest {
            card_id: 301,
            target_kana_sequence: joined,
            is_sentence: true,
            reference_mora_phonemes: Some(derived.observed_mora_phonemes),
            target_mora_units: Some(units.clone()),
            canonical_utterance: None,
            user_audio: audio.clone(),
            recorded_at: now_ts(),
        })?;
        assert_eq!(eval.attempts.len(), 18);
        assert!((eval.mora_accuracy_percent - 100.0).abs() < 1e-4);

        // Clusters without a 1:1 kana mapping (e.g., lone devoiced "sh" and unmapped "ky"+"e")
        // fall back cleanly to raw phoneme units and still score accurately.
        let unmapped_seq = [("sh", 2), ("t", 2), ("e", 3), ("ky", 2), ("e", 3)];
        let raw_tokens: Vec<String> = ["sh", "t", "e", "ky", "e"]
            .into_iter()
            .map(str::to_string)
            .collect();
        let grouped = group_ctc_phonemes_into_mora_units(&raw_tokens);
        let grouped_labels: Vec<&str> = grouped.iter().map(|u| u.label.as_str()).collect();
        assert_eq!(grouped_labels, vec!["sh", "て", "kye"]);

        let unmapped_scorer = PhonemeCtcMoraScorer::new(RecordingMockCtcBackend {
            response_logits: synthesize_ctc_logits(&unmapped_seq),
            observed_inputs: Mutex::new(Vec::new()),
        });
        let unmapped_derived = unmapped_scorer
            .derive_reference_mora_target(&audio)?
            .expect("unmapped phoneme cluster derivation should succeed");
        let unmapped_units = unmapped_derived
            .derived_mora_units
            .as_ref()
            .expect("unmapped derived units");
        let unmapped_eval = unmapped_scorer.score_morae(&MoraScoreRequest {
            card_id: 302,
            target_kana_sequence: unmapped_units.iter().map(|u| u.label.as_str()).collect(),
            is_sentence: true,
            reference_mora_phonemes: Some(unmapped_derived.observed_mora_phonemes),
            target_mora_units: Some(unmapped_units.clone()),
            canonical_utterance: None,
            user_audio: audio,
            recorded_at: now_ts(),
        })?;
        assert_eq!(unmapped_eval.attempts.len(), 3);
        assert!((unmapped_eval.mora_accuracy_percent - 100.0).abs() < 1e-4);

        Ok(())
    }
}
