// SPDX-License-Identifier: MPL-2.0

use std::collections::HashMap;

use anyhow::{Result, bail};
use chrono::{DateTime, Utc};

use super::kana::{is_ga_row, is_non_speech_symbol, phonemes_to_kana};
use super::{MoraPlan, TargetPhonemeUnit, normalize_mora_attempt};
use crate::models::{CtcLogitsMatrix, DecodedAudio, MoraAttempt, MoraEvaluation, MoraTimeSpan};

const NEG_INF_LP: f32 = -60.0;
const MIN_MORA_LLR: f32 = -0.5;
const MIN_UTTERANCE_EXPLANATION_RATIO: f32 = 0.30;
const MAX_CONFLICTING_DEVOICED_VOWEL_PROB: f32 = 0.40;
const MIN_LONG_VOWEL_DURATION_RATIO: f32 = 1.60;
const MIN_FALLBACK_LONG_VOWEL_FRAMES: f32 = 6.0;
const MAX_SHORT_VOWEL_OVERLENGTH_RATIO: f32 = 1.85;
const MIN_GEMINATE_DURATION_RATIO: f32 = 0.55;
const MIN_FALLBACK_GEMINATE_FRAMES: f32 = 2.0;
const MAX_GEMINATE_CLOSURE_RMS_RATIO: f32 = 0.35;

#[derive(Clone)]
struct ForwardUnit<'a> {
    canonical_symbol: &'a str,
    allowed_ids: Vec<usize>,
    allow_skip_blank: bool,
}

impl<'a> ForwardUnit<'a> {
    fn from_target(unit: &'a TargetPhonemeUnit) -> Self {
        Self {
            canonical_symbol: unit.canonical_symbol.as_str(),
            allowed_ids: unit.allowed_ids.clone(),
            allow_skip_blank: unit.is_long_vowel_unit,
        }
    }
}

pub(super) fn validate_ctc_matrix(matrix: &CtcLogitsMatrix) -> Result<()> {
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
    let expected = matrix
        .frames
        .checked_mul(matrix.vocab_size)
        .ok_or_else(|| anyhow::anyhow!("CTC logits dimensions overflowed usize"))?;
    if matrix.logits.len() != expected {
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
pub(super) fn score_ctc_logits_with_plan(
    card_id: i64,
    matrix: &CtcLogitsMatrix,
    token_index: &HashMap<&str, usize>,
    units: &[TargetPhonemeUnit],
    mora_plans: &[MoraPlan],
    recorded_at: DateTime<Utc>,
    scorer_name: &str,
    timing: Option<(f32, f32)>,
    raw_audio: Option<&DecodedAudio>,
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

    let all_speech_ids: Vec<usize> = matrix
        .vocab
        .iter()
        .enumerate()
        .filter(|&(id, sym)| id != matrix.blank_id && !is_non_speech_symbol(sym))
        .map(|(id, _)| id)
        .collect();

    let canon_fwd: Vec<ForwardUnit<'_>> = units.iter().map(ForwardUnit::from_target).collect();
    let ll_canon = ctc_forward_log_prob(
        matrix.frames,
        matrix.vocab_size,
        matrix.blank_id,
        &log_probs,
        &canon_fwd,
    );
    let ll_blank = blank_only_log_prob(matrix.frames, matrix.vocab_size, matrix.blank_id, &log_probs);
    let greedy_fwd: Vec<ForwardUnit<'_>> = recognized_phonemes
        .iter()
        .filter_map(|sym| {
            token_index.get(sym.as_str()).map(|&id| ForwardUnit {
                canonical_symbol: sym.as_str(),
                allowed_ids: vec![id],
                allow_skip_blank: false,
            })
        })
        .collect();
    let ll_free = ctc_forward_log_prob(
        matrix.frames,
        matrix.vocab_size,
        matrix.blank_id,
        &log_probs,
        &greedy_fwd,
    );
    let speech_gain = (ll_free - ll_blank).max(0.0);
    let utt_explanation_ratio = if speech_gain > 1e-3 {
        (ll_canon - ll_blank) / speech_gain
    } else {
        0.0
    };

    let mut mora_llr = Vec::with_capacity(mora_plans.len());
    let mut mora_devoiced_used = vec![false; mora_plans.len()];
    let mut mora_llr_pass = Vec::with_capacity(mora_plans.len());

    for (mora_idx, plan) in mora_plans.iter().enumerate() {
        let (llr, devoiced_elision) = compute_mora_llr(
            plan,
            units,
            &unit_spans,
            &canon_fwd,
            ll_canon,
            matrix,
            &log_probs,
            &probs,
            token_index,
            &all_speech_ids,
        );
        let passed = llr >= MIN_MORA_LLR && !plan.unit_range.is_empty();
        if passed {
            if devoiced_elision {
                mora_devoiced_used[mora_idx] = true;
            } else if let Some(v_offset) = units[plan.unit_range.clone()]
                .iter()
                .position(|u| u.is_vowel && u.is_devoicable_vowel)
                && span_dominant_symbol_in(
                    unit_spans[plan.unit_range.start + v_offset],
                    matrix,
                    &probs,
                    &["I", "U"],
                )
            {
                mora_devoiced_used[mora_idx] = true;
            }
        }
        mora_llr.push(llr);
        mora_llr_pass.push(passed);
    }

    let (preliminary_pass, timing_failure_notes) = evaluate_timing_constraints(
        matrix,
        &probs,
        units,
        mora_plans,
        &unit_spans,
        &mora_spans,
        &mora_llr_pass,
        raw_audio,
    );

    let mut final_pass = preliminary_pass.clone();
    if utt_explanation_ratio < MIN_UTTERANCE_EXPLANATION_RATIO {
        let passed_total = preliminary_pass.iter().filter(|&&p| p).count();
        for (idx, passed) in final_pass.iter_mut().enumerate() {
            if *passed {
                let left = idx > 0 && preliminary_pass[idx - 1];
                let right = idx + 1 < preliminary_pass.len() && preliminary_pass[idx + 1];
                if (!left && !right) || (passed_total * 2 < mora_plans.len() && passed_total <= 2)
                {
                    *passed = false;
                }
            }
        }
    }

    let mut accepted_allophone_notes = Vec::new();
    let mut attempts = Vec::with_capacity(mora_plans.len());
    let mut correct_count = 0_usize;

    for (mora_idx, plan) in mora_plans.iter().enumerate() {
        let passed = final_pass[mora_idx];
        let raw_conf = 1.0 / (1.0 + (-mora_llr[mora_idx] / 4.0).exp());

        let (heard_kana, confidence) = if passed {
            record_allophone_notes(
                plan,
                mora_devoiced_used[mora_idx],
                units,
                &unit_spans,
                matrix,
                &probs,
                &mut accepted_allophone_notes,
            );
            let conf = if mora_devoiced_used[mora_idx] {
                raw_conf.clamp(0.60, 0.98)
            } else {
                raw_conf.clamp(0.55, 0.99)
            };
            (Some(plan.kana.clone()), conf)
        } else {
            let inferred = timing_failure_notes[mora_idx]
                .as_ref()
                .and_then(|note| (note != "short").then(|| note.clone()))
                .or_else(|| {
                    infer_competing_kana_for_mora(
                        &plan.kana,
                        &unit_spans[plan.unit_range.clone()],
                        matrix,
                        &probs,
                    )
                });
            let conf = if utt_explanation_ratio < MIN_UTTERANCE_EXPLANATION_RATIO {
                (raw_conf * 0.25).clamp(0.0, 0.25)
            } else {
                raw_conf.clamp(0.0, 0.49)
            };
            (inferred, conf)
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

    Ok(MoraEvaluation {
        attempts,
        mora_accuracy_percent: (correct_count as f32 / mora_plans.len() as f32) * 100.0,
        scorer_name: scorer_name.to_string(),
        accepted_allophone_notes,
        recognized_phonemes,
        mora_spans,
    })
}

fn record_allophone_notes(
    plan: &MoraPlan,
    devoiced_used: bool,
    units: &[TargetPhonemeUnit],
    unit_spans: &[(usize, usize)],
    matrix: &CtcLogitsMatrix,
    probs: &[f32],
    notes: &mut Vec<String>,
) {
    if devoiced_used {
        notes.push(format!("Accepted devoiced '{}' in voiceless context", plan.kana));
    }
    if is_ga_row(&plan.kana) {
        notes.push(format!("Accepted standard [g]/[ŋ] realization for '{}'", plan.kana));
    }
    if units[plan.unit_range.clone()].iter().any(|u| u.is_assimilated_n) {
        let span = unit_spans[plan.unit_range.start];
        if span_dominant_symbol_in(span, matrix, probs, &["m", "n"]) {
            notes.push("Accepted assimilated syllabic nasal for 'ん'".to_string());
        } else {
            notes.push("Accepted standard syllabic nasal realization for 'ん'".to_string());
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn evaluate_timing_constraints(
    matrix: &CtcLogitsMatrix,
    probs: &[f32],
    units: &[TargetPhonemeUnit],
    mora_plans: &[MoraPlan],
    unit_spans: &[(usize, usize)],
    mora_spans: &[MoraTimeSpan],
    mora_llr_pass: &[bool],
    raw_audio: Option<&DecodedAudio>,
) -> (Vec<bool>, Vec<Option<String>>) {
    let unit_active_frames: Vec<usize> = units
        .iter()
        .zip(unit_spans.iter())
        .map(|(u, &span)| count_unit_active_frames(u, span, matrix.vocab_size, probs))
        .collect();
    let baseline_vowel_frames =
        median_regular_vowel_frames(units, mora_plans, mora_llr_pass, &unit_active_frames);
    let regular_vowel_count = count_regular_passed_vowels(units, mora_plans, mora_llr_pass);
    let baseline_mora_frames =
        median_regular_mora_frames(mora_plans, mora_llr_pass, &unit_active_frames);
    let speech_ac_rms = raw_audio.and_then(|audio| {
        median_regular_speech_ac_rms(audio, mora_plans, mora_spans, mora_llr_pass)
    });

    let mut passed = mora_llr_pass.to_vec();
    let mut notes: Vec<Option<String>> = vec![None; mora_plans.len()];

    for (mora_idx, plan) in mora_plans.iter().enumerate() {
        if !passed[mora_idx] {
            continue;
        }
        if plan.is_long_vowel_continuation {
            let curr_frames: usize = plan.unit_range.clone().map(|i| unit_active_frames[i]).sum();
            let prev_frames = plan
                .unit_range
                .start
                .checked_sub(1)
                .filter(|&i| units[i].is_vowel)
                .map_or(0, |i| unit_active_frames[i]);
            let combined = (prev_frames + curr_frames) as f32;
            let ok = match baseline_vowel_frames {
                Some(base) if base > 0.0 => combined >= base * MIN_LONG_VOWEL_DURATION_RATIO,
                _ => combined >= MIN_FALLBACK_LONG_VOWEL_FRAMES,
            };
            if !ok {
                passed[mora_idx] = false;
                notes[mora_idx] = Some("short".to_string());
            }
            continue;
        }
        if plan.is_geminate {
            let cl_frames: usize = plan.unit_range.clone().map(|i| unit_active_frames[i]).sum();
            let duration_ok = match baseline_mora_frames {
                Some(base) if base > 0.0 => cl_frames as f32 >= base * MIN_GEMINATE_DURATION_RATIO,
                _ => cl_frames as f32 >= MIN_FALLBACK_GEMINATE_FRAMES,
            };
            let rms_ok = match (raw_audio, speech_ac_rms) {
                (Some(audio), Some(ref_rms))
                    if plan.next_onset_is_stop_or_affricate && ref_rms > 0.015 =>
                {
                    let span = &mora_spans[mora_idx];
                    let pad = ((span.end_ms - span.start_ms) * 0.1).min(8.0);
                    segment_ac_rms(
                        audio,
                        (span.start_ms + pad).min(span.end_ms),
                        (span.end_ms - pad).max(span.start_ms),
                    )
                    .is_none_or(|r| (r / ref_rms) <= MAX_GEMINATE_CLOSURE_RMS_RATIO)
                }
                _ => true,
            };
            if !duration_ok || !rms_ok {
                passed[mora_idx] = false;
                notes[mora_idx] = Some("short".to_string());
            }
            continue;
        }

        let next_is_long = mora_plans
            .get(mora_idx + 1)
            .is_some_and(|next| next.is_long_vowel_continuation);
        if !next_is_long
            && mora_idx + 1 < mora_plans.len()
            && regular_vowel_count >= 3
            && let Some(base) = baseline_vowel_frames
            && base >= 2.0
            && let Some(v_offset) = units[plan.unit_range.clone()]
                .iter()
                .position(|u| u.is_vowel && !u.is_devoicable_vowel)
        {
            let v_frames = unit_active_frames[plan.unit_range.start + v_offset] as f32;
            if v_frames >= base * MAX_SHORT_VOWEL_OVERLENGTH_RATIO {
                passed[mora_idx] = false;
                notes[mora_idx] = Some(format!("{}ー", plan.kana));
            }
        }
    }

    (passed, notes)
}

fn blank_only_log_prob(frames: usize, vocab_size: usize, blank_id: usize, log_probs: &[f32]) -> f32 {
    (0..frames)
        .map(|t| log_probs[t * vocab_size + blank_id].max(NEG_INF_LP))
        .sum()
}

fn log_add_exp(a: f32, b: f32) -> f32 {
    if !a.is_finite() {
        return b;
    }
    if !b.is_finite() {
        return a;
    }
    let (hi, lo) = if a >= b { (a, b) } else { (b, a) };
    let diff = lo - hi;
    if diff < -30.0 {
        hi
    } else {
        hi + (1.0_f64 + f64::from(diff).exp()).ln() as f32
    }
}

fn ctc_forward_log_prob(
    frames: usize,
    vocab_size: usize,
    blank_id: usize,
    log_probs: &[f32],
    units: &[ForwardUnit<'_>],
) -> f32 {
    if frames == 0 {
        return f32::NEG_INFINITY;
    }
    if units.is_empty() {
        return blank_only_log_prob(frames, vocab_size, blank_id, log_probs);
    }

    let num_states = 2 * units.len() + 1;
    let mut prev = vec![f32::NEG_INFINITY; num_states];
    let mut curr = vec![f32::NEG_INFINITY; num_states];

    let unit_emit = |row: &[f32], unit: &ForwardUnit<'_>| -> f32 {
        let vals: Vec<f32> = unit.allowed_ids.iter().map(|&id| row[id]).collect();
        log_sum_exp_slice(&vals)
    };

    let row0 = &log_probs[0..vocab_size];
    prev[0] = row0[blank_id].max(NEG_INF_LP);
    prev[1] = unit_emit(row0, &units[0]);

    for t in 1..frames {
        let row = &log_probs[t * vocab_size..(t + 1) * vocab_size];
        let blank_lp = row[blank_id].max(NEG_INF_LP);
        for s in 0..num_states {
            let mut acc = prev[s];
            if s >= 1 {
                acc = log_add_exp(acc, prev[s - 1]);
            }
            if s >= 2 && s % 2 == 1 {
                let k = (s - 1) / 2;
                let can_skip = units[k].allow_skip_blank
                    || (units[k].canonical_symbol != units[k - 1].canonical_symbol
                        && units[k - 1].allowed_ids.iter().all(|id| !units[k].allowed_ids.contains(id)));
                if can_skip {
                    acc = log_add_exp(acc, prev[s - 2]);
                }
            }
            let emit = if s % 2 == 0 {
                blank_lp
            } else {
                unit_emit(row, &units[(s - 1) / 2])
            };
            curr[s] = if acc.is_finite() { acc + emit } else { f32::NEG_INFINITY };
        }
        std::mem::swap(&mut prev, &mut curr);
    }

    log_add_exp(prev[num_states - 1], prev[num_states - 2])
}

#[allow(clippy::too_many_arguments)]
fn compute_mora_llr(
    plan: &MoraPlan,
    units: &[TargetPhonemeUnit],
    unit_spans: &[(usize, usize)],
    canon_fwd: &[ForwardUnit<'_>],
    ll_canon: f32,
    matrix: &CtcLogitsMatrix,
    log_probs: &[f32],
    probs: &[f32],
    token_index: &HashMap<&str, usize>,
    all_speech_ids: &[usize],
) -> (f32, bool) {
    let mut best_sub_ll = f32::NEG_INFINITY;
    for u_idx in plan.unit_range.clone() {
        let competing_ids: Vec<usize> = all_speech_ids
            .iter()
            .copied()
            .filter(|id| !units[u_idx].allowed_ids.contains(id))
            .collect();
        if competing_ids.is_empty() {
            continue;
        }
        let mut sub_fwd = canon_fwd.to_vec();
        sub_fwd[u_idx] = ForwardUnit {
            canonical_symbol: "__WILD__",
            allowed_ids: competing_ids,
            allow_skip_blank: false,
        };
        best_sub_ll = best_sub_ll.max(ctc_forward_log_prob(
            matrix.frames,
            matrix.vocab_size,
            matrix.blank_id,
            log_probs,
            &sub_fwd,
        ));
    }

    let llr_sub = if best_sub_ll.is_finite() {
        ll_canon - best_sub_ll
    } else {
        0.0
    };
    let base_llr = if plan.is_long_vowel_continuation {
        llr_sub
    } else {
        let mut del_fwd = Vec::with_capacity(canon_fwd.len());
        del_fwd.extend_from_slice(&canon_fwd[..plan.unit_range.start]);
        del_fwd.extend_from_slice(&canon_fwd[plan.unit_range.end..]);
        let ll_del = ctc_forward_log_prob(
            matrix.frames,
            matrix.vocab_size,
            matrix.blank_id,
            log_probs,
            &del_fwd,
        );
        llr_sub.min(ll_canon - ll_del)
    };

    if base_llr >= MIN_MORA_LLR {
        return (base_llr, false);
    }

    if plan.is_devoicing_env && plan.unit_range.len() >= 2 {
        let vowel_idx = plan.unit_range.end - 1;
        let onset_idx = plan.unit_range.start;
        if units[vowel_idx].is_devoicable_vowel {
            let mut devoiced_fwd = Vec::with_capacity(canon_fwd.len().saturating_sub(1));
            devoiced_fwd.extend_from_slice(&canon_fwd[..vowel_idx]);
            devoiced_fwd.extend_from_slice(&canon_fwd[vowel_idx + 1..]);
            let ll_devoiced = ctc_forward_log_prob(
                matrix.frames,
                matrix.vocab_size,
                matrix.blank_id,
                log_probs,
                &devoiced_fwd,
            );
            if ll_devoiced > ll_canon {
                let competing_ids: Vec<usize> = all_speech_ids
                    .iter()
                    .copied()
                    .filter(|id| !units[onset_idx].allowed_ids.contains(id))
                    .collect();
                let mut sub_onset = devoiced_fwd;
                sub_onset[onset_idx] = ForwardUnit {
                    canonical_symbol: "__WILD__",
                    allowed_ids: competing_ids,
                    allow_skip_blank: false,
                };
                let ll_sub_onset = ctc_forward_log_prob(
                    matrix.frames,
                    matrix.vocab_size,
                    matrix.blank_id,
                    log_probs,
                    &sub_onset,
                );
                let mut del_mora = Vec::with_capacity(canon_fwd.len());
                del_mora.extend_from_slice(&canon_fwd[..plan.unit_range.start]);
                del_mora.extend_from_slice(&canon_fwd[plan.unit_range.end..]);
                let ll_del_mora = ctc_forward_log_prob(
                    matrix.frames,
                    matrix.vocab_size,
                    matrix.blank_id,
                    log_probs,
                    &del_mora,
                );
                let devoiced_llr = (ll_devoiced - ll_sub_onset).min(ll_devoiced - ll_del_mora);
                let sf = unit_spans[onset_idx].0;
                let ef = (unit_spans[vowel_idx].1.max(unit_spans[onset_idx].1) + 2)
                    .min(matrix.frames.saturating_sub(1));
                let conflicting_v = max_conflicting_vowel_prob(
                    sf,
                    ef,
                    &units[vowel_idx].allowed_ids,
                    matrix.vocab_size,
                    probs,
                    token_index,
                );
                if devoiced_llr >= MIN_MORA_LLR && conflicting_v < MAX_CONFLICTING_DEVOICED_VOWEL_PROB
                {
                    return (devoiced_llr, true);
                }
            }
        }
    }

    (base_llr, false)
}

fn max_conflicting_vowel_prob(
    start_frame: usize,
    end_frame: usize,
    allowed_vowel_ids: &[usize],
    vocab_size: usize,
    probs: &[f32],
    token_index: &HashMap<&str, usize>,
) -> f32 {
    let mut max_prob = 0.0_f32;
    for sym in ["a", "i", "u", "e", "o", "I", "U"] {
        let Some(&id) = token_index.get(sym) else { continue };
        if allowed_vowel_ids.contains(&id) {
            continue;
        }
        for t in start_frame..=end_frame {
            max_prob = max_prob.max(probs[t * vocab_size + id]);
        }
    }
    max_prob
}

fn span_dominant_symbol_in(
    span: (usize, usize),
    matrix: &CtcLogitsMatrix,
    probs: &[f32],
    candidates: &[&str],
) -> bool {
    let end = span.1.min(matrix.frames.saturating_sub(1));
    for t in span.0..=end {
        let row = &probs[t * matrix.vocab_size..(t + 1) * matrix.vocab_size];
        let (best_id, best_prob) = argmax_prob(row, matrix.blank_id);
        if best_id != matrix.blank_id
            && best_prob >= 0.25
            && candidates.contains(&matrix.vocab[best_id].as_str())
        {
            return true;
        }
    }
    false
}

fn count_unit_active_frames(
    unit: &TargetPhonemeUnit,
    span: (usize, usize),
    vocab_size: usize,
    probs: &[f32],
) -> usize {
    (span.0..=span.1)
        .filter(|&t| {
            let row = &probs[t * vocab_size..(t + 1) * vocab_size];
            unit.allowed_ids.iter().map(|&id| row[id]).sum::<f32>() >= 0.15
        })
        .count()
}

fn median_usize(values: &mut [usize]) -> Option<f32> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable();
    let mid = values.len() / 2;
    Some(if values.len().is_multiple_of(2) {
        0.5 * (values[mid - 1] as f32 + values[mid] as f32)
    } else {
        values[mid] as f32
    })
}

fn median_regular_vowel_frames(
    units: &[TargetPhonemeUnit],
    mora_plans: &[MoraPlan],
    mora_passed: &[bool],
    unit_active_frames: &[usize],
) -> Option<f32> {
    for require_non_devoicable in [true, false] {
        let mut vals = Vec::new();
        for (idx, plan) in mora_plans.iter().enumerate() {
            let next_is_long = mora_plans.get(idx + 1).is_some_and(|n| n.is_long_vowel_continuation);
            if !mora_passed[idx] || plan.is_long_vowel_continuation || plan.is_geminate || next_is_long {
                continue;
            }
            for u_idx in plan.unit_range.clone() {
                let u = &units[u_idx];
                if u.is_vowel
                    && (!require_non_devoicable || !u.is_devoicable_vowel)
                    && unit_active_frames[u_idx] > 0
                {
                    vals.push(unit_active_frames[u_idx]);
                }
            }
        }
        if !vals.is_empty() {
            return median_usize(&mut vals);
        }
    }
    None
}

fn count_regular_passed_vowels(
    units: &[TargetPhonemeUnit],
    mora_plans: &[MoraPlan],
    mora_passed: &[bool],
) -> usize {
    mora_plans
        .iter()
        .enumerate()
        .filter(|&(idx, plan)| {
            let next_is_long = mora_plans.get(idx + 1).is_some_and(|n| n.is_long_vowel_continuation);
            mora_passed[idx]
                && !plan.is_long_vowel_continuation
                && !plan.is_geminate
                && !next_is_long
                && plan.unit_range.clone().any(|i| units[i].is_vowel && !units[i].is_devoicable_vowel)
        })
        .count()
}

fn median_regular_mora_frames(
    mora_plans: &[MoraPlan],
    mora_passed: &[bool],
    unit_active_frames: &[usize],
) -> Option<f32> {
    let mut vals: Vec<usize> = mora_plans
        .iter()
        .enumerate()
        .filter(|&(idx, p)| mora_passed[idx] && !p.is_geminate && !p.is_long_vowel_continuation)
        .filter_map(|(_, p)| {
            let sum: usize = p.unit_range.clone().map(|i| unit_active_frames[i]).sum();
            (sum > 0).then_some(sum)
        })
        .collect();
    median_usize(&mut vals)
}

fn segment_ac_rms(audio: &DecodedAudio, start_ms: f32, end_ms: f32) -> Option<f32> {
    if audio.sample_rate == 0 || audio.channels == 0 || end_ms <= start_ms {
        return None;
    }
    let mono = audio.to_mono();
    if mono.is_empty() {
        return None;
    }
    let start_idx = ((start_ms * audio.sample_rate as f32 / 1000.0).floor() as usize)
        .min(mono.len().saturating_sub(1));
    let end_idx = ((end_ms * audio.sample_rate as f32 / 1000.0).ceil() as usize)
        .clamp(start_idx + 1, mono.len());
    let slice = &mono[start_idx..end_idx];
    if slice.len() < 4 {
        return None;
    }
    let mean = slice.iter().map(|&s| f64::from(s)).sum::<f64>() / slice.len() as f64;
    let var = slice
        .iter()
        .map(|&s| {
            let d = f64::from(s) - mean;
            d * d
        })
        .sum::<f64>()
        / slice.len() as f64;
    Some(var.sqrt() as f32)
}

fn median_regular_speech_ac_rms(
    audio: &DecodedAudio,
    mora_plans: &[MoraPlan],
    mora_spans: &[MoraTimeSpan],
    mora_passed: &[bool],
) -> Option<f32> {
    let mut vals: Vec<f32> = mora_plans
        .iter()
        .enumerate()
        .filter(|&(idx, p)| mora_passed[idx] && !p.is_geminate)
        .filter_map(|(idx, _)| {
            mora_spans
                .get(idx)
                .and_then(|span| segment_ac_rms(audio, span.nucleus_start_ms, span.nucleus_end_ms))
        })
        .collect();
    if vals.is_empty() {
        return None;
    }
    vals.sort_by(f32::total_cmp);
    let mid = vals.len() / 2;
    Some(if vals.len().is_multiple_of(2) {
        0.5 * (vals[mid - 1] + vals[mid])
    } else {
        vals[mid]
    })
}

pub(super) fn compute_frame_log_softmax(matrix: &CtcLogitsMatrix) -> (Vec<f32>, Vec<f32>) {
    let total = matrix.frames * matrix.vocab_size;
    let mut log_probs = vec![f32::NEG_INFINITY; total];
    let mut probs = vec![0.0_f32; total];
    for t in 0..matrix.frames {
        let row_start = t * matrix.vocab_size;
        let row = &matrix.logits[row_start..row_start + matrix.vocab_size];
        let max_logit = row.iter().copied().filter(|v| v.is_finite()).fold(f32::NEG_INFINITY, f32::max);
        if !max_logit.is_finite() {
            probs[row_start + matrix.blank_id] = 1.0;
            log_probs[row_start + matrix.blank_id] = 0.0;
            continue;
        }
        let exp_sum: f64 = row
            .iter()
            .copied()
            .filter(|v| v.is_finite())
            .map(|v| f64::from(v - max_logit).exp())
            .sum();
        let log_norm = max_logit + (exp_sum.max(1e-30).ln() as f32);
        for c in 0..matrix.vocab_size {
            if row[c].is_finite() {
                let lp = row[c] - log_norm;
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

pub(super) fn greedy_ctc_decode(matrix: &CtcLogitsMatrix, probs: &[f32]) -> Vec<String> {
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
    let max_v = values.iter().copied().filter(|v| v.is_finite()).fold(f32::NEG_INFINITY, f32::max);
    if !max_v.is_finite() {
        return NEG_INF_LP;
    }
    let sum: f64 = values
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .map(|v| f64::from(v - max_v).exp())
        .sum();
    (max_v + (sum.max(1e-30).ln() as f32)).max(NEG_INF_LP)
}

pub(super) fn viterbi_forced_align_units(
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
    let mut emission = vec![NEG_INF_LP; frames * num_states];
    let mut scratch = Vec::with_capacity(4);
    for t in 0..frames {
        let row = &log_probs[t * vocab_size..(t + 1) * vocab_size];
        let blank_lp = row[blank_id].max(NEG_INF_LP);
        for k in 0..=units.len() {
            emission[t * num_states + 2 * k] = blank_lp;
        }
        for (k, unit) in units.iter().enumerate() {
            scratch.clear();
            for &id in &unit.allowed_ids {
                scratch.push(row[id]);
            }
            emission[t * num_states + (2 * k + 1)] = log_sum_exp_slice(&scratch);
        }
    }

    let mut dp = vec![f32::NEG_INFINITY; frames * num_states];
    let mut back = vec![0_usize; frames * num_states];
    dp[0] = emission[0];
    if num_states > 1 {
        dp[1] = emission[1];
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
                let distinct = units[unit_idx].canonical_symbol != units[unit_idx - 1].canonical_symbol;
                if (distinct || units[unit_idx].is_long_vowel_unit) && dp[prev_row + s - 2] > best_prev
                {
                    best_prev = dp[prev_row + s - 2];
                    best_idx = s - 2;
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
        return (0..units.len())
            .map(|idx| {
                let start = (idx * frames) / units.len().max(1);
                let end = (((idx + 1) * frames) / units.len().max(1)).saturating_sub(1).max(start).min(frames - 1);
                (start, end)
            })
            .collect();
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
            let entry = &mut spans[(s - 1) / 2];
            entry.0 = entry.0.min(t);
            entry.1 = entry.1.max(t);
        }
    }
    for (k, span) in spans.iter_mut().enumerate() {
        if span.0 == usize::MAX {
            let fallback = (k * frames) / units.len().max(1);
            *span = (fallback, fallback);
        }
    }
    spans
}

pub(super) fn build_mora_time_spans(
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
        let end_ms = ((ef + 1) as f32 * frame_dur_ms - edge_pad_ms).clamp(start_ms, safe_duration_ms);
        (start_ms, end_ms)
    };

    mora_plans
        .iter()
        .map(|plan| {
            let start_frame = unit_spans.get(plan.unit_range.start).map_or(0, |s| s.0);
            let end_frame = plan
                .unit_range
                .end
                .checked_sub(1)
                .and_then(|idx| unit_spans.get(idx))
                .map_or(start_frame, |s| s.1);
            let (start_ms, end_ms) = frames_to_ms(start_frame, end_frame);
            let mut nuc_start: Option<usize> = None;
            let mut nuc_end: Option<usize> = None;
            for unit_idx in plan.unit_range.clone() {
                if units.get(unit_idx).is_some_and(|u| u.is_vowel)
                    && let Some(&(sf, ef)) = unit_spans.get(unit_idx)
                {
                    nuc_start = Some(nuc_start.map_or(sf, |cur| cur.min(sf)));
                    nuc_end = Some(nuc_end.map_or(ef, |cur| cur.max(ef)));
                }
            }
            let (nucleus_start_ms, nucleus_end_ms) = match (nuc_start, nuc_end) {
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

fn infer_competing_kana_for_mora(
    expected_kana: &str,
    slice_spans: &[(usize, usize)],
    matrix: &CtcLogitsMatrix,
    probs: &[f32],
) -> Option<String> {
    let start_frame = slice_spans.iter().map(|s| s.0).min()?;
    let end_frame = slice_spans.iter().map(|s| s.1).max()?;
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
        (!super::kana::are_kana_equivalent(expected_kana, heard)).then(|| heard.to_string())
    })
}
