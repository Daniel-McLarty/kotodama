// SPDX-License-Identifier: MPL-2.0

use anyhow::{Result, bail};

use crate::dsp::{
    analyze_pitch_contour, f0_frame_center_ms, normalize_semitones_zscore,
    reject_semitone_octave_spikes,
};
use crate::models::{
    AccentDropDiagnosis, CanonicalUtterance, DecodedAudio, MoraPitchAnalysis, MoraPitchComparison,
    MoraTimeSpan, PitchAnalysis, PitchExtractionConfig, PitchLevel, PitchTransition,
};
use crate::mora;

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
    let mut blended_error = ((1.0 - MORA_TRANSITION_BLEND_WEIGHT) * base.pitch_error_percent
        + MORA_TRANSITION_BLEND_WEIGHT * transition_error)
        .clamp(0.0, 100.0);

    if let Some(c) = canonical.filter(|c| c.morae.len() == ref_spans.len()) {
        let mut canon_total = 0_usize;
        let mut canon_match = 0_usize;
        let mut ref_match = 0_usize;
        let mut targets_differ = false;
        for (i, m) in mora_pitch.morae.iter().enumerate() {
            let Some(user_p) = m.user_pitch else {
                continue;
            };
            let canon_p = c.morae[i].pitch_level;
            let ref_p = m.reference_pitch;
            if let Some(rp) = ref_p
                && rp != canon_p
            {
                targets_differ = true;
            }
            canon_total += 1;
            if user_p == canon_p {
                canon_match += 1;
            }
            if ref_p == Some(user_p) {
                ref_match += 1;
            }
        }
        if targets_differ && canon_total > 0 && canon_match > ref_match {
            let canon_err = (100.0 - (canon_match as f32 / canon_total as f32) * 100.0).clamp(0.0, 100.0);
            blended_error = blended_error.min(canon_err);
        }
    }

    base.with_mora_pitch(mora_pitch, blended_error)
}

/// Decodes voiced per-mora z-scored semitones into Tokyo `H`/`L` pitch levels via 2-state Viterbi.
pub fn decode_hl_viterbi(
    mora_z_scores: &[Option<f32>],
    phrase_indices: Option<&[usize]>,
) -> Vec<Option<PitchLevel>> {
    let phrase_normalized;
    let effective_z = if let Some(phrases) = phrase_indices {
        phrase_normalized = normalize_z_scores_per_phrase(mora_z_scores, phrases);
        phrase_normalized.as_slice()
    } else {
        mora_z_scores
    };

    let voiced: Vec<(usize, f32)> = effective_z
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
            for (prev_state, &prev_dp) in dp[k - 1].iter().enumerate() {
                let trans = match (prev_state, curr_state) {
                    (0, 1) => rise_cost,
                    (1, 0) => VITERBI_DOWNSTEP_COST,
                    _ => 0.0,
                };
                let candidate = prev_dp + trans;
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

fn normalize_z_scores_per_phrase(
    mora_z_scores: &[Option<f32>],
    phrase_indices: &[usize],
) -> Vec<Option<f32>> {
    let mut out = mora_z_scores.to_vec();
    let mut start = 0_usize;
    while start < mora_z_scores.len() {
        let phrase_id = phrase_indices.get(start).copied();
        let mut end = start + 1;
        while end < mora_z_scores.len() && phrase_indices.get(end).copied() == phrase_id {
            end += 1;
        }
        let phrase_voiced: Vec<f32> = mora_z_scores[start..end]
            .iter()
            .filter_map(|&z| z.filter(|v| v.is_finite()))
            .collect();
        if phrase_voiced.len() >= 2 {
            let (min_z, max_z) = phrase_voiced
                .iter()
                .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &z| {
                    (lo.min(z), hi.max(z))
                });
            if (max_z - min_z) >= VITERBI_MONOTONE_SPAN_THRESHOLD {
                let mean = phrase_voiced.iter().sum::<f32>() / phrase_voiced.len() as f32;
                let var = phrase_voiced
                    .iter()
                    .map(|&z| (z - mean) * (z - mean))
                    .sum::<f32>()
                    / phrase_voiced.len() as f32;
                let std = var.sqrt().max(0.35);
                for slot in &mut out[start..end] {
                    if let Some(z) = *slot
                        && z.is_finite()
                    {
                        *slot = Some((z - mean) / std);
                    }
                }
            }
        }
        start = end;
    }
    out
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
        false,
    )
}

/// Computes a semitone pitch-contrast prominence score for a verified utterance contour.
pub fn compute_pitch_contrast_semitones(
    mora_pitch: &MoraPitchAnalysis,
    canonical: &CanonicalUtterance,
) -> Option<f32> {
    let morae = &mora_pitch.morae;
    if morae.len() < 2 {
        return None;
    }

    let voiced_values: Vec<f32> = morae
        .iter()
        .filter_map(|m| m.user_median_semitones.filter(|v| v.is_finite()))
        .collect();
    if voiced_values.len() < 2 {
        return None;
    }

    let mut max_downstep: Option<f32> = None;
    for &drop_idx in &canonical.downstep_mora_indices {
        if drop_idx + 1 >= morae.len() {
            continue;
        }
        if let (Some(high_st), Some(low_st)) = (
            morae[drop_idx]
                .user_median_semitones
                .filter(|v| v.is_finite()),
            morae[drop_idx + 1]
                .user_median_semitones
                .filter(|v| v.is_finite()),
        ) {
            let step = (high_st - low_st).max(0.0);
            max_downstep = Some(max_downstep.map_or(step, |cur| cur.max(step)));
        }
    }
    if let Some(step) = max_downstep {
        return Some(step.clamp(0.0, 24.0));
    }

    let mut high_sum = 0.0_f32;
    let mut high_count = 0usize;
    let mut low_sum = 0.0_f32;
    let mut low_count = 0usize;
    for (idx, m) in morae.iter().enumerate() {
        let Some(st) = m.user_median_semitones.filter(|v| v.is_finite()) else {
            continue;
        };
        let level = canonical
            .morae
            .get(idx)
            .map(|c| c.pitch_level)
            .or(m.canonical_pitch)
            .or(m.user_pitch);
        match level {
            Some(PitchLevel::High) => {
                high_sum += st;
                high_count += 1;
            }
            Some(PitchLevel::Low) => {
                low_sum += st;
                low_count += 1;
            }
            None => {}
        }
    }
    if high_count > 0 && low_count > 0 {
        let diff = (high_sum / high_count as f32) - (low_sum / low_count as f32);
        return Some(diff.max(0.0).clamp(0.0, 24.0));
    }

    let (min_st, max_st) = voiced_values
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &v| {
            (lo.min(v), hi.max(v))
        });
    Some((max_st - min_st).max(0.0).clamp(0.0, 24.0))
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
        true,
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
    allow_reference_union: bool,
) -> Result<MoraPitchAnalysis> {
    let len = kana_seq.len();
    let target_hl: Vec<Option<PitchLevel>> = match canonical_morae {
        Some(c_morae) => {
            let canonical_target: Vec<Option<PitchLevel>> = c_morae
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
                .collect();

            if !allow_reference_union {
                canonical_target
            } else {
                let mut union_target = canonical_target.clone();
                let mut start = 0_usize;
                while start < c_morae.len() {
                    let phrase_idx = c_morae[start].accent_phrase_index;
                    let mut end = start + 1;
                    while end < c_morae.len() && c_morae[end].accent_phrase_index == phrase_idx {
                        end += 1;
                    }
                    let mut canon_matches = 0_usize;
                    let mut ref_matches = 0_usize;
                    for i in start..end {
                        if let Some(u) = user_hl[i] {
                            if canonical_target[i] == Some(u) {
                                canon_matches += 1;
                            }
                            if ref_hl[i] == Some(u) {
                                ref_matches += 1;
                            }
                        }
                    }
                    if ref_matches > canon_matches {
                        union_target[start..end].copy_from_slice(&ref_hl[start..end]);
                    }
                    start = end;
                }
                union_target
            }
        }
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
            let (user_kana, expected_kana) = (morae[u].kana.clone(), morae[r].kana.clone());
            morae[u].note = Some("Dropped early".to_string());
            morae[r].note = Some("Expected drop here".to_string());
            let msg = format!(
                "Pitch dropped early on '{user_kana}' (mora {}) — expected drop on '{expected_kana}' (mora {}).",
                u + 1,
                r + 1
            );
            (AccentDropDiagnosis::DroppedEarly {
                user_mora_index: u,
                user_kana,
                expected_mora_index: Some(r),
                expected_kana: Some(expected_kana),
            }, msg)
        }
        (Some(r), Some(u)) if u > r => {
            let (user_kana, expected_kana) = (morae[u].kana.clone(), morae[r].kana.clone());
            morae[r].note = Some("Expected drop here".to_string());
            morae[u].note = Some("Dropped late".to_string());
            let msg = format!(
                "Pitch dropped late on '{user_kana}' (mora {}) — expected drop on '{expected_kana}' (mora {}).",
                u + 1,
                r + 1
            );
            (AccentDropDiagnosis::DroppedLate {
                user_mora_index: u,
                user_kana,
                expected_mora_index: r,
                expected_kana,
            }, msg)
        }
        (Some(r), Some(_)) => {
            let expected_kana = morae[r].kana.clone();
            let mismatched_count = morae.iter().filter(|m| !m.transition_matched).count();
            if mismatched_count == 0 {
                let msg = format!("Pitch drop matched cleanly on '{expected_kana}' (mora {}).", r + 1);
                (AccentDropDiagnosis::MatchedDrop { mora_index: r, kana: expected_kana }, msg)
            } else {
                let msg = format!("Pitch dropped on '{expected_kana}' (mora {}), with {mismatched_count} H/L mismatch(es).", r + 1);
                (AccentDropDiagnosis::TransitionMismatch { mismatched_count }, msg)
            }
        }
        (Some(r), None) => {
            let expected_kana = morae[r].kana.clone();
            morae[r].note = Some("Expected drop here".to_string());
            let msg = format!("Missed expected pitch drop on '{expected_kana}' (mora {}).", r + 1);
            (AccentDropDiagnosis::MissedDrop { expected_mora_index: r, expected_kana }, msg)
        }
        (None, Some(u)) => {
            let user_kana = morae[u].kana.clone();
            morae[u].note = Some("Unexpected drop".to_string());
            let msg = format!("Unexpected pitch drop on '{user_kana}' (mora {}) — expected flat pitch.", u + 1);
            (AccentDropDiagnosis::UnexpectedDrop { user_mora_index: u, user_kana }, msg)
        }
        (None, None) => {
            let mismatched_count = morae.iter().filter(|m| !m.transition_matched).count();
            if mismatched_count == 0 {
                (AccentDropDiagnosis::MatchedUnaccented, "Pitch contour matched cleanly across all morae.".to_string())
            } else {
                (
                    AccentDropDiagnosis::TransitionMismatch { mismatched_count },
                    format!("No accent drop mismatch, but {mismatched_count} mora H/L state(s) differed."),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::g2p;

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

    fn eval_canonical_audio(
        segments: &[(&str, u64, f32)],
        canonical: &CanonicalUtterance,
        cfg: &PitchExtractionConfig,
    ) -> Result<MoraPitchAnalysis> {
        let (audio, spans) = mora_audio_fixture(16_000, segments, 0.5);
        let f0 = crate::dsp::extract_f0_contour(&audio, cfg)?;
        let (st, _) = crate::dsp::normalize_to_semitones(&f0)?;
        let (z, _) = normalize_semitones_zscore(&st, cfg.min_zscore_std_semitones)?;
        evaluate_canonical_pitch_alignment(&st, &z, 16_000, &spans, canonical, cfg)
    }

    fn eval_aligned_pair(
        ref_seg: &[(&str, u64, f32)],
        usr_seg: &[(&str, u64, f32)],
        cfg: &PitchExtractionConfig,
    ) -> Result<(PitchAnalysis, MoraPitchAnalysis)> {
        let (ref_audio, ref_spans) = mora_audio_fixture(16_000, ref_seg, 0.5);
        let (usr_audio, usr_spans) = mora_audio_fixture(16_000, usr_seg, 0.5);
        let eval = score_pitch_with_mora_alignment(
            &ref_audio,
            &usr_audio,
            cfg,
            Some(&ref_spans),
            Some(&usr_spans),
        )?;
        let mora = eval.mora_pitch.clone().expect("mora_pitch");
        Ok((eval, mora))
    }

    #[test]
    fn viterbi_hl_decodes_heiban_atamadaka_nakadaka_multi_phrase_and_monotone() -> Result<()> {
        use PitchLevel::{High as H, Low as L};
        assert_eq!(
            decode_hl_viterbi(&[Some(-1.2), Some(0.9), Some(0.8), Some(0.7)], None),
            vec![Some(L), Some(H), Some(H), Some(H)]
        );
        assert_eq!(
            decode_hl_viterbi(&[Some(1.3), Some(-0.7), Some(-0.8), Some(-0.9)], None),
            vec![Some(H), Some(L), Some(L), Some(L)]
        );
        assert_eq!(
            decode_hl_viterbi(&[Some(-1.0), Some(1.1), Some(-1.0)], None),
            vec![Some(L), Some(H), Some(L)]
        );
        // Unvoiced mora skipped cleanly without breaking H->L downstep.
        assert_eq!(
            decode_hl_viterbi(&[Some(-1.0), Some(1.1), None, Some(-1.0)], None),
            vec![Some(L), Some(H), None, Some(L)]
        );
        // Multi-phrase allows re-rise on phrase boundary (phrase 0: H-L, phrase 1: L-H-H).
        assert_eq!(
            decode_hl_viterbi(
                &[Some(1.1), Some(-1.0), Some(-1.0), Some(1.0), Some(0.9)],
                Some(&[0, 0, 1, 1, 1]),
            ),
            vec![Some(H), Some(L), Some(L), Some(H), Some(H)]
        );
        // Monotone guard prevents spurious drops on flat contours.
        let monotone = decode_hl_viterbi(&[Some(0.1), Some(-0.1), Some(0.05), Some(-0.15)], None);
        assert!(monotone.iter().all(|&p| p == Some(L)));

        // Canonical alignment against jpreprocess '橋' (L-H) vs swapped H-L audio.
        let hashi_canonical = g2p::analyze_japanese_text("橋")?;
        let cfg = PitchExtractionConfig::default();
        let good_eval =
            eval_canonical_audio(&[("は", 200, 150.0), ("し", 200, 230.0)], &hashi_canonical, &cfg)?;
        assert!((good_eval.transition_accuracy_percent - 100.0).abs() < 1e-4);
        assert_eq!(good_eval.drop_diagnosis, AccentDropDiagnosis::MatchedUnaccented);

        let bad_eval =
            eval_canonical_audio(&[("は", 200, 230.0), ("し", 200, 150.0)], &hashi_canonical, &cfg)?;
        assert!((bad_eval.transition_accuracy_percent - 0.0).abs() < 1e-4);
        assert!(matches!(bad_eval.drop_diagnosis, AccentDropDiagnosis::UnexpectedDrop { .. }));
        Ok(())
    }

    #[test]
    fn mora_aligned_pitch_accepts_calm_vs_expressive_and_penalizes_swapped_accents() -> Result<()> {
        let cfg = PitchExtractionConfig::default();
        let (matched, mora_pitch) = eval_aligned_pair(
            &[("こ", 200, 175.0), ("こ", 200, 275.0), ("ろ", 200, 175.0)],
            &[("こ", 220, 130.0), ("こ", 220, 152.0), ("ろ", 220, 130.0)],
            &cfg,
        )?;
        assert!(matched.accuracy_percent() >= 85.0);
        assert!((mora_pitch.transition_accuracy_percent - 100.0).abs() < 1e-4);
        assert_eq!(
            mora_pitch.drop_diagnosis,
            AccentDropDiagnosis::MatchedDrop { mora_index: 2, kana: "ろ".to_string() }
        );

        let (swapped, swapped_mora) = eval_aligned_pair(
            &[("は", 220, 230.0), ("し", 220, 150.0)],
            &[("は", 220, 150.0), ("し", 220, 230.0)],
            &cfg,
        )?;
        assert!(swapped.pitch_error_percent >= 65.0);
        assert!((swapped_mora.transition_accuracy_percent - 0.0).abs() < 1e-4);
        Ok(())
    }

    #[test]
    fn mora_aligned_pitch_diagnoses_early_late_missed_unexpected_drops_and_unvoiced_sokuon()
    -> Result<()> {
        let cfg = PitchExtractionConfig::default();
        let lhhl = &[("み", 180, 160.0), ("ず", 180, 230.0), ("う", 180, 230.0), ("み", 180, 160.0)];
        let early = &[("み", 180, 160.0), ("ず", 180, 230.0), ("う", 180, 160.0), ("み", 180, 160.0)];
        let level = &[("み", 180, 160.0), ("ず", 180, 230.0), ("う", 180, 230.0), ("み", 180, 230.0)];

        assert_eq!(
            eval_aligned_pair(lhhl, early, &cfg)?.1.drop_diagnosis,
            AccentDropDiagnosis::DroppedEarly {
                user_mora_index: 2,
                user_kana: "う".to_string(),
                expected_mora_index: Some(3),
                expected_kana: Some("み".to_string()),
            }
        );
        assert_eq!(
            eval_aligned_pair(early, lhhl, &cfg)?.1.drop_diagnosis,
            AccentDropDiagnosis::DroppedLate {
                user_mora_index: 3,
                user_kana: "み".to_string(),
                expected_mora_index: 2,
                expected_kana: "う".to_string(),
            }
        );
        assert_eq!(
            eval_aligned_pair(lhhl, level, &cfg)?.1.drop_diagnosis,
            AccentDropDiagnosis::MissedDrop {
                expected_mora_index: 3,
                expected_kana: "み".to_string(),
            }
        );
        assert_eq!(
            eval_aligned_pair(level, lhhl, &cfg)?.1.drop_diagnosis,
            AccentDropDiagnosis::UnexpectedDrop {
                user_mora_index: 3,
                user_kana: "み".to_string(),
            }
        );

        let (_, gakkou_mora) = eval_aligned_pair(
            &[("が", 180, 155.0), ("っ", 140, 0.0), ("こ", 180, 235.0), ("う", 180, 235.0)],
            &[("が", 190, 130.0), ("っ", 150, 0.0), ("こ", 190, 165.0), ("う", 190, 165.0)],
            &cfg,
        )?;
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
        let fill = |buf: &mut [Option<f32>], s: usize, e: usize, v: f32| {
            buf[s..e].fill(Some(v));
        };
        let kokoro_spans = vec![make_span("こ", 0), make_span("こ", 1), make_span("ろ", 2)];
        let (mut ref_st, mut user_st) = (vec![None; 36], vec![None; 36]);
        for buf in [&mut ref_st, &mut user_st] {
            fill(buf, 0, 8, -2.0);
            fill(buf, 8, 18, 2.5);
            fill(buf, 18, 30, -2.0);
        }
        user_st[0] = Some(14.0);
        user_st[1] = Some(14.2);

        let (ref_z, _) = normalize_semitones_zscore(&ref_st, cfg.min_zscore_std_semitones)?;
        let (user_z, _) = normalize_semitones_zscore(&user_st, cfg.min_zscore_std_semitones)?;
        let glitch_eval = evaluate_mora_aligned_pitch(
            &ref_st, &ref_z, 16_000, &kokoro_spans, &user_st, &user_z, 16_000, &kokoro_spans, &cfg,
        )?;
        assert_eq!(
            glitch_eval.drop_diagnosis,
            AccentDropDiagnosis::MatchedDrop { mora_index: 2, kana: "ろ".to_string() }
        );
        assert!((glitch_eval.transition_accuracy_percent - 100.0).abs() < 1e-4);

        let spans: Vec<MoraTimeSpan> = ["い", "ほ", "ん", "で", "し", "た", "ね"]
            .iter()
            .enumerate()
            .map(|(idx, &k)| make_span(k, idx))
            .collect();
        let (mut ref_sent, mut user_sent) = (vec![None; 72], vec![None; 72]);
        for &(s, e, v) in &[(0, 8, -2.0), (18, 28, 2.5), (28, 38, -1.5), (58, 68, -1.5)] {
            fill(&mut ref_sent, s, e, v);
            fill(&mut user_sent, s, e, v);
        }
        fill(&mut ref_sent, 48, 58, -1.5);

        let (ref_sz, _) = normalize_semitones_zscore(&ref_sent, cfg.min_zscore_std_semitones)?;
        let (user_sz, _) = normalize_semitones_zscore(&user_sent, cfg.min_zscore_std_semitones)?;
        let sent_eval = evaluate_mora_aligned_pitch(
            &ref_sent, &ref_sz, 16_000, &spans, &user_sent, &user_sz, 16_000, &spans, &cfg,
        )?;
        assert_eq!(sent_eval.morae[1].user_transition, PitchTransition::Unvoiced);
        assert_eq!(sent_eval.morae[2].user_transition, PitchTransition::Start);
        assert!(sent_eval.morae[5].transition_matched && sent_eval.morae[6].transition_matched);
        assert!((sent_eval.transition_accuracy_percent - 100.0).abs() < 1e-4);
        assert_eq!(
            sent_eval.drop_diagnosis,
            AccentDropDiagnosis::MatchedDrop { mora_index: 3, kana: "で".to_string() }
        );
        Ok(())
    }

    #[test]
    fn dual_target_union_accepts_either_canonical_or_divergent_reference_pitch() -> Result<()> {
        let cfg = PitchExtractionConfig::default();
        // Canonical 橋 is LH, while a divergent reference clip uses HL.
        let hashi_canonical = g2p::analyze_japanese_text("橋")?;
        let (ref_hl_audio, ref_spans) =
            mora_audio_fixture(16_000, &[("は", 220, 230.0), ("し", 220, 150.0)], 0.5);

        // User matches canonical LH -> union accepts canonical pitch despite divergent reference.
        let (user_lh_audio, user_spans) =
            mora_audio_fixture(16_000, &[("は", 220, 150.0), ("し", 220, 230.0)], 0.5);
        let match_canon = score_pitch_with_canonical_mora_alignment(
            &ref_hl_audio,
            &user_lh_audio,
            &cfg,
            Some(&ref_spans),
            Some(&user_spans),
            Some(&hashi_canonical),
        )?;
        assert!(
            (match_canon
                .mora_pitch
                .as_ref()
                .expect("mora_pitch")
                .transition_accuracy_percent
                - 100.0)
                .abs()
                < 1e-4
        );
        assert!(match_canon.pitch_error_percent < 5.0);

        // User matches reference HL -> union accepts reference realization.
        let (user_hl_audio, _) =
            mora_audio_fixture(16_000, &[("は", 220, 230.0), ("し", 220, 150.0)], 0.5);
        let match_ref = score_pitch_with_canonical_mora_alignment(
            &ref_hl_audio,
            &user_hl_audio,
            &cfg,
            Some(&ref_spans),
            Some(&user_spans),
            Some(&hashi_canonical),
        )?;
        assert!(
            (match_ref
                .mora_pitch
                .as_ref()
                .expect("mora_pitch")
                .transition_accuracy_percent
                - 100.0)
                .abs()
                < 1e-4
        );
        assert!(match_ref.pitch_error_percent < 15.0);

        // User matches neither (e.g., flat monotone on a 3-mora word with HL vs LH ref) -> fails.
        let ame_canonical = g2p::analyze_japanese_text("あたま")?; // LHH
        let (ref_hll_audio, ref_3_spans) = mora_audio_fixture(
            16_000,
            &[("あ", 200, 230.0), ("た", 200, 150.0), ("ま", 200, 150.0)],
            0.5,
        );
        let (user_flat_audio, user_3_spans) = mora_audio_fixture(
            16_000,
            &[("あ", 200, 165.0), ("た", 200, 165.0), ("ま", 200, 165.0)],
            0.5,
        );
        let match_neither = score_pitch_with_canonical_mora_alignment(
            &ref_hll_audio,
            &user_flat_audio,
            &cfg,
            Some(&ref_3_spans),
            Some(&user_3_spans),
            Some(&ame_canonical),
        )?;
        assert!(
            match_neither
                .mora_pitch
                .as_ref()
                .expect("mora_pitch")
                .transition_accuracy_percent
                < 70.0
        );
        Ok(())
    }

    #[test]
    fn phrase_scoped_viterbi_tolerates_natural_sentence_downdrift() {
        // Phrase 0: LHH (+0.6, +1.8, +1.8)
        // Phrase 1: LHL (-0.4, +0.9, -0.4)
        // Phrase 2: LHH (-1.8, -0.3, -0.3) -> globally negative even on High morae due to downdrift!
        let z_scores = vec![
            Some(0.6),
            Some(1.8),
            Some(1.8),
            Some(-0.4),
            Some(0.9),
            Some(-0.4),
            Some(-1.8),
            Some(-0.3),
            Some(-0.3),
        ];
        let phrases = vec![0, 0, 0, 1, 1, 1, 2, 2, 2];
        let decoded = decode_hl_viterbi(&z_scores, Some(&phrases));
        assert_eq!(
            decoded,
            vec![
                Some(PitchLevel::Low),
                Some(PitchLevel::High),
                Some(PitchLevel::High),
                Some(PitchLevel::Low),
                Some(PitchLevel::High),
                Some(PitchLevel::Low),
                Some(PitchLevel::Low),
                Some(PitchLevel::High),
                Some(PitchLevel::High),
            ]
        );
    }

    #[test]
    fn pitch_contrast_semitones_distinguishes_prominent_from_subtle_contours() -> Result<()> {
        let cfg = PitchExtractionConfig::default();

        // Accented Nakadaka ('心' = LHL, drop after mora 2): clear drop vs. subtle drop.
        let kokoro = g2p::analyze_japanese_text("心")?;
        assert!(!kokoro.downstep_mora_indices.is_empty());
        let prominent = eval_canonical_audio(
            &[("こ", 200, 150.0), ("こ", 200, 260.0), ("ろ", 200, 145.0)],
            &kokoro,
            &cfg,
        )?;
        let subtle = eval_canonical_audio(
            &[("こ", 200, 160.0), ("こ", 200, 185.0), ("ろ", 200, 160.0)],
            &kokoro,
            &cfg,
        )?;
        let c_prominent =
            compute_pitch_contrast_semitones(&prominent, &kokoro).expect("prominent contrast");
        let c_subtle = compute_pitch_contrast_semitones(&subtle, &kokoro).expect("subtle contrast");
        assert!(
            c_prominent > 8.0 && c_subtle < 3.5 && c_prominent > c_subtle + 5.0,
            "expected prominent contrast ({c_prominent}) >> subtle ({c_subtle})"
        );

        // Unaccented Heiban: L -> H rise contrast across high vs. low morae.
        let sakura = g2p::analyze_japanese_text("桜")?;
        let sakura_eval = eval_canonical_audio(
            &[("さ", 200, 150.0), ("く", 200, 220.0), ("ら", 200, 220.0)],
            &sakura,
            &cfg,
        )?;
        let c_sakura =
            compute_pitch_contrast_semitones(&sakura_eval, &sakura).expect("heiban rise contrast");
        assert!(c_sakura > 4.0, "expected clear rise contrast, got {c_sakura}");

        // Fewer than 2 voiced morae -> None.
        let mut single_voiced = sakura_eval.clone();
        single_voiced.morae[1].user_median_semitones = None;
        single_voiced.morae[2].user_median_semitones = None;
        assert!(compute_pitch_contrast_semitones(&single_voiced, &sakura).is_none());
        Ok(())
    }
}
