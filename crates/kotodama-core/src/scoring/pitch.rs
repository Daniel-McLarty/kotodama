// SPDX-License-Identifier: MPL-2.0

use anyhow::{Result, bail};

use crate::audio::dsp::{
    analyze_pitch_contour, f0_frame_center_ms, normalize_semitones_zscore,
    reject_semitone_octave_spikes,
};
use crate::models::{
    AccentDropDiagnosis, CanonicalUtterance, CombinedScoreBreakdown, DecodedAudio,
    MoraPitchAnalysis, MoraPitchComparison, MoraTimeSpan, PitchAnalysis, PitchExtractionConfig,
    PitchLevel, PitchTransition, PracticeMode, ScoreThresholds,
};
use crate::scoring::mora;

const MORA_TRANSITION_BLEND_WEIGHT: f32 = 0.30;
const VITERBI_HIGH_MU: f32 = 0.85;
const VITERBI_LOW_MU: f32 = -0.85;
const VITERBI_SIGMA: f32 = 0.65;
const VITERBI_MONOTONE_SPAN_THRESHOLD: f32 = 0.65;
const VITERBI_INITIAL_RISE_COST: f32 = 0.10;
const VITERBI_MID_PHRASE_RERISE_COST: f32 = 1.20;
const VITERBI_DOWNSTEP_COST: f32 = 0.35;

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
    score_pitch_with_canonical_mora_alignment(
        reference,
        user,
        config,
        reference_spans,
        user_spans,
        None,
    )
}

/// Evaluates pitch contour against reference audio and canonical `jpreprocess` `H`/`L` targets via 2-state Viterbi.
pub fn score_pitch_with_canonical_mora_alignment(
    reference: &DecodedAudio,
    user: &DecodedAudio,
    config: &PitchExtractionConfig,
    reference_spans: Option<&[MoraTimeSpan]>,
    user_spans: Option<&[MoraTimeSpan]>,
    canonical: Option<&CanonicalUtterance>,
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

    let mora_pitch = evaluate_mora_aligned_pitch_with_canonical(
        &base.reference_semitones,
        &ref_z,
        reference.sample_rate,
        ref_spans,
        &base.user_semitones,
        &user_z,
        user.sample_rate,
        usr_spans,
        config,
        canonical,
    )?;

    let has_comparable_morae = mora_pitch.morae.iter().any(|m| {
        m.user_pitch.is_some() && (m.canonical_pitch.is_some() || m.reference_pitch.is_some())
    });

    if !has_comparable_morae {
        let base_error = base.pitch_error_percent;
        return base.with_mora_pitch(mora_pitch, base_error);
    }

    let transition_error = (100.0 - mora_pitch.transition_accuracy_percent).clamp(0.0, 100.0);
    let blended_error = ((1.0 - MORA_TRANSITION_BLEND_WEIGHT) * base.pitch_error_percent
        + MORA_TRANSITION_BLEND_WEIGHT * transition_error)
        .clamp(0.0, 100.0);

    base.with_mora_pitch(mora_pitch, blended_error)
}

/// Decodes voiced per-mora z-scored semitones into Tokyo `H`/`L` pitch levels via 2-state Viterbi.
pub fn decode_hl_viterbi(
    mora_z_scores: &[Option<f32>],
    phrase_indices: Option<&[usize]>,
) -> Vec<Option<PitchLevel>> {
    let voiced: Vec<(usize, f32)> = mora_z_scores
        .iter()
        .enumerate()
        .filter_map(|(idx, &z_opt)| z_opt.filter(|z| z.is_finite()).map(|z| (idx, z)))
        .collect();

    let mut decoded = vec![None; mora_z_scores.len()];
    if voiced.is_empty() {
        return decoded;
    }

    let (min_z, max_z) = voiced.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &(_, z)| {
        (lo.min(z), hi.max(z))
    });
    if voiced.len() == 1 || (max_z - min_z) < VITERBI_MONOTONE_SPAN_THRESHOLD {
        for &(idx, _) in &voiced {
            decoded[idx] = Some(PitchLevel::Low);
        }
        return decoded;
    }

    let emit_cost = |z: f32, state: usize| -> f32 {
        let mu = if state == 1 {
            VITERBI_HIGH_MU
        } else {
            VITERBI_LOW_MU
        };
        let norm = (z - mu) / VITERBI_SIGMA;
        0.5 * norm * norm
    };

    let n = voiced.len();
    let mut dp = vec![[0.0_f32; 2]; n];
    let mut back = vec![[0_usize; 2]; n];
    dp[0][0] = emit_cost(voiced[0].1, 0);
    dp[0][1] = emit_cost(voiced[0].1, 1);

    for k in 1..n {
        let prev_orig_idx = voiced[k - 1].0;
        let curr_orig_idx = voiced[k].0;
        let phrase_boundary = phrase_indices.is_some_and(|phrases| {
            phrases.get(prev_orig_idx) != phrases.get(curr_orig_idx)
        });
        let rise_cost = if k == 1 || phrase_boundary {
            VITERBI_INITIAL_RISE_COST
        } else {
            VITERBI_MID_PHRASE_RERISE_COST
        };

        for curr_state in 0..2 {
            let mut best_cost = f32::INFINITY;
            let mut best_prev = 0_usize;
            for prev_state in 0..2 {
                let trans = match (prev_state, curr_state) {
                    (0, 1) => rise_cost,
                    (1, 0) => VITERBI_DOWNSTEP_COST,
                    _ => 0.0,
                };
                let candidate = dp[k - 1][prev_state] + trans;
                if candidate < best_cost {
                    best_cost = candidate;
                    best_prev = prev_state;
                }
            }
            dp[k][curr_state] = best_cost + emit_cost(voiced[k].1, curr_state);
            back[k][curr_state] = best_prev;
        }
    }

    let mut state = usize::from(dp[n - 1][1] < dp[n - 1][0]);
    for k in (0..n).rev() {
        let orig_idx = voiced[k].0;
        decoded[orig_idx] = Some(if state == 1 {
            PitchLevel::High
        } else {
            PitchLevel::Low
        });
        if k > 0 {
            state = back[k][state];
        }
    }
    decoded
}

/// Evaluates a single audio contour's Viterbi `H`/`L` pitch states directly against a [`CanonicalUtterance`].
pub fn evaluate_canonical_pitch_alignment(
    audio_semitones: &[Option<f32>],
    audio_z: &[Option<f32>],
    sample_rate: u32,
    spans: &[MoraTimeSpan],
    canonical: &CanonicalUtterance,
    config: &PitchExtractionConfig,
) -> Result<MoraPitchAnalysis> {
    if spans.is_empty() || canonical.morae.is_empty() {
        bail!("Canonical pitch alignment requires non-empty mora spans and canonical morae");
    }
    if spans.len() != canonical.morae.len() {
        bail!(
            "Audio mora span count ({}) does not match canonical mora count ({})",
            spans.len(),
            canonical.morae.len()
        );
    }

    let cleaned_st = reject_semitone_octave_spikes(audio_semitones);
    let cleaned_z: Vec<Option<f32>> = audio_z
        .iter()
        .zip(cleaned_st.iter())
        .map(|(&z, &st)| st.and(z))
        .collect();

    let mut med_st = Vec::with_capacity(spans.len());
    let mut med_z = Vec::with_capacity(spans.len());
    for span in spans {
        med_st.push(project_span_median(&cleaned_st, sample_rate, span, config));
        med_z.push(project_span_median(&cleaned_z, sample_rate, span, config));
    }

    let phrase_indices: Vec<usize> = canonical
        .morae
        .iter()
        .map(|m| m.accent_phrase_index)
        .collect();
    let user_hl = decode_hl_viterbi(&med_z, Some(&phrase_indices));
    let target_hl: Vec<Option<PitchLevel>> = canonical
        .morae
        .iter()
        .zip(user_hl.iter())
        .map(|(m, &u)| u.map(|_| m.pitch_level))
        .collect();
    let kana_seq: Vec<String> = spans.iter().map(|s| s.kana.clone()).collect();

    build_mora_pitch_analysis(
        &kana_seq,
        &med_st,
        &med_z,
        &target_hl,
        Some(&canonical.morae),
        &med_st,
        &med_z,
        &user_hl,
    )
}

/// Compares per-mora median pitch levels and Viterbi `H`/`L` states between reference and user `F0` contours.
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
    evaluate_mora_aligned_pitch_with_canonical(
        reference_semitones,
        reference_z,
        reference_sample_rate,
        reference_spans,
        user_semitones,
        user_z,
        user_sample_rate,
        user_spans,
        config,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn evaluate_mora_aligned_pitch_with_canonical(
    reference_semitones: &[Option<f32>],
    reference_z: &[Option<f32>],
    reference_sample_rate: u32,
    reference_spans: &[MoraTimeSpan],
    user_semitones: &[Option<f32>],
    user_z: &[Option<f32>],
    user_sample_rate: u32,
    user_spans: &[MoraTimeSpan],
    config: &PitchExtractionConfig,
    canonical: Option<&CanonicalUtterance>,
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

    let mut ref_med_st = Vec::with_capacity(reference_spans.len());
    let mut ref_med_z = Vec::with_capacity(reference_spans.len());
    let mut user_med_st = Vec::with_capacity(user_spans.len());
    let mut user_med_z = Vec::with_capacity(user_spans.len());

    for (ref_span, user_span) in reference_spans.iter().zip(user_spans.iter()) {
        ref_med_st.push(project_span_median(
            &cleaned_ref_st,
            reference_sample_rate,
            ref_span,
            config,
        ));
        ref_med_z.push(project_span_median(
            &cleaned_ref_z,
            reference_sample_rate,
            ref_span,
            config,
        ));
        user_med_st.push(project_span_median(
            &cleaned_user_st,
            user_sample_rate,
            user_span,
            config,
        ));
        user_med_z.push(project_span_median(
            &cleaned_user_z,
            user_sample_rate,
            user_span,
            config,
        ));
    }

    let canonical_morae = canonical
        .filter(|c| c.morae.len() == reference_spans.len())
        .map(|c| c.morae.as_slice());
    let phrase_indices: Option<Vec<usize>> =
        canonical_morae.map(|morae| morae.iter().map(|m| m.accent_phrase_index).collect());
    let ref_hl = decode_hl_viterbi(&ref_med_z, phrase_indices.as_deref());
    let user_hl = decode_hl_viterbi(&user_med_z, phrase_indices.as_deref());
    let kana_seq: Vec<String> = reference_spans.iter().map(|s| s.kana.clone()).collect();

    build_mora_pitch_analysis(
        &kana_seq,
        &ref_med_st,
        &ref_med_z,
        &ref_hl,
        canonical_morae,
        &user_med_st,
        &user_med_z,
        &user_hl,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_mora_pitch_analysis(
    kana_seq: &[String],
    ref_med_st: &[Option<f32>],
    ref_med_z: &[Option<f32>],
    ref_hl: &[Option<PitchLevel>],
    canonical_morae: Option<&[crate::models::CanonicalMora]>,
    user_med_st: &[Option<f32>],
    user_med_z: &[Option<f32>],
    user_hl: &[Option<PitchLevel>],
) -> Result<MoraPitchAnalysis> {
    let len = kana_seq.len();
    let target_hl: Vec<Option<PitchLevel>> = match canonical_morae {
        Some(c_morae) => c_morae
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let ref_unvoiced = ref_hl[i].is_none();
                if ref_unvoiced && mora::is_acceptable_pitch_devoicing(kana_seq, i) {
                    None
                } else {
                    Some(m.pitch_level)
                }
            })
            .collect(),
        None => ref_hl.to_vec(),
    };

    let mut morae = Vec::with_capacity(len);
    let mut neutral_flags = Vec::with_capacity(len);
    let mut prev_target_hl: Option<PitchLevel> = None;
    let mut prev_user_hl: Option<PitchLevel> = None;
    let mut comparable_total = 0_usize;
    let mut comparable_matched = 0_usize;

    for i in 0..len {
        let target_level = target_hl[i];
        let user_level = user_hl[i];
        let ref_transition = transition_from_hl(target_level, &mut prev_target_hl);
        let user_transition = transition_from_hl(user_level, &mut prev_user_hl);

        let is_both_unvoiced = target_level.is_none() && user_level.is_none();
        let is_devoiced_unvoiced = ((user_level.is_none() && target_level.is_some())
            || (target_level.is_none() && user_level.is_some()))
            && mora::is_acceptable_pitch_devoicing(kana_seq, i);
        let is_neutral = is_both_unvoiced || is_devoiced_unvoiced;

        let level_matched = if is_neutral {
            true
        } else {
            match (target_level, user_level) {
                (Some(t), Some(u)) => t == u,
                _ => false,
            }
        };

        if !is_neutral {
            comparable_total += 1;
            if level_matched {
                comparable_matched += 1;
            }
        }
        neutral_flags.push(is_neutral);

        morae.push(MoraPitchComparison {
            mora_index: i,
            kana: kana_seq[i].clone(),
            reference_median_z: ref_med_z[i],
            user_median_z: user_med_z[i],
            reference_median_semitones: ref_med_st[i],
            user_median_semitones: user_med_st[i],
            reference_transition: ref_transition,
            user_transition,
            canonical_pitch: canonical_morae.map(|c| c[i].pitch_level),
            reference_pitch: ref_hl[i],
            user_pitch: user_level,
            transition_matched: level_matched,
            note: None,
        });
    }

    let transition_accuracy_percent = if comparable_total == 0 {
        100.0
    } else {
        (comparable_matched as f32 / comparable_total as f32) * 100.0
    };

    let (drop_diagnosis, feedback_summary) =
        diagnose_hl_downsteps(&mut morae, &target_hl, user_hl, &neutral_flags);

    Ok(MoraPitchAnalysis {
        morae,
        transition_accuracy_percent,
        drop_diagnosis,
        feedback_summary,
    })
}

fn transition_from_hl(
    current: Option<PitchLevel>,
    prev_adjacent: &mut Option<PitchLevel>,
) -> PitchTransition {
    let Some(curr) = current else {
        *prev_adjacent = None;
        return PitchTransition::Unvoiced;
    };
    let transition = match *prev_adjacent {
        None => PitchTransition::Start,
        Some(prev) => match (prev, curr) {
            (PitchLevel::Low, PitchLevel::High) => PitchTransition::Rise,
            (PitchLevel::High, PitchLevel::Low) => PitchTransition::Drop,
            (PitchLevel::Low, PitchLevel::Low) | (PitchLevel::High, PitchLevel::High) => {
                PitchTransition::Flat
            }
        },
    };
    *prev_adjacent = Some(curr);
    transition
}

fn find_first_downstep(levels: &[Option<PitchLevel>], neutral_flags: &[bool]) -> Option<usize> {
    let mut prev_voiced: Option<PitchLevel> = None;
    for (idx, (&lvl_opt, &neutral)) in levels.iter().zip(neutral_flags.iter()).enumerate() {
        if neutral {
            continue;
        }
        if let Some(lvl) = lvl_opt {
            if prev_voiced == Some(PitchLevel::High) && lvl == PitchLevel::Low {
                return Some(idx);
            }
            prev_voiced = Some(lvl);
        }
    }
    None
}

fn diagnose_hl_downsteps(
    morae: &mut [MoraPitchComparison],
    target_hl: &[Option<PitchLevel>],
    user_hl: &[Option<PitchLevel>],
    neutral_flags: &[bool],
) -> (AccentDropDiagnosis, String) {
    let ref_drop = find_first_downstep(target_hl, neutral_flags);
    let user_drop = find_first_downstep(user_hl, neutral_flags);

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
                        "Pitch dropped on '{}' (mora {}), with {mismatched_count} H/L mismatch(es).",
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
                    "Unexpected pitch drop on '{}' (mora {}) — expected flat pitch.",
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
                        "No accent drop mismatch, but {mismatched_count} mora H/L state(s) differed."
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
    use crate::scoring::g2p;

    #[test]
    fn combine_practice_score_handles_all_three_modes_and_validates_inputs() -> Result<()> {
        let thresholds = ScoreThresholds::default();
        let mora_only = combine_practice_score(PracticeMode::MoraPurity, Some(82.0), None, &thresholds)?;
        assert_eq!(mora_only.recommended_rating, FsrsRating::Good);
        let pitch_only = combine_practice_score(PracticeMode::PitchAccent, None, Some(8.0), &thresholds)?;
        assert_eq!(pitch_only.recommended_rating, FsrsRating::Easy);
        let shadowing = combine_practice_score(PracticeMode::CombinedShadowing, Some(60.0), Some(40.0), &thresholds)?;
        assert_eq!(shadowing.recommended_rating, FsrsRating::Hard);
        assert!(combine_practice_score(PracticeMode::MoraPurity, None, Some(10.0), &thresholds).is_err());
        assert!(combine_practice_score(PracticeMode::PitchAccent, Some(90.0), None, &thresholds).is_err());
        assert!(combine_practice_score(PracticeMode::MoraPurity, Some(105.0), None, &thresholds).is_err());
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
        (DecodedAudio { samples, sample_rate, channels: 1 }, spans)
    }

    #[test]
    fn viterbi_hl_decodes_heiban_atamadaka_nakadaka_multi_phrase_and_monotone() -> Result<()> {
        let heiban = decode_hl_viterbi(&[Some(-1.2), Some(0.9), Some(0.8), Some(0.7)], None);
        assert_eq!(
            heiban,
            vec![
                Some(PitchLevel::Low),
                Some(PitchLevel::High),
                Some(PitchLevel::High),
                Some(PitchLevel::High),
            ]
        );

        let atamadaka = decode_hl_viterbi(&[Some(1.3), Some(-0.7), Some(-0.8), Some(-0.9)], None);
        assert_eq!(
            atamadaka,
            vec![
                Some(PitchLevel::High),
                Some(PitchLevel::Low),
                Some(PitchLevel::Low),
                Some(PitchLevel::Low),
            ]
        );

        let nakadaka = decode_hl_viterbi(&[Some(-1.0), Some(1.1), Some(-1.0)], None);
        assert_eq!(
            nakadaka,
            vec![
                Some(PitchLevel::Low),
                Some(PitchLevel::High),
                Some(PitchLevel::Low),
            ]
        );

        // Unvoiced mora skipped cleanly without breaking H->L downstep.
        let with_unvoiced = decode_hl_viterbi(&[Some(-1.0), Some(1.1), None, Some(-1.0)], None);
        assert_eq!(
            with_unvoiced,
            vec![
                Some(PitchLevel::Low),
                Some(PitchLevel::High),
                None,
                Some(PitchLevel::Low),
            ]
        );

        // Multi-phrase allows re-rise on phrase boundary (phrase 0: H-L, phrase 1: L-H-H).
        let multi_phrase = decode_hl_viterbi(
            &[Some(1.1), Some(-1.0), Some(-1.0), Some(1.0), Some(0.9)],
            Some(&[0, 0, 1, 1, 1]),
        );
        assert_eq!(
            multi_phrase,
            vec![
                Some(PitchLevel::High),
                Some(PitchLevel::Low),
                Some(PitchLevel::Low),
                Some(PitchLevel::High),
                Some(PitchLevel::High),
            ]
        );

        // Monotone guard prevents spurious drops on flat contours.
        let monotone = decode_hl_viterbi(&[Some(0.1), Some(-0.1), Some(0.05), Some(-0.15)], None);
        assert!(monotone.iter().all(|&p| p == Some(PitchLevel::Low)));

        // Canonical alignment against jpreprocess '橋' (L-H) vs swapped H-L audio.
        let hashi_canonical = g2p::analyze_japanese_text("橋")?;
        let cfg = PitchExtractionConfig::default();
        let (good_audio, good_spans) =
            mora_audio_fixture(16_000, &[("は", 200, 150.0), ("し", 200, 230.0)], 0.5);
        let good_f0 = crate::audio::dsp::extract_f0_contour(&good_audio, &cfg)?;
        let (good_st, _) = crate::audio::dsp::normalize_to_semitones(&good_f0)?;
        let (good_z, _) = normalize_semitones_zscore(&good_st, cfg.min_zscore_std_semitones)?;
        let good_eval = evaluate_canonical_pitch_alignment(
            &good_st,
            &good_z,
            16_000,
            &good_spans,
            &hashi_canonical,
            &cfg,
        )?;
        assert!((good_eval.transition_accuracy_percent - 100.0).abs() < 1e-4);
        assert_eq!(good_eval.drop_diagnosis, AccentDropDiagnosis::MatchedUnaccented);

        let (bad_audio, bad_spans) =
            mora_audio_fixture(16_000, &[("は", 200, 230.0), ("し", 200, 150.0)], 0.5);
        let bad_f0 = crate::audio::dsp::extract_f0_contour(&bad_audio, &cfg)?;
        let (bad_st, _) = crate::audio::dsp::normalize_to_semitones(&bad_f0)?;
        let (bad_z, _) = normalize_semitones_zscore(&bad_st, cfg.min_zscore_std_semitones)?;
        let bad_eval = evaluate_canonical_pitch_alignment(
            &bad_st,
            &bad_z,
            16_000,
            &bad_spans,
            &hashi_canonical,
            &cfg,
        )?;
        assert!((bad_eval.transition_accuracy_percent - 0.0).abs() < 1e-4);
        assert!(matches!(
            bad_eval.drop_diagnosis,
            AccentDropDiagnosis::UnexpectedDrop { .. }
        ));
        Ok(())
    }

    #[test]
    fn mora_aligned_pitch_accepts_calm_vs_expressive_and_penalizes_swapped_accents() -> Result<()> {
        let cfg = PitchExtractionConfig::default();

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
        assert!(matched.accuracy_percent() >= 85.0);
        let mora_pitch = matched.mora_pitch.expect("mora_pitch");
        assert!((mora_pitch.transition_accuracy_percent - 100.0).abs() < 1e-4);
        assert_eq!(
            mora_pitch.drop_diagnosis,
            AccentDropDiagnosis::MatchedDrop {
                mora_index: 2,
                kana: "ろ".to_string(),
            }
        );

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
        assert!(swapped.pitch_error_percent >= 65.0);
        let swapped_mora = swapped.mora_pitch.expect("swapped mora_pitch");
        assert!((swapped_mora.transition_accuracy_percent - 0.0).abs() < 1e-4);
        Ok(())
    }

    #[test]
    fn mora_aligned_pitch_diagnoses_early_late_missed_unexpected_drops_and_unvoiced_sokuon()
    -> Result<()> {
        let cfg = PitchExtractionConfig::default();

        let (ref_lhhl, ref_spans) = mora_audio_fixture(
            16_000,
            &[("み", 180, 160.0), ("ず", 180, 230.0), ("う", 180, 230.0), ("み", 180, 160.0)],
            0.5,
        );
        let (user_early, early_spans) = mora_audio_fixture(
            16_000,
            &[("み", 180, 160.0), ("ず", 180, 230.0), ("う", 180, 160.0), ("み", 180, 160.0)],
            0.5,
        );
        let early_eval = score_pitch_with_mora_alignment(
            &ref_lhhl,
            &user_early,
            &cfg,
            Some(&ref_spans),
            Some(&early_spans),
        )?;
        let early_mora = early_eval.mora_pitch.expect("early");
        assert_eq!(
            early_mora.drop_diagnosis,
            AccentDropDiagnosis::DroppedEarly {
                user_mora_index: 2,
                user_kana: "う".to_string(),
                expected_mora_index: Some(3),
                expected_kana: Some("み".to_string()),
            }
        );

        let late_eval = score_pitch_with_mora_alignment(
            &user_early,
            &ref_lhhl,
            &cfg,
            Some(&early_spans),
            Some(&ref_spans),
        )?;
        assert_eq!(
            late_eval.mora_pitch.expect("late").drop_diagnosis,
            AccentDropDiagnosis::DroppedLate {
                user_mora_index: 3,
                user_kana: "み".to_string(),
                expected_mora_index: 2,
                expected_kana: "う".to_string(),
            }
        );

        let (level_lhhh, level_spans) = mora_audio_fixture(
            16_000,
            &[("み", 180, 160.0), ("ず", 180, 230.0), ("う", 180, 230.0), ("み", 180, 230.0)],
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
            missed_eval.mora_pitch.expect("missed").drop_diagnosis,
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
            unexpected_eval.mora_pitch.expect("unexpected").drop_diagnosis,
            AccentDropDiagnosis::UnexpectedDrop {
                user_mora_index: 3,
                user_kana: "み".to_string(),
            }
        );

        let (ref_gakkou, gakkou_ref_spans) = mora_audio_fixture(
            16_000,
            &[("が", 180, 155.0), ("っ", 140, 0.0), ("こ", 180, 235.0), ("う", 180, 235.0)],
            0.5,
        );
        let (user_gakkou, gakkou_user_spans) = mora_audio_fixture(
            16_000,
            &[("が", 190, 130.0), ("っ", 150, 0.0), ("こ", 190, 165.0), ("う", 190, 165.0)],
            0.5,
        );
        let gakkou_eval = score_pitch_with_mora_alignment(
            &ref_gakkou,
            &user_gakkou,
            &cfg,
            Some(&gakkou_ref_spans),
            Some(&gakkou_user_spans),
        )?;
        let gakkou_mora = gakkou_eval.mora_pitch.expect("gakkou");
        assert_eq!(gakkou_mora.morae[1].user_transition, PitchTransition::Unvoiced);
        assert_eq!(gakkou_mora.morae[2].user_transition, PitchTransition::Start);
        assert!((gakkou_mora.transition_accuracy_percent - 100.0).abs() < 1e-4);
        assert_eq!(gakkou_mora.drop_diagnosis, AccentDropDiagnosis::MatchedUnaccented);
        Ok(())
    }

    #[test]
    fn onset_octave_glitches_and_unvoiced_devoiced_morae_do_not_trigger_false_errors() -> Result<()> {
        let cfg = PitchExtractionConfig::default();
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
        let kokoro_spans = vec![make_span("こ", 0), make_span("こ", 1), make_span("ろ", 2)];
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

        let sentence_kana = ["い", "ほ", "ん", "で", "し", "た", "ね"];
        let spans: Vec<MoraTimeSpan> = sentence_kana
            .iter()
            .enumerate()
            .map(|(idx, &k)| make_span(k, idx))
            .collect();
        let mut ref_sent = vec![None; 72];
        let mut user_sent = vec![None; 72];
        let fill = |buf: &mut [Option<f32>], s: usize, e: usize, v: f32| {
            for slot in &mut buf[s..e] {
                *slot = Some(v);
            }
        };
        fill(&mut ref_sent, 0, 8, -2.0);
        fill(&mut user_sent, 0, 8, -2.0);
        fill(&mut ref_sent, 18, 28, 2.5);
        fill(&mut user_sent, 18, 28, 2.5);
        fill(&mut ref_sent, 28, 38, -1.5);
        fill(&mut user_sent, 28, 38, -1.5);
        fill(&mut ref_sent, 48, 58, -1.5);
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
