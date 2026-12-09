// SPDX-License-Identifier: MPL-2.0

use std::collections::HashMap;
use std::path::Path;

use anyhow::Result;
use chrono::{DateTime, Utc};

use crate::anki::validator::{compute_file_sha256, resolve_media_path};
use crate::audio::decode::decode_audio_file;
use crate::audio::dsp;
use crate::models::{
    AnkiCard, AudioQualityIssue, CanonicalUtterance, DecodedAudio, DeckAudioReport,
    MoraScoreRequest, PitchExtractionConfig, PitchLevel, PracticeTargetClip,
    ReferenceVerificationRecord,
};
use crate::scoring::g2p;
use crate::scoring::mora::MoraScorer;
use crate::scoring::pitch;
use crate::storage::db::KotodamaDb;

/// Minimum canonical mora clarity percentage (`0.0..=100.0`) required for reference audio to pass.
pub const MIN_REFERENCE_MORA_ACCURACY_PERCENT: f32 = 75.0;
/// Minimum canonical Viterbi `H`/`L` pitch-state agreement (`0.0..=100.0`) required for reference audio.
pub const MIN_SENTENCE_PITCH_HL_ACCURACY_PERCENT: f32 = 60.0;
/// Minimum voiced semitone span across an isolated word clip with `H`/`L` contrast.
pub const MIN_WORD_PITCH_SPAN_SEMITONES: f32 = 1.5;
/// Minimum normalized z-score span across an isolated word clip with `H`/`L` contrast.
pub const MIN_WORD_PITCH_SPAN_Z: f32 = 0.85;
const MIN_VERIFIABLE_AUDIO_DURATION_MS: u64 = 200;

/// Runs canonical G2P reading and Viterbi `H`/`L` pitch verification against a single reference audio clip.
#[allow(clippy::too_many_arguments)]
pub fn verify_reference_audio_clip(
    card_id: i64,
    clip: PracticeTargetClip,
    canonical: &CanonicalUtterance,
    decoded: &DecodedAudio,
    audio_sha256: &str,
    scorer: &dyn MoraScorer,
    pitch_config: &PitchExtractionConfig,
    recorded_at: DateTime<Utc>,
) -> Result<ReferenceVerificationRecord> {
    let mora_eval = scorer.score_morae(&MoraScoreRequest {
        card_id,
        target_kana_sequence: canonical.canonical_kana.clone(),
        is_sentence: canonical.accent_phrase_count > 1,
        target_mora_units: None,
        canonical_utterance: Some(canonical.clone()),
        user_audio: decoded.clone(),
        recorded_at,
    })?;

    let mut issues = Vec::new();
    if mora_eval.mora_accuracy_percent < MIN_REFERENCE_MORA_ACCURACY_PERCENT {
        issues.push(AudioQualityIssue::CanonicalMoraMismatch {
            mora_accuracy_percent: mora_eval.mora_accuracy_percent,
            expected_kana: canonical.canonical_kana.clone(),
            recognized_summary: mora_eval.recognized_phonemes.join(" "),
        });
        return Ok(ReferenceVerificationRecord {
            audio_sha256: audio_sha256.to_string(),
            canonical_target_key: canonical.canonical_target_key(),
            passed: false,
            mora_accuracy_percent: Some(mora_eval.mora_accuracy_percent),
            pitch_matched: None,
            issues,
            verified_at: recorded_at,
        });
    }

    let mut pitch_matched = None;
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

                let observed_pattern: String = pitch_analysis
                    .morae
                    .iter()
                    .map(|m| m.user_pitch.map_or('·', PitchLevel::as_char))
                    .collect();
                let (st_span, z_span) = voiced_pitch_spans(&pitch_analysis.morae);
                let has_hl_contrast =
                    canonical.morae.iter().any(|m| m.pitch_level == PitchLevel::High)
                        && canonical.morae.iter().any(|m| m.pitch_level == PitchLevel::Low);

                let failure_detail = if st_span.is_none() {
                    Some("No voiced pitch contour detected".to_string())
                } else if clip == PracticeTargetClip::Word
                    && has_hl_contrast
                    && (st_span.unwrap_or(0.0) < MIN_WORD_PITCH_SPAN_SEMITONES
                        || z_span.unwrap_or(0.0) < MIN_WORD_PITCH_SPAN_Z)
                {
                    Some("Flat or low-contrast pitch contour".to_string())
                } else if pitch_analysis.transition_accuracy_percent
                    < MIN_SENTENCE_PITCH_HL_ACCURACY_PERCENT
                {
                    Some(pitch_analysis.feedback_summary)
                } else {
                    None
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
                }
            }
        }
    }

    Ok(ReferenceVerificationRecord {
        audio_sha256: audio_sha256.to_string(),
        canonical_target_key: canonical.canonical_target_key(),
        passed: issues.is_empty(),
        mora_accuracy_percent: Some(mora_eval.mora_accuracy_percent),
        pitch_matched,
        issues,
        verified_at: recorded_at,
    })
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
    let mut mem_cache: HashMap<(String, String), ReferenceVerificationRecord> = HashMap::new();
    let pitch_config = PitchExtractionConfig::default();
    let now = Utc::now();
    let mut failures = Vec::new();

    for card in cards {
        let was_flagged = card.has_audio_warnings();
        let mut card_issues = Vec::new();
        for clip in [PracticeTargetClip::Word, PracticeTargetClip::Sentence] {
            if let Some(record) = verify_card_clip(card, clip, media_dir, scorer, db, &pitch_config, now, &mut mem_cache, report)
                && !record.passed
            {
                card_issues.extend(record.issues);
            }
        }
        if !card_issues.is_empty() {
            let mut reasons = Vec::with_capacity(card_issues.len());
            for issue in card_issues {
                match &issue {
                    AudioQualityIssue::CanonicalMoraMismatch { .. } => {
                        report.canonical_mora_mismatches = report.canonical_mora_mismatches.saturating_add(1);
                    }
                    AudioQualityIssue::CanonicalPitchMismatch { .. } => {
                        report.canonical_pitch_mismatches = report.canonical_pitch_mismatches.saturating_add(1);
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
    }

    failures
}

#[allow(clippy::too_many_arguments)]
fn verify_card_clip(
    card: &mut AnkiCard,
    clip: PracticeTargetClip,
    media_dir: &Path,
    scorer: &dyn MoraScorer,
    db: Option<&KotodamaDb>,
    pitch_config: &PitchExtractionConfig,
    now: DateTime<Utc>,
    mem_cache: &mut HashMap<(String, String), ReferenceVerificationRecord>,
    report: &mut DeckAudioReport,
) -> Option<ReferenceVerificationRecord> {
    let (filename, stored_sha) = match clip {
        PracticeTargetClip::Word => (card.word_audio.as_str(), card.word_audio_sha256.clone()),
        PracticeTargetClip::Sentence => (card.sentence_audio.as_deref()?, card.sentence_audio_sha256.clone()),
    };
    let path = resolve_media_path(media_dir, filename).filter(|p| p.is_file())?;
    let canonical = g2p::resolve_canonical_card_target(card, clip).ok().flatten()?;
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
    let target_key = canonical.canonical_target_key();
    let cache_key = (sha256.clone(), target_key.clone());
    if let Some(cached) = mem_cache.get(&cache_key) {
        report.cached_verifications = report.cached_verifications.saturating_add(1);
        return Some(cached.clone());
    }
    if let Some(db_hit) = db.and_then(|c| c.get_reference_verification(&sha256, &target_key).ok().flatten()) {
        report.cached_verifications = report.cached_verifications.saturating_add(1);
        mem_cache.insert(cache_key, db_hit.clone());
        return Some(db_hit);
    }
    let decoded = decode_audio_file(&path).ok().filter(|d| d.duration_ms() >= MIN_VERIFIABLE_AUDIO_DURATION_MS)?;
    let verified = verify_reference_audio_clip(
        card.card_id, clip, &canonical, &decoded, &sha256, scorer, pitch_config, now,
    ).ok()?;
    if let Some(conn) = db {
        let _ = conn.upsert_reference_verification(&verified);
    }
    mem_cache.insert(cache_key, verified.clone());
    report.verified_clips = report.verified_clips.saturating_add(1);
    Some(verified)
}

fn voiced_pitch_spans(morae: &[crate::models::MoraPitchComparison]) -> (Option<f32>, Option<f32>) {
    let st_vals: Vec<f32> = morae.iter().filter_map(|m| m.user_median_semitones).collect();
    let z_vals: Vec<f32> = morae.iter().filter_map(|m| m.user_median_z).collect();
    let span = |vals: &[f32]| -> Option<f32> {
        if vals.is_empty() {
            return None;
        }
        let min_v = vals.iter().copied().fold(f32::INFINITY, f32::min);
        let max_v = vals.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        Some(max_v - min_v)
    };
    (span(&st_vals), span(&z_vals))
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
        for v in [16_u32, 0x0001_0001, audio.sample_rate, audio.sample_rate * 2, 0x0010_0002] {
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
        }
    }

    fn sample_ts() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 8, 12, 0, 0).unwrap()
    }

    #[test]
    fn verify_clip_accepts_good_audio_and_flags_mora_pitch_and_flat_mismatches() -> Result<()> {
        let canonical = g2p::analyze_japanese_text("飴")?;
        let good_logits = make_logits(&[("a", 5), ("m", 3), ("e", 5)]);
        let cfg = PitchExtractionConfig::default();
        let verify = |matrix: CtcLogitsMatrix, freqs: &[f32], sha: &str| {
            let scorer = PhonemeCtcMoraScorer::new(CountingBackend {
                matrix,
                calls: Arc::new(AtomicUsize::new(0)),
            });
            verify_reference_audio_clip(
                1,
                PracticeTargetClip::Word,
                &canonical,
                &synth_contour_audio(freqs, 250),
                sha,
                &scorer,
                &cfg,
                sample_ts(),
            )
        };

        let good = verify(good_logits.clone(), &[140.0, 220.0], "sha-good")?;
        assert!(good.passed, "{:?}", good.issues);
        assert_eq!(good.pitch_matched, Some(true));

        let inverted = verify(good_logits.clone(), &[220.0, 140.0], "sha-inv")?;
        assert!(!inverted.passed && inverted.pitch_matched == Some(false));
        assert!(matches!(inverted.issues.first(), Some(AudioQualityIssue::CanonicalPitchMismatch { .. })));

        let flat = verify(good_logits, &[170.0, 170.0], "sha-flat")?;
        assert!(!flat.passed);
        assert!(matches!(flat.issues.first(), Some(AudioQualityIssue::CanonicalPitchMismatch { .. })));

        let wrong = verify(make_logits(&[("k", 3), ("u", 4), ("ts", 3), ("u", 4)]), &[0.0, 0.0], "sha-wrong")?;
        assert!(!wrong.passed && wrong.pitch_matched.is_none());
        assert!(matches!(wrong.issues.first(), Some(AudioQualityIssue::CanonicalMoraMismatch { .. })));
        Ok(())
    }

    #[test]
    fn verify_deck_caches_by_sha256_in_sqlite_and_rechecks_on_file_change() -> Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "kotodama-verifier-test-{}",
            Utc::now().timestamp_nanos_opt().unwrap_or(1)
        ));
        fs::create_dir_all(&dir)?;
        let wav_path = dir.join("ame.wav");
        write_wav(&wav_path, &synth_contour_audio(&[140.0, 220.0], 250));

        let db = KotodamaDb::open_in_memory()?;
        let calls = Arc::new(AtomicUsize::new(0));
        let scorer = PhonemeCtcMoraScorer::new(CountingBackend {
            matrix: make_logits(&[("a", 5), ("m", 3), ("e", 5)]),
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

        let mut cards = vec![test_card(42, "飴", "あめ", "ame.wav")];
        let (r1, f1) = run_sync(&mut cards);
        assert!(f1.is_empty() && r1.verified_clips == 1 && r1.cached_verifications == 0);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let mut cards2 = vec![test_card(42, "飴", "あめ", "ame.wav")];
        let (r2, f2) = run_sync(&mut cards2);
        assert!(f2.is_empty() && r2.verified_clips == 0 && r2.cached_verifications == 1);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        write_wav(&wav_path, &synth_contour_audio(&[220.0, 140.0], 250));
        let mut cards3 = vec![test_card(42, "飴", "あめ", "ame.wav")];
        let (r3, f3) = run_sync(&mut cards3);
        assert_eq!(
            (f3.len(), r3.verified_clips, r3.canonical_pitch_mismatches, r3.flagged_cards),
            (1, 1, 1, 1)
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
