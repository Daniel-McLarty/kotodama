// SPDX-License-Identifier: MPL-2.0

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;
use chrono::{DateTime, Utc};

use crate::anki::validator::{compute_file_sha256, resolve_media_path};
use crate::audio::decode::{
    WORD_PARTICLE_POST_PAD_MS, WORD_PARTICLE_PRE_PAD_MS, compute_mora_slice_window_ms,
    decode_audio_file,
};
use crate::audio::dsp;
use crate::models::{
    AccentDropDiagnosis, AnkiCard, AudioQualityIssue, CanonicalUtterance, DecodedAudio,
    DeckAudioReport, MoraScoreRequest, MoraTimeSpan, PitchExtractionConfig, PitchLevel,
    PracticeTargetClip, ReferenceRealization, ReferenceVerificationRecord,
};
use crate::scoring::card_targets;
use crate::scoring::mora::{self, MoraScorer};
use crate::scoring::pitch;
use crate::storage::db::KotodamaDb;

/// Minimum normalized LCS phoneme overlap percentage (`0.0..=100.0`) required against canonical G2P.
pub const MIN_REFERENCE_PHONEME_OVERLAP_PERCENT: f32 = 50.0;
/// Maximum allowed canonical Viterbi `H`/`L` pitch error percentage (`0.0..=100.0`) on isolated word clips.
pub const MAX_WORD_REFERENCE_PITCH_ERROR_PERCENT: f32 = 60.0;
const MIN_VERIFIABLE_AUDIO_DURATION_MS: u64 = 200;

/// Runs dual-target GIGO verification against a single reference clip, returning both pass/fail status
/// and the native speaker's acoustic [`ReferenceRealization`] when accepted.
#[allow(clippy::too_many_arguments)]
pub fn verify_reference_audio_clip(
    clip: PracticeTargetClip,
    canonical: &CanonicalUtterance,
    decoded: &DecodedAudio,
    audio_sha256: &str,
    scorer: &dyn MoraScorer,
    pitch_config: &PitchExtractionConfig,
    recorded_at: DateTime<Utc>,
) -> Result<ReferenceVerificationRecord> {
    let (record, _spans) = verify_reference_audio_clip_with_spans(
        clip,
        canonical,
        decoded,
        audio_sha256,
        scorer,
        pitch_config,
        recorded_at,
    )?;
    Ok(record)
}

#[allow(clippy::too_many_arguments)]
fn verify_reference_audio_clip_with_spans(
    clip: PracticeTargetClip,
    canonical: &CanonicalUtterance,
    decoded: &DecodedAudio,
    audio_sha256: &str,
    scorer: &dyn MoraScorer,
    pitch_config: &PitchExtractionConfig,
    recorded_at: DateTime<Utc>,
) -> Result<(ReferenceVerificationRecord, Vec<MoraTimeSpan>)> {
    let mora_eval = scorer.score_morae(&MoraScoreRequest {
        target_kana_sequence: canonical.canonical_kana.clone(),
        is_sentence: canonical.accent_phrase_count > 1,
        target_mora_units: None,
        canonical_utterance: Some(canonical.clone()),
        user_audio: decoded.clone(),
    })?;

    let expected_phonemes = mora::canonical_phoneme_sequence(canonical);
    let overlap_percent =
        mora::phoneme_overlap_percent(&expected_phonemes, &mora_eval.recognized_phonemes);

    let mut issues = Vec::new();
    if overlap_percent < MIN_REFERENCE_PHONEME_OVERLAP_PERCENT {
        issues.push(AudioQualityIssue::CanonicalMoraMismatch {
            mora_accuracy_percent: overlap_percent,
            expected_kana: canonical.canonical_kana.clone(),
            recognized_summary: mora_eval.recognized_phonemes.join(" "),
        });
        return Ok((
            ReferenceVerificationRecord {
                audio_sha256: audio_sha256.to_string(),
                canonical_target_key: canonical.canonical_target_key(),
                passed: false,
                mora_accuracy_percent: Some(overlap_percent),
                pitch_matched: None,
                issues,
                reference_realization: None,
                pitch_contrast_st: None,
                verified_at: recorded_at,
            },
            mora_eval.mora_spans,
        ));
    }

    let mut pitch_matched = None;
    let mut pitch_contrast_st = None;
    let mut observed_pitch_levels: Vec<Option<PitchLevel>> = Vec::new();
    if !canonical.morae.is_empty() && mora_eval.mora_spans.len() == canonical.morae.len() {
        let f0 = dsp::extract_f0_contour(decoded, pitch_config)?;
        let expected_pattern = canonical.pitch_pattern_string();
        match dsp::normalize_to_semitones(&f0) {
            Err(_) => {
                pitch_matched = Some(false);
                issues.push(AudioQualityIssue::CanonicalPitchMismatch {
                    expected_pattern,
                    observed_pattern: "·".repeat(canonical.morae.len()),
                    detail: "No voiced pitch contour detected".to_string(),
                });
            }
            Ok((semitones, _)) => {
                let (z_contour, _) = dsp::normalize_semitones_zscore(
                    &semitones,
                    pitch_config.min_zscore_std_semitones,
                )?;
                let pitch_analysis = pitch::evaluate_canonical_pitch_alignment(
                    &semitones,
                    &z_contour,
                    decoded.sample_rate,
                    &mora_eval.mora_spans,
                    canonical,
                    pitch_config,
                )?;

                observed_pitch_levels = pitch_analysis.morae.iter().map(|m| m.user_pitch).collect();
                let observed_pattern: String = observed_pitch_levels
                    .iter()
                    .map(|lvl| lvl.map_or('·', PitchLevel::as_char))
                    .collect();
                let has_voiced_span = pitch_analysis
                    .morae
                    .iter()
                    .any(|m| m.user_median_semitones.is_some());

                let failure_detail = if !has_voiced_span {
                    Some("No voiced pitch contour detected".to_string())
                } else if clip == PracticeTargetClip::Sentence {
                    // Sentence intonation varies naturally across speakers; never reject lexical H/L downsteps.
                    None
                } else {
                    let is_canonical_heiban = canonical.downstep_mora_indices.is_empty();
                    let has_observed_downstep = matches!(
                        pitch_analysis.drop_diagnosis,
                        AccentDropDiagnosis::UnexpectedDrop { .. }
                            | AccentDropDiagnosis::MatchedDrop { .. }
                            | AccentDropDiagnosis::DroppedEarly { .. }
                            | AccentDropDiagnosis::DroppedLate { .. }
                    );
                    let pitch_error =
                        (100.0 - pitch_analysis.transition_accuracy_percent).clamp(0.0, 100.0);
                    if is_canonical_heiban && !has_observed_downstep {
                        None
                    } else if pitch_error > MAX_WORD_REFERENCE_PITCH_ERROR_PERCENT {
                        Some(pitch_analysis.feedback_summary.clone())
                    } else {
                        None
                    }
                };

                if let Some(detail) = failure_detail {
                    pitch_matched = Some(false);
                    issues.push(AudioQualityIssue::CanonicalPitchMismatch {
                        expected_pattern,
                        observed_pattern,
                        detail,
                    });
                } else {
                    pitch_matched = Some(true);
                    pitch_contrast_st =
                        kotodama_scoring::pitch::compute_pitch_contrast_semitones(
                            &pitch_analysis,
                            canonical,
                        );
                }
            }
        }
    }

    let passed = issues.is_empty();
    let reference_realization = if passed {
        let mora_units = mora::derive_mora_units_from_phonemes(&mora_eval.recognized_phonemes);
        let reference_kana: String = mora_units.iter().map(|u| u.label.as_str()).collect();
        Some(ReferenceRealization {
            reference_kana,
            mora_units,
            pitch_levels: observed_pitch_levels,
        })
    } else {
        None
    };

    Ok((
        ReferenceVerificationRecord {
            audio_sha256: audio_sha256.to_string(),
            canonical_target_key: canonical.canonical_target_key(),
            passed,
            mora_accuracy_percent: Some(overlap_percent),
            pitch_matched,
            issues,
            reference_realization,
            pitch_contrast_st,
            verified_at: recorded_at,
        },
        mora_eval.mora_spans,
    ))
}

/// Lazily verifies a single card's reference clip using SQLite `(audio_sha256, canonical_target_key)`
/// caching, returning the verified record when available.
pub fn verify_card_clip_cached(
    card: &mut AnkiCard,
    clip: PracticeTargetClip,
    media_dir: &Path,
    scorer: &dyn MoraScorer,
    db: Option<&KotodamaDb>,
    decoded_audio: Option<&DecodedAudio>,
) -> Option<ReferenceVerificationRecord> {
    let mut mem_cache = HashMap::new();
    let mut report = DeckAudioReport::default();
    verify_card_clip_inner(
        card,
        clip,
        media_dir,
        scorer,
        db,
        &PitchExtractionConfig::default(),
        Utc::now(),
        &mut mem_cache,
        &mut report,
        decoded_audio,
    )
}

/// Verifies word and optional sentence reference clips across `cards`, caching results in SQLite
/// and returning failed `(card_id, card_label, reason)` entries for auto-exclusion.
pub fn verify_deck_reference_audio(
    cards: &mut [AnkiCard],
    media_dir: &Path,
    scorer: &dyn MoraScorer,
    db: Option<&KotodamaDb>,
    report: &mut DeckAudioReport,
) -> Vec<(i64, String, String)> {
    verify_deck_reference_audio_with_progress(cards, media_dir, scorer, db, report, None, |_, _| {
    })
}

/// Verifies word and optional sentence reference clips across `cards` with cancellation and progress
/// callbacks, caching each result in SQLite and returning failed entries for auto-exclusion.
pub fn verify_deck_reference_audio_with_progress(
    cards: &mut [AnkiCard],
    media_dir: &Path,
    scorer: &dyn MoraScorer,
    db: Option<&KotodamaDb>,
    report: &mut DeckAudioReport,
    cancel: Option<&AtomicBool>,
    mut on_progress: impl FnMut(usize, usize),
) -> Vec<(i64, String, String)> {
    let mut mem_cache: HashMap<(String, String), ReferenceVerificationRecord> = HashMap::new();
    let pitch_config = PitchExtractionConfig::default();
    let now = Utc::now();
    let total_cards = cards.len();
    let mut failures = Vec::new();
    on_progress(0, total_cards);

    for (idx, card) in cards.iter_mut().enumerate() {
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            break;
        }
        let was_flagged = card.has_audio_warnings();
        let mut card_issues = Vec::new();
        for clip in [PracticeTargetClip::Word, PracticeTargetClip::Sentence] {
            if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                break;
            }
            if let Some(record) = verify_card_clip_inner(
                card,
                clip,
                media_dir,
                scorer,
                db,
                &pitch_config,
                now,
                &mut mem_cache,
                report,
                None,
            ) && !record.passed
            {
                card_issues.extend(filter_auto_excludable_issues(card, clip, &record.issues));
            }
        }
        if !card_issues.is_empty() {
            let mut reasons = Vec::with_capacity(card_issues.len());
            for issue in card_issues {
                match &issue {
                    AudioQualityIssue::CanonicalMoraMismatch { .. } => {
                        report.canonical_mora_mismatches =
                            report.canonical_mora_mismatches.saturating_add(1);
                    }
                    AudioQualityIssue::CanonicalPitchMismatch { .. } => {
                        report.canonical_pitch_mismatches =
                            report.canonical_pitch_mismatches.saturating_add(1);
                    }
                    _ => {}
                }
                reasons.push(issue.summary());
                if !card.audio_issues.contains(&issue) {
                    card.audio_issues.push(issue);
                }
            }
            if !was_flagged {
                report.flagged_cards = report.flagged_cards.saturating_add(1);
            }
            failures.push((card.card_id, card.display_label(), reasons.join("; ")));
        }
        on_progress(idx + 1, total_cards);
    }

    failures
}

/// Filters `issues` to those eligible for automated card exclusion, skipping pitch-mismatch
/// auto-exclusion when `card` under `clip` has fewer than 3 voiced morae.
pub fn filter_auto_excludable_issues(
    card: &AnkiCard,
    clip: PracticeTargetClip,
    issues: &[AudioQualityIssue],
) -> Vec<AudioQualityIssue> {
    let canonical_voiced_morae = card_targets::resolve_canonical_card_target(card, clip)
        .ok()
        .flatten()
        .map_or(0, |c| {
            c.morae.iter().filter(|m| !m.is_devoiced_canonical).count()
        });

    issues
        .iter()
        .filter(|issue| {
            if let AudioQualityIssue::CanonicalPitchMismatch {
                observed_pattern, ..
            } = issue
            {
                let observed_voiced_morae =
                    observed_pattern.chars().filter(|&c| c == 'H' || c == 'L').count();
                if canonical_voiced_morae < 3 || observed_voiced_morae < 3 {
                    return false;
                }
            }
            true
        })
        .cloned()
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn verify_card_clip_inner(
    card: &mut AnkiCard,
    clip: PracticeTargetClip,
    media_dir: &Path,
    scorer: &dyn MoraScorer,
    db: Option<&KotodamaDb>,
    pitch_config: &PitchExtractionConfig,
    now: DateTime<Utc>,
    mem_cache: &mut HashMap<(String, String), ReferenceVerificationRecord>,
    report: &mut DeckAudioReport,
    predecoded_audio: Option<&DecodedAudio>,
) -> Option<ReferenceVerificationRecord> {
    let (filename, stored_sha) = match clip {
        PracticeTargetClip::Word => (card.word_audio.as_str(), card.word_audio_sha256.clone()),
        PracticeTargetClip::Sentence => (
            card.sentence_audio.as_deref()?,
            card.sentence_audio_sha256.clone(),
        ),
    };
    let path = resolve_media_path(media_dir, filename).filter(|p| p.is_file())?;
    let candidates = card_targets::resolve_canonical_card_target_candidates(card, clip).ok()?;
    let primary = candidates.first()?;
    let sha256 = match stored_sha.filter(|s| !s.is_empty()) {
        Some(sha) => sha,
        None => {
            let computed = compute_file_sha256(&path).ok()?;
            match clip {
                PracticeTargetClip::Word => card.word_audio_sha256 = Some(computed.clone()),
                PracticeTargetClip::Sentence => card.sentence_audio_sha256 = Some(computed.clone()),
            }
            computed
        }
    };
    let target_key = primary.canonical_target_key();
    let cache_key = (sha256.clone(), target_key.clone());
    if let Some(cached) = mem_cache.get(&cache_key) {
        report.cached_verifications = report.cached_verifications.saturating_add(1);
        return Some(cached.clone());
    }
    if let Some(db_hit) =
        db.and_then(|c| c.get_reference_verification(&sha256, &target_key).ok().flatten())
    {
        report.cached_verifications = report.cached_verifications.saturating_add(1);
        mem_cache.insert(cache_key, db_hit.clone());
        if db_hit.passed && db_hit.pitch_contrast_st.is_some()
            && let Some(conn) = db
        {
            let _ = conn.update_byor_corpus_acoustics(
                &card.deck_name,
                card.card_id,
                db_hit.pitch_contrast_st,
                None,
            );
        }
        return Some(db_hit);
    }
    let owned_decoded;
    let decoded = match predecoded_audio {
        Some(audio) if audio.duration_ms() >= MIN_VERIFIABLE_AUDIO_DURATION_MS => audio,
        Some(_) => return None,
        None => {
            owned_decoded = decode_audio_file(&path)
                .ok()
                .filter(|d| d.duration_ms() >= MIN_VERIFIABLE_AUDIO_DURATION_MS)?;
            &owned_decoded
        }
    };
    let mut best: Option<(ReferenceVerificationRecord, CanonicalUtterance, Vec<MoraTimeSpan>)> =
        None;
    for candidate in &candidates {
        if let Ok((record, spans)) = verify_reference_audio_clip_with_spans(
            clip,
            candidate,
            decoded,
            &sha256,
            scorer,
            pitch_config,
            now,
        ) {
            best = Some(match best {
                Some((cur_rec, cur_utt, cur_spans)) => {
                    let chosen = pick_better_verification_record(cur_rec.clone(), record.clone());
                    if chosen.canonical_target_key == record.canonical_target_key
                        && chosen.passed == record.passed
                        && chosen.mora_accuracy_percent == record.mora_accuracy_percent
                    {
                        (record, candidate.clone(), spans)
                    } else {
                        (cur_rec, cur_utt, cur_spans)
                    }
                }
                None => (record, candidate.clone(), spans),
            });
        }
    }
    let (mut verified, matched_utt, matched_spans) = best?;
    verified.canonical_target_key = target_key;

    let mut phrase_slice_ms: Option<(f32, f32)> = None;
    if clip == PracticeTargetClip::Sentence
        && verified.passed
        && matched_spans.len() == matched_utt.morae.len()
        && let Ok(word_utt) = card_targets::resolve_canonical_card_target(card, PracticeTargetClip::Word)
        && let Some(phrase) = card_targets::extract_word_particle_phrase(
            card,
            word_utt.as_ref(),
            Some(&matched_utt),
        )
        && let Some(mora_range) = phrase.sentence_mora_range
    {
        phrase_slice_ms = compute_mora_slice_window_ms(
            &matched_spans,
            mora_range,
            decoded.duration_ms() as f32,
            WORD_PARTICLE_PRE_PAD_MS,
            WORD_PARTICLE_POST_PAD_MS,
        );
    }

    if let Some(conn) = db {
        let _ = conn.upsert_reference_verification(&verified);
        let contrast = verified.passed.then_some(verified.pitch_contrast_st).flatten();
        let _ = conn.update_byor_corpus_acoustics(
            &card.deck_name,
            card.card_id,
            contrast,
            phrase_slice_ms,
        );
    }
    mem_cache.insert(cache_key, verified.clone());
    report.verified_clips = report.verified_clips.saturating_add(1);
    Some(verified)
}

fn pick_better_verification_record(
    current: ReferenceVerificationRecord,
    candidate: ReferenceVerificationRecord,
) -> ReferenceVerificationRecord {
    let candidate_better = match (current.passed, candidate.passed) {
        (false, true) => true,
        (true, false) => false,
        _ => {
            let cur_acc = current.mora_accuracy_percent.unwrap_or(0.0);
            let cand_acc = candidate.mora_accuracy_percent.unwrap_or(0.0);
            match cand_acc.total_cmp(&cur_acc) {
                std::cmp::Ordering::Greater => true,
                std::cmp::Ordering::Less => false,
                std::cmp::Ordering::Equal => {
                    (candidate.pitch_matched == Some(true) && current.pitch_matched != Some(true))
                        || candidate.issues.len() < current.issues.len()
                }
            }
        }
    };
    if candidate_better { candidate } else { current }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;
    use std::fs::{self, File};
    use std::io::Write;
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use chrono::{TimeZone, Utc};

    use super::*;
    use crate::models::CtcLogitsMatrix;
    use crate::scoring::g2p;
    use crate::scoring::mora::{PhonemeCtcBackend, PhonemeCtcMoraScorer};

    const VOCAB: [&str; 24] = [
        "PAD", "UNK", "SOS", "EOS", "a", "i", "u", "e", "o", "k", "s", "t", "n", "h", "b", "m",
        "y", "r", "w", "g", "z", "sh", "ts", "N",
    ];

    fn make_logits(seq: &[(&str, usize)]) -> CtcLogitsMatrix {
        let vocab: Vec<String> = VOCAB.iter().map(|s| (*s).to_string()).collect();
        let vocab_size = vocab.len();
        let mut tokens = vec![0_usize; 3];
        for &(sym, rep) in seq {
            let id = vocab.iter().position(|t| t == sym).expect("vocab sym");
            tokens.extend(std::iter::repeat_n(id, rep));
            tokens.extend([0, 0]);
        }
        tokens.extend([0; 3]);
        let frames = tokens.len();
        let mut logits = vec![-6.0_f32; frames * vocab_size];
        for (t, &id) in tokens.iter().enumerate() {
            logits[t * vocab_size + id] = 6.0;
        }
        CtcLogitsMatrix::new(frames, vocab_size, logits, vocab, 0).expect("valid matrix")
    }

    struct CountingBackend {
        matrix: CtcLogitsMatrix,
        calls: Arc<AtomicUsize>,
    }

    impl PhonemeCtcBackend for CountingBackend {
        fn name(&self) -> &'static str {
            "counting-mock"
        }

        fn infer_logits(&self, _mono_16khz: &[f32]) -> Result<CtcLogitsMatrix> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(self.matrix.clone())
        }
    }

    fn synth_contour_audio(freqs_hz: &[f32], seg_ms: usize) -> DecodedAudio {
        let sr = 16_000_u32;
        let seg_len = (sr as usize * seg_ms) / 1000;
        let mut samples = Vec::with_capacity(freqs_hz.len() * seg_len);
        let mut phase = 0.0_f32;
        for &f in freqs_hz {
            for _ in 0..seg_len {
                if f > 0.0 {
                    phase += TAU * f / sr as f32;
                    samples.push(0.25 * phase.sin());
                } else {
                    samples.push(0.0);
                }
            }
        }
        DecodedAudio {
            samples,
            sample_rate: sr,
            channels: 1,
        }
    }

    fn write_wav(path: &Path, audio: &DecodedAudio) {
        let mut f = File::create(path).expect("create wav");
        let n = audio.samples.len() as u32;
        let data_bytes = n * 2;
        f.write_all(b"RIFF").expect("riff");
        f.write_all(&(36 + data_bytes).to_le_bytes()).expect("size");
        f.write_all(b"WAVEfmt ").expect("fmt");
        for v in [
            16_u32,
            0x0001_0001,
            audio.sample_rate,
            audio.sample_rate * 2,
            0x0010_0002,
        ] {
            f.write_all(&v.to_le_bytes()).expect("hdr");
        }
        f.write_all(b"data").expect("data");
        f.write_all(&data_bytes.to_le_bytes()).expect("db");
        for &s in &audio.samples {
            let q = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
            f.write_all(&q.to_le_bytes()).expect("sample");
        }
    }

    fn test_card(card_id: i64, word: &str, kana: &str, wav_name: &str) -> AnkiCard {
        AnkiCard {
            card_id,
            note_id: card_id,
            deck_name: "Core 2k".to_string(),
            word: word.to_string(),
            kana: kana.to_string(),
            sentence: None,
            sentence_kana: None,
            word_audio: wav_name.to_string(),
            word_audio_sha256: None,
            sentence_audio: None,
            sentence_audio_sha256: None,
            anki_queue: AnkiCard::LEARNED_QUEUE,
            audio_issues: Vec::new(),
            last_pitch_error_percent: None,
            phonetic_profile: None,
        }
    }

    fn sample_ts() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 8, 12, 0, 0).unwrap()
    }

    #[test]
    fn verify_clip_accepts_heiban_alternative_readings_and_sentence_intonation_while_catching_gigo()
    -> Result<()> {
        let canonical = g2p::analyze_japanese_text("飴")?;
        let good_logits = make_logits(&[("a", 5), ("m", 3), ("e", 5)]);
        let cfg = PitchExtractionConfig::default();
        let verify = |clip: PracticeTargetClip,
                      target: &CanonicalUtterance,
                      matrix: CtcLogitsMatrix,
                      freqs: &[f32],
                      sha: &str| {
            let scorer = PhonemeCtcMoraScorer::new(CountingBackend {
                matrix,
                calls: Arc::new(AtomicUsize::new(0)),
            });
            verify_reference_audio_clip(
                clip,
                target,
                &synth_contour_audio(freqs, 250),
                sha,
                &scorer,
                &cfg,
                sample_ts(),
            )
        };

        // 1. Standard Heiban rising contour passes and stores reference realization.
        let good = verify(
            PracticeTargetClip::Word,
            &canonical,
            good_logits.clone(),
            &[140.0, 220.0],
            "sha-good",
        )?;
        assert!(good.passed, "{:?}", good.issues);
        assert_eq!(good.pitch_matched, Some(true));
        let good_contrast = good.pitch_contrast_st.expect("prominent contrast recorded");
        assert!(good_contrast > 5.0, "expected >5 st contrast, got {good_contrast}");
        assert_eq!(
            good.reference_realization
                .as_ref()
                .map(|r| r.reference_kana.as_str()),
            Some("あめ")
        );

        // 2. Calm/flat Heiban word recording passes with low contrast without auto-exclusion.
        let flat_heiban = verify(
            PracticeTargetClip::Word,
            &canonical,
            good_logits.clone(),
            &[170.0, 170.0],
            "sha-flat-heiban",
        )?;
        assert!(flat_heiban.passed, "{:?}", flat_heiban.issues);
        let flat_contrast = flat_heiban.pitch_contrast_st.expect("subtle contrast recorded");
        assert!(flat_contrast < 1.0 && good_contrast > flat_contrast + 4.0);

        // 3. Opposite word accent (H-L instead of canonical L-H, 100% pitch error > 60%) fails.
        let inverted = verify(
            PracticeTargetClip::Word,
            &canonical,
            good_logits.clone(),
            &[220.0, 140.0],
            "sha-inv",
        )?;
        assert!(!inverted.passed && inverted.pitch_matched == Some(false));
        assert!(inverted.pitch_contrast_st.is_none());
        assert!(matches!(
            inverted.issues.first(),
            Some(AudioQualityIssue::CanonicalPitchMismatch { .. })
        ));

        // 4. Unvoiced/silent audio fails pitch check.
        let silent_pitch = verify(
            PracticeTargetClip::Word,
            &canonical,
            good_logits,
            &[0.0, 0.0],
            "sha-silent",
        )?;
        assert!(!silent_pitch.passed);
        assert!(matches!(
            silent_pitch.issues.first(),
            Some(AudioQualityIssue::CanonicalPitchMismatch { .. })
        ));

        // 5. Completely wrong clip (< 50% phoneme overlap) fails reading check.
        let wrong = verify(
            PracticeTargetClip::Word,
            &canonical,
            make_logits(&[("k", 3), ("u", 4), ("ts", 3), ("u", 4)]),
            &[0.0, 0.0],
            "sha-wrong",
        )?;
        assert!(!wrong.passed && wrong.pitch_matched.is_none());
        assert!(matches!(
            wrong.issues.first(),
            Some(AudioQualityIssue::CanonicalMoraMismatch { .. })
        ));

        // 6. Valid alternative kanji reading (何: なに canonical vs なん spoken) passes >= 50% overlap.
        let nani_canonical = g2p::analyze_japanese_text("何")?;
        assert_eq!(nani_canonical.canonical_kana, "なに");
        let nan_record = verify(
            PracticeTargetClip::Word,
            &nani_canonical,
            make_logits(&[("n", 3), ("a", 4), ("N", 4)]),
            &[200.0, 150.0],
            "sha-nan",
        )?;
        assert!(nan_record.passed, "{:?}", nan_record.issues);
        assert_eq!(
            nan_record
                .reference_realization
                .as_ref()
                .map(|r| r.reference_kana.as_str()),
            Some("なん")
        );

        // 7. Sentence Audio never fails lexical H/L downsteps, only unvoiced/degenerate contours.
        let sent_canonical = g2p::analyze_japanese_text("水を飲む。")?;
        let sent_logits = make_logits(&[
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
        let expressive_sent = verify(
            PracticeTargetClip::Sentence,
            &sent_canonical,
            sent_logits.clone(),
            &[230.0, 210.0, 190.0, 170.0, 150.0],
            "sha-sent-ok",
        )?;
        assert!(expressive_sent.passed, "{:?}", expressive_sent.issues);

        let unvoiced_sent = verify(
            PracticeTargetClip::Sentence,
            &sent_canonical,
            sent_logits,
            &[0.0, 0.0, 0.0, 0.0, 0.0],
            "sha-sent-unvoiced",
        )?;
        assert!(!unvoiced_sent.passed);
        assert!(matches!(
            unvoiced_sent.issues.first(),
            Some(AudioQualityIssue::CanonicalPitchMismatch { .. })
        ));
        Ok(())
    }

    #[test]
    fn verify_deck_caches_by_sha256_in_sqlite_and_rechecks_on_file_change() -> Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "kotodama-verifier-test-{}",
            Utc::now().timestamp_nanos_opt().unwrap_or(1)
        ));
        fs::create_dir_all(&dir)?;
        let wav_path = dir.join("atama.wav");
        write_wav(&wav_path, &synth_contour_audio(&[140.0, 220.0, 220.0], 200));

        let db = KotodamaDb::open_in_memory()?;
        let calls = Arc::new(AtomicUsize::new(0));
        let scorer = PhonemeCtcMoraScorer::new(CountingBackend {
            matrix: make_logits(&[("a", 5), ("t", 3), ("a", 5), ("m", 3), ("a", 5)]),
            calls: calls.clone(),
        });
        let run_sync = |cards: &mut [AnkiCard]| {
            let mut r = DeckAudioReport {
                total_cards: cards.len(),
                total_clips_checked: cards.len(),
                ..DeckAudioReport::default()
            };
            let failures = verify_deck_reference_audio(cards, &dir, &scorer, Some(&db), &mut r);
            (r, failures)
        };

        let mut cards = vec![test_card(42, "頭", "あたま", "atama.wav")];
        let (r1, f1) = run_sync(&mut cards);
        assert!(f1.is_empty() && r1.verified_clips == 1 && r1.cached_verifications == 0);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let mut cards2 = vec![test_card(42, "頭", "あたま", "atama.wav")];
        let (r2, f2) = run_sync(&mut cards2);
        assert!(f2.is_empty() && r2.verified_clips == 0 && r2.cached_verifications == 1);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        write_wav(&wav_path, &synth_contour_audio(&[220.0, 140.0, 140.0], 200));
        let mut cards3 = vec![test_card(42, "頭", "あたま", "atama.wav")];
        let (r3, f3) = run_sync(&mut cards3);
        assert_eq!(
            (
                f3.len(),
                r3.verified_clips,
                r3.canonical_pitch_mismatches,
                r3.flagged_cards
            ),
            (1, 1, 1, 1)
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn verify_deck_matches_multi_turn_dialogue_against_single_turn_b_audio() -> Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "kotodama-verifier-dialogue-{}",
            Utc::now().timestamp_nanos_opt().unwrap_or(2)
        ));
        fs::create_dir_all(&dir)?;
        let wav_path = dir.join("turn_b.wav");
        write_wav(
            &wav_path,
            &synth_contour_audio(&[200.0, 160.0, 200.0, 150.0, 150.0], 200),
        );

        let mut card = test_card(77, "元気", "げんき", "word.wav");
        card.sentence = Some("A: お元気ですか。 B: はい、元気。".to_string());
        card.sentence_audio = Some("turn_b.wav".to_string());

        let scorer = PhonemeCtcMoraScorer::new(CountingBackend {
            matrix: make_logits(&[
                ("h", 3),
                ("a", 4),
                ("i", 4),
                ("g", 3),
                ("e", 4),
                ("N", 4),
                ("k", 3),
                ("i", 4),
            ]),
            calls: Arc::new(AtomicUsize::new(0)),
        });

        let mut cards = vec![card];
        let mut report = DeckAudioReport {
            total_cards: 1,
            total_clips_checked: 1,
            ..DeckAudioReport::default()
        };
        let failures = verify_deck_reference_audio(&mut cards, &dir, &scorer, None, &mut report);
        assert!(failures.is_empty(), "Unexpected failures: {failures:?}");
        assert!(cards[0].audio_issues.is_empty());

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn verify_deck_skips_pitch_mismatch_auto_exclusion_for_under_three_voiced_morae() -> Result<()>
    {
        let dir = std::env::temp_dir().join(format!(
            "kotodama-verifier-short-{}",
            Utc::now().timestamp_nanos_opt().unwrap_or(3)
        ));
        fs::create_dir_all(&dir)?;

        // 1. Devoiced 2-mora word ("好き": す is devoiced -> 1 voiced mora) with inverted/silent pitch.
        let suki_wav = dir.join("suki.wav");
        write_wav(&suki_wav, &synth_contour_audio(&[0.0, 0.0], 250));
        let mut suki_card = test_card(81, "好き", "すき", "suki.wav");
        let suki_scorer = PhonemeCtcMoraScorer::new(CountingBackend {
            matrix: make_logits(&[("s", 3), ("u", 4), ("k", 3), ("i", 4)]),
            calls: Arc::new(AtomicUsize::new(0)),
        });

        let mut cards = vec![suki_card.clone()];
        let mut report = DeckAudioReport::default();
        let failures =
            verify_deck_reference_audio(&mut cards, &dir, &suki_scorer, None, &mut report);
        assert!(failures.is_empty(), "Short devoiced word should not auto-exclude: {failures:?}");
        assert_eq!(report.canonical_pitch_mismatches, 0);

        // 2. Isolated 2-mora word ("そこ": 2 voiced morae < 3) with inverted pitch.
        let soko_wav = dir.join("soko.wav");
        write_wav(&soko_wav, &synth_contour_audio(&[220.0, 140.0], 250));
        suki_card.card_id = 82;
        suki_card.word = "そこ".to_string();
        suki_card.kana = "そこ".to_string();
        suki_card.word_audio = "soko.wav".to_string();
        let soko_scorer = PhonemeCtcMoraScorer::new(CountingBackend {
            matrix: make_logits(&[("s", 3), ("o", 4), ("k", 3), ("o", 4)]),
            calls: Arc::new(AtomicUsize::new(0)),
        });
        let mut soko_cards = vec![suki_card];
        let mut soko_report = DeckAudioReport::default();
        let soko_failures =
            verify_deck_reference_audio(&mut soko_cards, &dir, &soko_scorer, None, &mut soko_report);
        assert!(
            soko_failures.is_empty(),
            "2-mora word should not auto-exclude for pitch mismatch: {soko_failures:?}"
        );
        assert_eq!(soko_report.canonical_pitch_mismatches, 0);

        // 3. Multi-mora word ("世界": 3 canonical voiced morae) with 0 detected voiced morae ('···').
        let sekai_wav = dir.join("sekai.wav");
        write_wav(&sekai_wav, &synth_contour_audio(&[0.0, 0.0, 0.0], 300));
        let sekai_card = test_card(83, "世界", "せかい", "sekai.wav");
        let sekai_scorer = PhonemeCtcMoraScorer::new(CountingBackend {
            matrix: make_logits(&[("s", 3), ("e", 4), ("k", 3), ("a", 4), ("i", 4)]),
            calls: Arc::new(AtomicUsize::new(0)),
        });
        let mut sekai_cards = vec![sekai_card];
        let mut sekai_report = DeckAudioReport::default();
        let sekai_failures =
            verify_deck_reference_audio(&mut sekai_cards, &dir, &sekai_scorer, None, &mut sekai_report);
        assert!(
            sekai_failures.is_empty(),
            "0 detected voiced morae should not auto-exclude for pitch mismatch: {sekai_failures:?}"
        );
        assert_eq!(sekai_report.canonical_pitch_mismatches, 0);

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
