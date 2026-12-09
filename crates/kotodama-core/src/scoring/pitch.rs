// SPDX-License-Identifier: MPL-2.0

use anyhow::{Result, bail};

use crate::audio::dsp::{
    analyze_pitch_contour, f0_frame_center_ms, normalize_semitones_zscore,
    reject_semitone_octave_spikes,
};
use crate::models::{
    AccentDropDiagnosis, CombinedScoreBreakdown, DecodedAudio, MoraPitchAnalysis,
    MoraPitchComparison, MoraTimeSpan, PitchAnalysis, PitchExtractionConfig, PitchTransition,
    PracticeMode, ScoreThresholds,
};
use crate::scoring::mora;

const MORA_TRANSITION_Z_THRESHOLD: f32 = 0.55;
const MORA_TRANSITION_BLEND_WEIGHT: f32 = 0.30;

/// Evaluates user pitch contour against reference audio using YIN `F0`, z-score normalization, and DTW.
pub fn score_pitch(
    reference: &DecodedAudio,
    user: &DecodedAudio,
    config: &PitchExtractionConfig,
) -> Result<PitchAnalysis> {
    analyze_pitch_contour(reference, user, config)
}

/// Evaluates pitch contour against reference audio and projects CTC mora spans onto `F0` when available.
pub fn score_pitch_with_mora_alignment(
    reference: &DecodedAudio,
    user: &DecodedAudio,
    config: &PitchExtractionConfig,
    reference_spans: Option<&[MoraTimeSpan]>,
    user_spans: Option<&[MoraTimeSpan]>,
) -> Result<PitchAnalysis> {
    let base = analyze_pitch_contour(reference, user, config)?;

    let (Some(ref_spans), Some(usr_spans)) = (reference_spans, user_spans) else {
        return Ok(base);
    };
    if ref_spans.is_empty() || ref_spans.len() != usr_spans.len() {
        return Ok(base);
    }

    let (ref_z, _) =
        normalize_semitones_zscore(&base.reference_semitones, config.min_zscore_std_semitones)?;
    let (user_z, _) =
        normalize_semitones_zscore(&base.user_semitones, config.min_zscore_std_semitones)?;

    let mora_pitch = evaluate_mora_aligned_pitch(
        &base.reference_semitones,
        &ref_z,
        reference.sample_rate,
        ref_spans,
        &base.user_semitones,
        &user_z,
        user.sample_rate,
        usr_spans,
        config,
    )?;

    let has_comparable_transitions = mora_pitch.morae.iter().any(|m| {
        !matches!(
            m.reference_transition,
            PitchTransition::Start | PitchTransition::Unvoiced
        ) && !matches!(
            m.user_transition,
            PitchTransition::Start | PitchTransition::Unvoiced
        )
    });

    if !has_comparable_transitions {
        let base_error = base.pitch_error_percent;
        return base.with_mora_pitch(mora_pitch, base_error);
    }

    let transition_error = (100.0 - mora_pitch.transition_accuracy_percent).clamp(0.0, 100.0);
    let blended_error = ((1.0 - MORA_TRANSITION_BLEND_WEIGHT) * base.pitch_error_percent
        + MORA_TRANSITION_BLEND_WEIGHT * transition_error)
        .clamp(0.0, 100.0);

    base.with_mora_pitch(mora_pitch, blended_error)
}

/// Compares per-mora median pitch levels and transitions between reference and user `F0` contours.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_mora_aligned_pitch(
    reference_semitones: &[Option<f32>],
    reference_z: &[Option<f32>],
    reference_sample_rate: u32,
    reference_spans: &[MoraTimeSpan],
    user_semitones: &[Option<f32>],
    user_z: &[Option<f32>],
    user_sample_rate: u32,
    user_spans: &[MoraTimeSpan],
    config: &PitchExtractionConfig,
) -> Result<MoraPitchAnalysis> {
    if reference_spans.is_empty() || user_spans.is_empty() {
        bail!("Mora-aligned pitch evaluation requires non-empty mora spans");
    }
    if reference_spans.len() != user_spans.len() {
        bail!(
            "Reference mora span count ({}) does not match user mora span count ({})",
            reference_spans.len(),
            user_spans.len()
        );
    }

    let cleaned_ref_st = reject_semitone_octave_spikes(reference_semitones);
    let cleaned_user_st = reject_semitone_octave_spikes(user_semitones);
    let cleaned_ref_z: Vec<Option<f32>> = reference_z
        .iter()
        .zip(cleaned_ref_st.iter())
        .map(|(&z, &st)| st.and(z))
        .collect();
    let cleaned_user_z: Vec<Option<f32>> = user_z
        .iter()
        .zip(cleaned_user_st.iter())
        .map(|(&z, &st)| st.and(z))
        .collect();

    let kana_seq: Vec<String> = reference_spans.iter().map(|s| s.kana.clone()).collect();
    let mut morae = Vec::with_capacity(reference_spans.len());
    let mut neutral_flags = Vec::with_capacity(reference_spans.len());
    let mut prev_ref_z: Option<f32> = None;
    let mut prev_user_z: Option<f32> = None;
    let mut prev_had_unvoiced = false;
    let mut comparable_total = 0_usize;
    let mut comparable_matched = 0_usize;

    for (idx, (ref_span, user_span)) in reference_spans.iter().zip(user_spans.iter()).enumerate() {
        let ref_med_z =
            project_span_median(&cleaned_ref_z, reference_sample_rate, ref_span, config);
        let ref_med_st =
            project_span_median(&cleaned_ref_st, reference_sample_rate, ref_span, config);
        let user_med_z = project_span_median(&cleaned_user_z, user_sample_rate, user_span, config);
        let user_med_st =
            project_span_median(&cleaned_user_st, user_sample_rate, user_span, config);

        let ref_transition = classify_transition(ref_med_z, &mut prev_ref_z);
        let user_transition = classify_transition(user_med_z, &mut prev_user_z);

        let is_both_unvoiced = ref_transition == PitchTransition::Unvoiced
            && user_transition == PitchTransition::Unvoiced;
        let is_adjacent_to_unvoiced = prev_had_unvoiced
            || ref_transition == PitchTransition::Start
            || user_transition == PitchTransition::Start;
        let is_devoiced_unvoiced = ((user_transition == PitchTransition::Unvoiced
            && ref_transition != PitchTransition::Unvoiced)
            || (ref_transition == PitchTransition::Unvoiced
                && user_transition != PitchTransition::Unvoiced))
            && mora::is_acceptable_pitch_devoicing(&kana_seq, idx);
        let is_neutral = is_both_unvoiced || is_adjacent_to_unvoiced || is_devoiced_unvoiced;
        let transition_matched = if is_neutral {
            true
        } else {
            ref_transition == user_transition
        };

        if !is_neutral {
            comparable_total += 1;
            if transition_matched {
                comparable_matched += 1;
            }
        }
        neutral_flags.push(is_neutral);
        prev_had_unvoiced = ref_transition == PitchTransition::Unvoiced
            || user_transition == PitchTransition::Unvoiced;

        morae.push(MoraPitchComparison {
            mora_index: idx,
            kana: ref_span.kana.clone(),
            reference_median_z: ref_med_z,
            user_median_z: user_med_z,
            reference_median_semitones: ref_med_st,
            user_median_semitones: user_med_st,
            reference_transition: ref_transition,
            user_transition,
            canonical_pitch: None,
            reference_pitch: None,
            user_pitch: None,
            transition_matched,
            note: None,
        });
    }

    let transition_accuracy_percent = if comparable_total == 0 {
        100.0
    } else {
        (comparable_matched as f32 / comparable_total as f32) * 100.0
    };

    let (drop_diagnosis, feedback_summary) = diagnose_accent_drops(&mut morae, &neutral_flags);

    Ok(MoraPitchAnalysis {
        morae,
        transition_accuracy_percent,
        drop_diagnosis,
        feedback_summary,
    })
}

fn classify_transition(
    current_z: Option<f32>,
    prev_adjacent_z: &mut Option<f32>,
) -> PitchTransition {
    let Some(curr) = current_z.filter(|v| v.is_finite()) else {
        *prev_adjacent_z = None;
        return PitchTransition::Unvoiced;
    };
    let transition = match *prev_adjacent_z {
        None => PitchTransition::Start,
        Some(prev) => {
            let delta = curr - prev;
            if delta >= MORA_TRANSITION_Z_THRESHOLD {
                PitchTransition::Rise
            } else if delta <= -MORA_TRANSITION_Z_THRESHOLD {
                PitchTransition::Drop
            } else {
                PitchTransition::Flat
            }
        }
    };
    *prev_adjacent_z = Some(curr);
    transition
}

fn project_span_median(
    contour: &[Option<f32>],
    sample_rate: u32,
    span: &MoraTimeSpan,
    config: &PitchExtractionConfig,
) -> Option<f32> {
    if contour.is_empty() || sample_rate == 0 {
        return None;
    }

    let collect_in_window = |start_ms: f32, end_ms: f32| -> Vec<f32> {
        contour
            .iter()
            .enumerate()
            .filter_map(|(idx, &val)| {
                let v = val.filter(|x| x.is_finite())?;
                let t_ms = f0_frame_center_ms(idx, sample_rate, config);
                (t_ms >= start_ms && t_ms <= end_ms).then_some(v)
            })
            .collect()
    };

    let mut vals = collect_in_window(span.nucleus_start_ms, span.nucleus_end_ms);
    let nucleus_span_ms = (span.nucleus_end_ms - span.nucleus_start_ms).max(0.0);
    if vals.is_empty() && nucleus_span_ms < config.hop_ms * 1.5 {
        vals = collect_in_window(span.start_ms, span.end_ms);
        if vals.is_empty() {
            let target_ms = 0.5 * (span.nucleus_start_ms + span.nucleus_end_ms);
            let max_dist_ms = config.hop_ms * 1.5;
            let mut best: Option<(f32, f32)> = None;
            for (idx, &val) in contour.iter().enumerate() {
                let Some(v) = val.filter(|x| x.is_finite()) else {
                    continue;
                };
                let t_ms = f0_frame_center_ms(idx, sample_rate, config);
                let outside_span = if t_ms < span.start_ms {
                    span.start_ms - t_ms
                } else if t_ms > span.end_ms {
                    t_ms - span.end_ms
                } else {
                    0.0
                };
                if outside_span <= max_dist_ms {
                    let dist = (t_ms - target_ms).abs();
                    if best.is_none_or(|(best_dist, _)| dist < best_dist) {
                        best = Some((dist, v));
                    }
                }
            }
            if let Some((_, v)) = best {
                vals.push(v);
            }
        }
    }

    median_value(&mut vals)
}

fn median_value(values: &mut [f32]) -> Option<f32> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f32::total_cmp);
    let mid = values.len() / 2;
    if values.len().is_multiple_of(2) {
        Some(0.5 * (values[mid - 1] + values[mid]))
    } else {
        Some(values[mid])
    }
}

fn diagnose_accent_drops(
    morae: &mut [MoraPitchComparison],
    neutral_flags: &[bool],
) -> (AccentDropDiagnosis, String) {
    let ref_drop = morae
        .iter()
        .enumerate()
        .position(|(i, m)| !neutral_flags[i] && m.reference_transition == PitchTransition::Drop);
    let user_drop = morae
        .iter()
        .enumerate()
        .position(|(i, m)| !neutral_flags[i] && m.user_transition == PitchTransition::Drop);

    let (diagnosis, summary) = match (ref_drop, user_drop) {
        (Some(r), Some(u)) if u < r => {
            let user_kana = morae[u].kana.clone();
            let expected_kana = morae[r].kana.clone();
            morae[u].note = Some("Dropped early".to_string());
            morae[r].note = Some("Expected drop here".to_string());
            let msg = format!(
                "Pitch dropped early on '{}' (mora {}) — expected drop on '{}' (mora {}).",
                user_kana,
                u + 1,
                expected_kana,
                r + 1
            );
            (
                AccentDropDiagnosis::DroppedEarly {
                    user_mora_index: u,
                    user_kana,
                    expected_mora_index: Some(r),
                    expected_kana: Some(expected_kana),
                },
                msg,
            )
        }
        (Some(r), Some(u)) if u > r => {
            let user_kana = morae[u].kana.clone();
            let expected_kana = morae[r].kana.clone();
            morae[r].note = Some("Expected drop here".to_string());
            morae[u].note = Some("Dropped late".to_string());
            let msg = format!(
                "Pitch dropped late on '{}' (mora {}) — expected drop on '{}' (mora {}).",
                user_kana,
                u + 1,
                expected_kana,
                r + 1
            );
            (
                AccentDropDiagnosis::DroppedLate {
                    user_mora_index: u,
                    user_kana,
                    expected_mora_index: r,
                    expected_kana,
                },
                msg,
            )
        }
        (Some(r), Some(_)) => {
            let expected_kana = morae[r].kana.clone();
            let mismatched_count = morae.iter().filter(|m| !m.transition_matched).count();
            if mismatched_count == 0 {
                (
                    AccentDropDiagnosis::MatchedDrop {
                        mora_index: r,
                        kana: expected_kana.clone(),
                    },
                    format!(
                        "Pitch drop matched cleanly on '{}' (mora {}).",
                        expected_kana,
                        r + 1
                    ),
                )
            } else {
                (
                    AccentDropDiagnosis::TransitionMismatch { mismatched_count },
                    format!(
                        "Pitch dropped on '{}' (mora {}), with {mismatched_count} transition mismatch(es).",
                        expected_kana,
                        r + 1
                    ),
                )
            }
        }
        (Some(r), None) => {
            let expected_kana = morae[r].kana.clone();
            morae[r].note = Some("Expected drop here".to_string());
            (
                AccentDropDiagnosis::MissedDrop {
                    expected_mora_index: r,
                    expected_kana: expected_kana.clone(),
                },
                format!(
                    "Missed expected pitch drop on '{}' (mora {}).",
                    expected_kana,
                    r + 1
                ),
            )
        }
        (None, Some(u)) => {
            let user_kana = morae[u].kana.clone();
            morae[u].note = Some("Unexpected drop".to_string());
            (
                AccentDropDiagnosis::UnexpectedDrop {
                    user_mora_index: u,
                    user_kana: user_kana.clone(),
                },
                format!(
                    "Unexpected pitch drop on '{}' (mora {}) — reference stayed level.",
                    user_kana,
                    u + 1
                ),
            )
        }
        (None, None) => {
            let mismatched_count = morae.iter().filter(|m| !m.transition_matched).count();
            if mismatched_count == 0 {
                (
                    AccentDropDiagnosis::MatchedUnaccented,
                    "Pitch contour matched cleanly across all morae.".to_string(),
                )
            } else {
                (
                    AccentDropDiagnosis::TransitionMismatch { mismatched_count },
                    format!(
                        "No accent drop mismatch, but {mismatched_count} mora transition(s) differed from reference."
                    ),
                )
            }
        }
    };

    for m in morae.iter_mut() {
        if !m.transition_matched && m.note.is_none() {
            m.note = Some(format!("Expected {}", m.reference_transition.label()));
        }
    }

    (diagnosis, summary)
}

/// Computes the mean pitch accent error percentage across `logs`, or `None` when empty.
#[cfg(test)]
fn average_pitch_error_percent(logs: &[crate::models::PitchErrorLogEntry]) -> Option<f32> {
    if logs.is_empty() {
        return None;
    }
    let sum: f64 = logs
        .iter()
        .map(|entry| f64::from(entry.pitch_error_percent))
        .sum();
    Some((sum / logs.len() as f64) as f32)
}

/// Combines mora clarity and pitch contour metrics into a weighted score and FSRS rating.
pub fn combine_practice_score(
    mode: PracticeMode,
    mora_accuracy_percent: Option<f32>,
    pitch_error_percent: Option<f32>,
    thresholds: &ScoreThresholds,
) -> Result<CombinedScoreBreakdown> {
    thresholds.validate()?;

    if let Some(mora) = mora_accuracy_percent
        && (!mora.is_finite() || !(0.0..=100.0).contains(&mora))
    {
        bail!("Mora accuracy percentage must be within 0.0..=100.0");
    }
    if let Some(pitch_err) = pitch_error_percent
        && (!pitch_err.is_finite() || !(0.0..=100.0).contains(&pitch_err))
    {
        bail!("Pitch error percentage must be within 0.0..=100.0");
    }

    let pitch_accuracy_percent = pitch_error_percent.map(|err| (100.0 - err).clamp(0.0, 100.0));

    let combined_score_percent = match mode {
        PracticeMode::MoraPurity => mora_accuracy_percent
            .ok_or_else(|| anyhow::anyhow!("Mora accuracy is required for Mora Purity mode"))?,
        PracticeMode::PitchAccent => pitch_accuracy_percent
            .ok_or_else(|| anyhow::anyhow!("Pitch error is required for Pitch Accent mode"))?,
        PracticeMode::CombinedShadowing => {
            let mora = mora_accuracy_percent.ok_or_else(|| {
                anyhow::anyhow!("Mora accuracy is required for Combined Shadowing mode")
            })?;
            let pitch_acc = pitch_accuracy_percent.ok_or_else(|| {
                anyhow::anyhow!("Pitch error is required for Combined Shadowing mode")
            })?;
            (0.5 * mora + 0.5 * pitch_acc).clamp(0.0, 100.0)
        }
    };

    let recommended_rating = thresholds.rate_score(combined_score_percent);
    Ok(CombinedScoreBreakdown {
        mode,
        mora_accuracy_percent,
        pitch_accuracy_percent,
        pitch_error_percent,
        combined_score_percent,
        recommended_rating,
    })
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;
    use crate::models::{FsrsRating, PitchErrorLogEntry};

    #[test]
    fn combine_practice_score_handles_all_three_modes_and_validates_inputs() -> Result<()> {
        let thresholds = ScoreThresholds::default();

        let mora_only = combine_practice_score(
            PracticeMode::MoraPurity,
            Some(82.0),
            None,
            &thresholds,
        )?;
        assert!((mora_only.combined_score_percent - 82.0).abs() < 1e-4);
        assert_eq!(mora_only.recommended_rating, FsrsRating::Good);

        let pitch_only = combine_practice_score(
            PracticeMode::PitchAccent,
            None,
            Some(8.0),
            &thresholds,
        )?;
        assert!((pitch_only.combined_score_percent - 92.0).abs() < 1e-4);
        assert_eq!(pitch_only.pitch_accuracy_percent, Some(92.0));
        assert_eq!(pitch_only.recommended_rating, FsrsRating::Easy);

        let shadowing = combine_practice_score(
            PracticeMode::CombinedShadowing,
            Some(60.0),
            Some(40.0),
            &thresholds,
        )?;
        assert!((shadowing.combined_score_percent - 60.0).abs() < 1e-4);
        assert_eq!(shadowing.recommended_rating, FsrsRating::Hard);

        assert!(
            combine_practice_score(PracticeMode::MoraPurity, None, Some(10.0), &thresholds)
                .is_err()
        );
        assert!(
            combine_practice_score(PracticeMode::PitchAccent, Some(90.0), None, &thresholds)
                .is_err()
        );
        assert!(
            combine_practice_score(PracticeMode::CombinedShadowing, Some(90.0), None, &thresholds)
                .is_err()
        );
        assert!(
            combine_practice_score(PracticeMode::MoraPurity, Some(105.0), None, &thresholds)
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn average_pitch_error_percent_computes_mean_or_none() {
        assert_eq!(average_pitch_error_percent(&[]), None);

        let now = Utc::now();
        let logs = vec![
            PitchErrorLogEntry {
                review_id: 1,
                event_id: None,
                device_id: None,
                card_id: 10,
                deck_name: "Core 2k".to_string(),
                word: "橋".to_string(),
                kana: "はし".to_string(),
                pitch_error_percent: 12.0,
                dtw_distance: 0.72,
                reviewed_at: now,
            },
            PitchErrorLogEntry {
                review_id: 2,
                event_id: None,
                device_id: None,
                card_id: 10,
                deck_name: "Core 2k".to_string(),
                word: "橋".to_string(),
                kana: "はし".to_string(),
                pitch_error_percent: 18.0,
                dtw_distance: 1.08,
                reviewed_at: now,
            },
        ];
        assert_eq!(average_pitch_error_percent(&logs), Some(15.0));
    }

    fn mora_audio_fixture(
        sample_rate: u32,
        segments: &[(&str, u64, f32)],
        amp: f32,
    ) -> (DecodedAudio, Vec<MoraTimeSpan>) {
        let total_samples: usize = segments
            .iter()
            .map(|&(_, ms, _)| (u64::from(sample_rate) * ms / 1000) as usize)
            .sum();
        let mut samples = Vec::with_capacity(total_samples);
        let mut spans = Vec::with_capacity(segments.len());
        let mut phase = 0.0_f64;
        let mut cursor_ms = 0.0_f32;
        let total_frames = (segments.len() * 10).max(1);

        for (idx, &(kana, ms, freq)) in segments.iter().enumerate() {
            let count = (u64::from(sample_rate) * ms / 1000) as usize;
            for _ in 0..count {
                if freq <= 0.0 {
                    samples.push(0.0);
                } else {
                    phase += std::f64::consts::TAU * f64::from(freq) / f64::from(sample_rate);
                    samples.push((phase.sin() as f32) * amp);
                }
            }
            let start_ms = cursor_ms;
            let end_ms = cursor_ms + ms as f32;
            let inset = (ms as f32 * 0.2).min(30.0);
            spans.push(MoraTimeSpan {
                kana: kana.to_string(),
                start_ms,
                end_ms,
                nucleus_start_ms: start_ms + inset,
                nucleus_end_ms: (end_ms - inset).max(start_ms + inset),
                start_frame: idx * 10,
                end_frame: idx * 10 + 9,
                total_frames,
            });
            cursor_ms = end_ms;
        }

        (
            DecodedAudio {
                samples,
                sample_rate,
                channels: 1,
            },
            spans,
        )
    }

    #[test]
    fn mora_aligned_pitch_accepts_calm_vs_expressive_and_penalizes_swapped_accents() -> Result<()> {
        let cfg = PitchExtractionConfig::default();

        // こころ (L-H-L): expressive reference vs calm user.
        let (ref_kokoro, ref_spans) = mora_audio_fixture(
            16_000,
            &[("こ", 200, 175.0), ("こ", 200, 275.0), ("ろ", 200, 175.0)],
            0.5,
        );
        let (calm_kokoro, calm_spans) = mora_audio_fixture(
            16_000,
            &[("こ", 220, 130.0), ("こ", 220, 152.0), ("ろ", 220, 130.0)],
            0.5,
        );
        let matched = score_pitch_with_mora_alignment(
            &ref_kokoro,
            &calm_kokoro,
            &cfg,
            Some(&ref_spans),
            Some(&calm_spans),
        )?;
        assert!(
            matched.accuracy_percent() >= 85.0,
            "calm L-H-L should score >= 85% against expressive L-H-L, got {:.2}%",
            matched.accuracy_percent()
        );
        let mora_pitch = matched.mora_pitch.expect("mora_pitch should be populated");
        assert!((mora_pitch.transition_accuracy_percent - 100.0).abs() < 1e-4);
        assert_eq!(
            mora_pitch.drop_diagnosis,
            AccentDropDiagnosis::MatchedDrop {
                mora_index: 2,
                kana: "ろ".to_string(),
            }
        );

        // Swapped 2-mora accent: はし H-L vs L-H.
        let (hashi_hl, hl_spans) =
            mora_audio_fixture(16_000, &[("は", 220, 230.0), ("し", 220, 150.0)], 0.5);
        let (hashi_lh, lh_spans) =
            mora_audio_fixture(16_000, &[("は", 220, 150.0), ("し", 220, 230.0)], 0.5);
        let swapped = score_pitch_with_mora_alignment(
            &hashi_hl,
            &hashi_lh,
            &cfg,
            Some(&hl_spans),
            Some(&lh_spans),
        )?;
        assert!(
            swapped.pitch_error_percent >= 65.0,
            "swapped H-L vs L-H must be penalized >= 65% error, got {:.2}%",
            swapped.pitch_error_percent
        );
        let swapped_mora = swapped.mora_pitch.expect("swapped mora_pitch should exist");
        assert!((swapped_mora.transition_accuracy_percent - 0.0).abs() < 1e-4);
        Ok(())
    }

    #[test]
    fn mora_aligned_pitch_diagnoses_early_late_missed_unexpected_drops_and_unvoiced_sokuon()
    -> Result<()> {
        let cfg = PitchExtractionConfig::default();

        // Reference みずうみ: L-H-H-L (drops on mora 3 'み').
        let (ref_lhhl, ref_spans) = mora_audio_fixture(
            16_000,
            &[
                ("み", 180, 160.0),
                ("ず", 180, 230.0),
                ("う", 180, 230.0),
                ("み", 180, 160.0),
            ],
            0.5,
        );
        // User drops early on mora 2 'う': L-H-L-L.
        let (user_early, early_spans) = mora_audio_fixture(
            16_000,
            &[
                ("み", 180, 160.0),
                ("ず", 180, 230.0),
                ("う", 180, 160.0),
                ("み", 180, 160.0),
            ],
            0.5,
        );
        let early_eval = score_pitch_with_mora_alignment(
            &ref_lhhl,
            &user_early,
            &cfg,
            Some(&ref_spans),
            Some(&early_spans),
        )?;
        let early_mora = early_eval.mora_pitch.expect("early drop mora_pitch");
        assert_eq!(
            early_mora.drop_diagnosis,
            AccentDropDiagnosis::DroppedEarly {
                user_mora_index: 2,
                user_kana: "う".to_string(),
                expected_mora_index: Some(3),
                expected_kana: Some("み".to_string()),
            }
        );
        assert_eq!(early_mora.morae[2].note.as_deref(), Some("Dropped early"));
        assert!(early_mora.feedback_summary.contains("dropped early on 'う'"));

        // Late drop: user L-H-H-L against reference L-H-L-L (こころ-like 4 mora).
        let late_eval = score_pitch_with_mora_alignment(
            &user_early,
            &ref_lhhl,
            &cfg,
            Some(&early_spans),
            Some(&ref_spans),
        )?;
        let late_mora = late_eval.mora_pitch.expect("late drop mora_pitch");
        assert_eq!(
            late_mora.drop_diagnosis,
            AccentDropDiagnosis::DroppedLate {
                user_mora_index: 3,
                user_kana: "み".to_string(),
                expected_mora_index: 2,
                expected_kana: "う".to_string(),
            }
        );
        assert_eq!(late_mora.morae[3].note.as_deref(), Some("Dropped late"));
        assert!(late_mora.feedback_summary.contains("dropped late on 'み'"));

        // Missed drop & unexpected drop against level L-H-H-H.
        let (level_lhhh, level_spans) = mora_audio_fixture(
            16_000,
            &[
                ("み", 180, 160.0),
                ("ず", 180, 230.0),
                ("う", 180, 230.0),
                ("み", 180, 230.0),
            ],
            0.5,
        );
        let missed_eval = score_pitch_with_mora_alignment(
            &ref_lhhl,
            &level_lhhh,
            &cfg,
            Some(&ref_spans),
            Some(&level_spans),
        )?;
        assert_eq!(
            missed_eval
                .mora_pitch
                .expect("missed drop mora_pitch")
                .drop_diagnosis,
            AccentDropDiagnosis::MissedDrop {
                expected_mora_index: 3,
                expected_kana: "み".to_string(),
            }
        );

        let unexpected_eval = score_pitch_with_mora_alignment(
            &level_lhhh,
            &ref_lhhl,
            &cfg,
            Some(&level_spans),
            Some(&ref_spans),
        )?;
        assert_eq!(
            unexpected_eval
                .mora_pitch
                .expect("unexpected drop mora_pitch")
                .drop_diagnosis,
            AccentDropDiagnosis::UnexpectedDrop {
                user_mora_index: 3,
                user_kana: "み".to_string(),
            }
        );

        // Unvoiced sokuon 'っ' in がっこう (L - unvoiced - H - H).
        let (ref_gakkou, gakkou_ref_spans) = mora_audio_fixture(
            16_000,
            &[
                ("が", 180, 155.0),
                ("っ", 140, 0.0),
                ("こ", 180, 235.0),
                ("う", 180, 235.0),
            ],
            0.5,
        );
        let (user_gakkou, gakkou_user_spans) = mora_audio_fixture(
            16_000,
            &[
                ("が", 190, 130.0),
                ("っ", 150, 0.0),
                ("こ", 190, 165.0),
                ("う", 190, 165.0),
            ],
            0.5,
        );
        let gakkou_eval = score_pitch_with_mora_alignment(
            &ref_gakkou,
            &user_gakkou,
            &cfg,
            Some(&gakkou_ref_spans),
            Some(&gakkou_user_spans),
        )?;
        let gakkou_mora = gakkou_eval.mora_pitch.expect("gakkou mora_pitch");
        assert_eq!(gakkou_mora.morae[1].reference_transition, PitchTransition::Unvoiced);
        assert_eq!(gakkou_mora.morae[1].user_transition, PitchTransition::Unvoiced);
        assert_eq!(gakkou_mora.morae[2].reference_transition, PitchTransition::Start);
        assert_eq!(gakkou_mora.morae[2].user_transition, PitchTransition::Start);
        assert!((gakkou_mora.transition_accuracy_percent - 100.0).abs() < 1e-4);
        assert_eq!(
            gakkou_mora.drop_diagnosis,
            AccentDropDiagnosis::MatchedUnaccented
        );

        Ok(())
    }

    #[test]
    fn onset_octave_glitches_and_unvoiced_devoiced_morae_do_not_trigger_false_errors()
    -> Result<()> {
        let cfg = PitchExtractionConfig::default();

        // Scenario A: 2-frame +14st onset glitch on user contour must not trigger DroppedEarly.
        let make_span = |kana: &str, idx: usize| MoraTimeSpan {
            kana: kana.to_string(),
            start_ms: idx as f32 * 100.0,
            end_ms: (idx + 1) as f32 * 100.0,
            nucleus_start_ms: idx as f32 * 100.0 + 10.0,
            nucleus_end_ms: (idx + 1) as f32 * 100.0 - 10.0,
            start_frame: idx * 5,
            end_frame: idx * 5 + 4,
            total_frames: 20,
        };
        let kokoro_spans = vec![
            make_span("こ", 0),
            make_span("こ", 1),
            make_span("ろ", 2),
        ];
        // Frame centers at 16 kHz, hop 10 ms: idx 0..35 covers 15ms..365ms.
        let mut ref_st = vec![None; 36];
        let mut user_st = vec![None; 36];
        for k in 0..8 {
            ref_st[k] = Some(-2.0);
            user_st[k] = Some(-2.0);
        }
        for k in 8..18 {
            ref_st[k] = Some(2.5);
            user_st[k] = Some(2.5);
        }
        for k in 18..30 {
            ref_st[k] = Some(-2.0);
            user_st[k] = Some(-2.0);
        }
        // Inject 2-frame +14st onset glitch in user mora 0 ('こ') before voiced +2.5st mora 1 ('こ').
        user_st[0] = Some(14.0);
        user_st[1] = Some(14.2);

        let (ref_z, _) = normalize_semitones_zscore(&ref_st, cfg.min_zscore_std_semitones)?;
        let (user_z, _) = normalize_semitones_zscore(&user_st, cfg.min_zscore_std_semitones)?;
        let glitch_eval = evaluate_mora_aligned_pitch(
            &ref_st,
            &ref_z,
            16_000,
            &kokoro_spans,
            &user_st,
            &user_z,
            16_000,
            &kokoro_spans,
            &cfg,
        )?;
        assert_eq!(
            glitch_eval.drop_diagnosis,
            AccentDropDiagnosis::MatchedDrop {
                mora_index: 2,
                kana: "ろ".to_string(),
            }
        );
        assert!((glitch_eval.transition_accuracy_percent - 100.0).abs() < 1e-4);

        // Scenario B: いほんでしたね with unvoiced ほ and devoiced し/た must not emit false jumps.
        let sentence_kana = ["い", "ほ", "ん", "で", "し", "た", "ね"];
        let spans: Vec<MoraTimeSpan> = sentence_kana
            .iter()
            .enumerate()
            .map(|(idx, &k)| make_span(k, idx))
            .collect();

        // 7 morae * 100 ms = 700 ms -> ~70 frames.
        let mut ref_sent = vec![None; 72];
        let mut user_sent = vec![None; 72];
        let fill = |buf: &mut [Option<f32>], start_idx: usize, end_idx: usize, val: f32| {
            for slot in &mut buf[start_idx..end_idx] {
                *slot = Some(val);
            }
        };
        // Mora 0 (い): voiced L in both
        fill(&mut ref_sent, 0, 8, -2.0);
        fill(&mut user_sent, 0, 8, -2.0);
        // Mora 1 (ほ): unvoiced in both
        // Mora 2 (ん): H in both
        fill(&mut ref_sent, 18, 28, 2.5);
        fill(&mut user_sent, 18, 28, 2.5);
        // Mora 3 (で): Drop to L in both
        fill(&mut ref_sent, 28, 38, -1.5);
        fill(&mut user_sent, 28, 38, -1.5);
        // Mora 4 (し): unvoiced in both
        // Mora 5 (た): voiced Flat in ref, devoiced (unvoiced) in user after し
        fill(&mut ref_sent, 48, 58, -1.5);
        // Mora 6 (ね): Flat in both
        fill(&mut ref_sent, 58, 68, -1.5);
        fill(&mut user_sent, 58, 68, -1.5);

        let (ref_sz, _) = normalize_semitones_zscore(&ref_sent, cfg.min_zscore_std_semitones)?;
        let (user_sz, _) = normalize_semitones_zscore(&user_sent, cfg.min_zscore_std_semitones)?;
        let sent_eval = evaluate_mora_aligned_pitch(
            &ref_sent,
            &ref_sz,
            16_000,
            &spans,
            &user_sent,
            &user_sz,
            16_000,
            &spans,
            &cfg,
        )?;
        assert_eq!(sent_eval.morae[1].user_transition, PitchTransition::Unvoiced);
        assert_eq!(sent_eval.morae[2].reference_transition, PitchTransition::Start);
        assert_eq!(sent_eval.morae[2].user_transition, PitchTransition::Start);
        assert!(sent_eval.morae[5].transition_matched);
        assert!(sent_eval.morae[6].transition_matched);
        assert!((sent_eval.transition_accuracy_percent - 100.0).abs() < 1e-4);
        assert_eq!(
            sent_eval.drop_diagnosis,
            AccentDropDiagnosis::MatchedDrop {
                mora_index: 3,
                kana: "で".to_string(),
            }
        );

        Ok(())
    }
}
