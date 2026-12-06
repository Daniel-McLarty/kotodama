// SPDX-License-Identifier: MPL-2.0

use std::f32::consts::TAU;

use anyhow::{Result, bail};
use chrono::Utc;

use crate::models::{DecodedAudio, PitchAnalysis, PitchExtractionConfig, PlaybackSpeed};

/// Computes root-mean-square amplitude and peak absolute sample level for `samples`.
pub fn compute_rms_and_peak(samples: &[f32]) -> (f32, f32) {
    if samples.is_empty() {
        return (0.0, 0.0);
    }

    let mut sum_sq = 0.0_f64;
    let mut peak = 0.0_f32;
    for &sample in samples {
        if sample.is_finite() {
            let abs = sample.abs();
            if abs > peak {
                peak = abs;
            }
            let s = f64::from(sample);
            sum_sq += s * s;
        }
    }

    let rms = (sum_sq / samples.len() as f64).sqrt() as f32;
    (rms, peak)
}

/// Time-stretches `audio` to the requested [`PlaybackSpeed`] while preserving vocal pitch via WSOLA.
pub fn time_stretch_preserve_pitch(
    audio: &DecodedAudio,
    speed: PlaybackSpeed,
) -> Result<DecodedAudio> {
    if audio.channels == 0 || audio.sample_rate == 0 {
        bail!("Decoded audio reported invalid 0 channel count or sample rate");
    }
    let ch = usize::from(audio.channels);
    let total_frames = audio.frame_count();
    if audio.samples.is_empty() || audio.samples.len() < total_frames.saturating_mul(ch) {
        bail!("Cannot time-stretch an empty or truncated audio buffer");
    }

    if speed == PlaybackSpeed::Normal {
        return Ok(audio.clone());
    }

    let rate = speed.multiplier();
    let mut win_len = ((audio.sample_rate as f32 * 0.030).round() as usize).max(64);
    if !win_len.is_multiple_of(2) {
        win_len += 1;
    }
    if total_frames <= win_len + 4 {
        return Ok(audio.clone());
    }

    let syn_hop = win_len / 2;
    let delta = ((audio.sample_rate as f32 * 0.010).round() as usize).max(1);
    let hann: Vec<f32> = (0..win_len)
        .map(|i| 0.5 * (1.0 - (TAU * i as f32 / win_len as f32).cos()))
        .collect();
    let mono = audio.to_mono();

    let est_frames = ((total_frames as f32 / rate).ceil() as usize) + win_len * 2;
    let mut out_samples = vec![0.0_f32; est_frames * ch];
    let mut weight_sum = vec![0.0_f32; est_frames];

    let mut max_written_frame = 0_usize;
    let overlap_add = |out_samples: &mut Vec<f32>,
                       weight_sum: &mut Vec<f32>,
                       max_written_frame: &mut usize,
                       in_start: usize,
                       out_start: usize| {
        let needed_frames = out_start + win_len;
        if needed_frames > weight_sum.len() {
            weight_sum.resize(needed_frames, 0.0);
            out_samples.resize(needed_frames * ch, 0.0);
        }
        for i in 0..win_len {
            let w = hann[i];
            let in_base = (in_start + i) * ch;
            let out_base = (out_start + i) * ch;
            for c in 0..ch {
                out_samples[out_base + c] += audio.samples[in_base + c] * w;
            }
            weight_sum[out_start + i] += w;
        }
        if needed_frames > *max_written_frame {
            *max_written_frame = needed_frames;
        }
    };

    overlap_add(&mut out_samples, &mut weight_sum, &mut max_written_frame, 0, 0);
    let mut prev_in = 0_usize;
    let mut step = 1_usize;

    loop {
        let nom_pos = ((step * syn_hop) as f32 * rate).round() as usize;
        if nom_pos + win_len > total_frames {
            break;
        }

        let nat_pos = prev_in + syn_hop;
        let best_cand = if nat_pos + win_len <= total_frames {
            let min_cand = nom_pos.saturating_sub(delta);
            let max_cand = (nom_pos + delta).min(total_frames - win_len);
            find_best_wsola_offset(&mono, nat_pos, min_cand, max_cand, win_len, nom_pos)
        } else {
            nom_pos
        };

        let out_pos = step * syn_hop;
        overlap_add(
            &mut out_samples,
            &mut weight_sum,
            &mut max_written_frame,
            best_cand,
            out_pos,
        );
        prev_in = best_cand;
        step += 1;
    }

    out_samples.truncate(max_written_frame * ch);
    for (frame_idx, &w) in weight_sum[..max_written_frame].iter().enumerate() {
        let base = frame_idx * ch;
        if w > 1e-4 {
            let inv = 1.0 / w;
            for c in 0..ch {
                out_samples[base + c] = (out_samples[base + c] * inv).clamp(-1.0, 1.0);
            }
        } else {
            for c in 0..ch {
                out_samples[base + c] = 0.0;
            }
        }
    }

    Ok(DecodedAudio {
        samples: out_samples,
        sample_rate: audio.sample_rate,
        channels: audio.channels,
    })
}

fn find_best_wsola_offset(
    mono: &[f32],
    nat_pos: usize,
    min_cand: usize,
    max_cand: usize,
    win_len: usize,
    fallback: usize,
) -> usize {
    let target = &mono[nat_pos..nat_pos + win_len];
    let target_energy: f32 = target.iter().map(|&s| s * s).sum();
    if target_energy <= 1e-9 {
        return fallback;
    }

    let mut best_cand = fallback;
    let mut best_score = f32::NEG_INFINITY;

    for cand in min_cand..=max_cand {
        let candidate = &mono[cand..cand + win_len];
        let mut dot = 0.0_f32;
        let mut cand_energy = 0.0_f32;
        for (&a, &b) in target.iter().zip(candidate.iter()) {
            dot += a * b;
            cand_energy += b * b;
        }
        let denom = (target_energy * cand_energy).sqrt();
        if denom > 1e-9 {
            let score = dot / denom;
            if score > best_score {
                best_score = score;
                best_cand = cand;
            }
        }
    }

    best_cand
}

/// Extracts a frame-wise fundamental frequency (`F0` in Hz) contour using the YIN algorithm.
pub fn extract_f0_contour(
    audio: &DecodedAudio,
    config: &PitchExtractionConfig,
) -> Result<Vec<Option<f32>>> {
    config.validate()?;
    if audio.sample_rate == 0 || audio.channels == 0 {
        bail!("Audio buffer must have positive sample rate and channel count");
    }

    let mono = audio.to_mono();
    let sample_rate = audio.sample_rate as f32;
    let max_tau = (sample_rate / config.min_f0_hz).ceil() as usize;
    let min_tau = ((sample_rate / config.max_f0_hz).floor() as usize).max(2);
    if max_tau <= min_tau {
        bail!("Pitch extraction lag bounds are invalid for sample rate {}", audio.sample_rate);
    }

    let half_frame = max_tau;
    if half_frame > 32_768 {
        bail!(
            "Pitch extraction frame window ({half_frame} samples) exceeds safe limit for sample rate {} Hz",
            audio.sample_rate
        );
    }
    let frame_len = half_frame.saturating_mul(2);
    let hop = ((sample_rate * config.hop_ms / 1000.0).round() as usize).max(1);
    if mono.len() < frame_len {
        return Ok(Vec::new());
    }

    let mut diff = vec![0.0_f32; max_tau + 1];
    let mut cmndf = vec![0.0_f32; max_tau + 1];
    let mut raw_f0 = Vec::with_capacity((mono.len() - frame_len) / hop + 1);

    let mut start = 0_usize;
    while start + frame_len <= mono.len() {
        let frame = &mono[start..start + frame_len];
        let (rms, _) = compute_rms_and_peak(&frame[..half_frame]);
        if rms < config.min_voiced_rms {
            raw_f0.push(None);
            start += hop;
            continue;
        }

        diff[0] = 0.0;
        for (tau, slot) in diff.iter_mut().enumerate().skip(1) {
            let mut sum = 0.0_f32;
            for j in 0..half_frame {
                let delta = frame[j] - frame[j + tau];
                sum += delta * delta;
            }
            *slot = sum;
        }

        cmndf[0] = 1.0;
        let mut running_sum = 0.0_f32;
        for tau in 1..=max_tau {
            running_sum += diff[tau];
            cmndf[tau] = if running_sum > 1e-12 {
                diff[tau] * (tau as f32) / running_sum
            } else {
                1.0
            };
        }

        let mut selected_tau: Option<usize> = None;
        let mut tau = min_tau;
        while tau <= max_tau {
            if cmndf[tau] < config.yin_threshold {
                while tau < max_tau && cmndf[tau + 1] < cmndf[tau] {
                    tau += 1;
                }
                selected_tau = Some(tau);
                break;
            }
            tau += 1;
        }

        let estimate = selected_tau.and_then(|best_tau| {
            let refined_tau = if best_tau > min_tau && best_tau < max_tau {
                let s0 = cmndf[best_tau - 1];
                let s1 = cmndf[best_tau];
                let s2 = cmndf[best_tau + 1];
                let denom = 2.0 * (s0 - 2.0 * s1 + s2);
                if denom.abs() > 1e-12 {
                    (best_tau as f32 + (s0 - s2) / denom)
                        .clamp(min_tau as f32, max_tau as f32)
                } else {
                    best_tau as f32
                }
            } else {
                best_tau as f32
            };

            let f0 = sample_rate / refined_tau;
            if f0.is_finite() && f0 >= config.min_f0_hz && f0 <= config.max_f0_hz {
                Some(f0)
            } else {
                None
            }
        });

        raw_f0.push(estimate);
        start += hop;
    }

    Ok(reject_f0_octave_spikes(&median_filter_3_voiced(&raw_f0)))
}

const OCTAVE_JUMP_THRESHOLD_SEMITONES: f32 = 7.0;
const ZSCORE_OUTLIER_CLAMP_SEMITONES: f32 = 8.0;

fn median_filter_3_voiced(contour: &[Option<f32>]) -> Vec<Option<f32>> {
    if contour.len() < 3 {
        return contour.to_vec();
    }

    let mut smoothed = contour.to_vec();
    for i in 1..(contour.len() - 1) {
        if let (Some(a), Some(b), Some(c)) = (contour[i - 1], contour[i], contour[i + 1]) {
            let mut triple = [a, b, c];
            triple.sort_by(f32::total_cmp);
            smoothed[i] = Some(triple[1]);
        }
    }
    smoothed
}

fn semitone_gap_hz(a: f32, b: f32) -> f32 {
    if a > 0.0 && b > 0.0 && a.is_finite() && b.is_finite() {
        (12.0 * (a / b).log2()).abs()
    } else {
        0.0
    }
}

fn semitone_gap_st(a: f32, b: f32) -> f32 {
    if a.is_finite() && b.is_finite() {
        (a - b).abs()
    } else {
        0.0
    }
}

fn median_slice_sorted(values: &mut [f32]) -> Option<f32> {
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

fn reject_octave_spikes_with_gap(
    contour: &[Option<f32>],
    positive_only: bool,
    gap_fn: fn(f32, f32) -> f32,
) -> Vec<Option<f32>> {
    let is_valid = |v: f32| v.is_finite() && (!positive_only || v > 0.0);
    let mut cleaned: Vec<Option<f32>> = contour
        .iter()
        .map(|&v| v.filter(|&x| is_valid(x)))
        .collect();

    let mut all_voiced: Vec<f32> = cleaned.iter().flatten().copied().collect();
    if all_voiced.len() < 3 {
        return cleaned;
    }
    let global_median = median_slice_sorted(&mut all_voiced);

    let runs = collect_voiced_runs(&cleaned);
    for &(start, end) in &runs {
        let len = end - start;
        if len <= 2 {
            let mut island_vals: Vec<f32> = cleaned[start..end].iter().flatten().copied().collect();
            let Some(island_med) = median_slice_sorted(&mut island_vals) else {
                continue;
            };
            let anchor = find_nearest_stable_voiced(&cleaned, &runs, start, end, 10)
                .or(global_median);
            if let Some(ref_val) = anchor
                && gap_fn(island_med, ref_val) > OCTAVE_JUMP_THRESHOLD_SEMITONES
            {
                cleaned[start..end].fill(None);
            }
        } else if len >= 5 {
            let mut onset_slice = cleaned[start + 2..(start + 5).min(end)]
                .iter()
                .flatten()
                .copied()
                .collect::<Vec<_>>();
            let mut offset_slice = cleaned[end.saturating_sub(5)..end - 2]
                .iter()
                .flatten()
                .copied()
                .collect::<Vec<_>>();
            let onset_anchor = median_slice_sorted(&mut onset_slice);
            let offset_anchor = median_slice_sorted(&mut offset_slice);

            if let Some(anchor) = onset_anchor {
                for offset in 0..2 {
                    if let Some(val) = cleaned[start + offset]
                        && gap_fn(val, anchor) > OCTAVE_JUMP_THRESHOLD_SEMITONES
                    {
                        cleaned[start + offset] = None;
                    }
                }
            }
            if let Some(anchor) = offset_anchor {
                for offset in 1..=2 {
                    if let Some(val) = cleaned[end - offset]
                        && gap_fn(val, anchor) > OCTAVE_JUMP_THRESHOLD_SEMITONES
                    {
                        cleaned[end - offset] = None;
                    }
                }
            }
        } else if let Some(anchor) = find_nearest_stable_voiced(&cleaned, &runs, start, end, 10).or(global_median) {
            if let Some(val) = cleaned[start]
                && gap_fn(val, anchor) > OCTAVE_JUMP_THRESHOLD_SEMITONES
            {
                cleaned[start] = None;
            }
            if let Some(val) = cleaned[end - 1]
                && gap_fn(val, anchor) > OCTAVE_JUMP_THRESHOLD_SEMITONES
            {
                cleaned[end - 1] = None;
            }
        }
    }

    // Pass 3: reject isolated 1-2 frame interior octave jumps relative to immediate neighbors.
    let snapshot = cleaned.clone();
    for &(start, end) in &runs {
        if end - start < 4 {
            continue;
        }
        let mut idx = start + 1;
        while idx + 1 < end {
            let Some(prev_val) = snapshot[idx - 1] else {
                idx += 1;
                continue;
            };
            let Some(curr_val) = snapshot[idx] else {
                idx += 1;
                continue;
            };
            if gap_fn(curr_val, prev_val) <= OCTAVE_JUMP_THRESHOLD_SEMITONES {
                idx += 1;
                continue;
            }
            if let Some(next_val) = snapshot[idx + 1]
                && gap_fn(curr_val, next_val) > OCTAVE_JUMP_THRESHOLD_SEMITONES
            {
                cleaned[idx] = None;
                idx += 1;
                continue;
            }
            if idx + 2 < end
                && let (Some(second_val), Some(after_val)) = (snapshot[idx + 1], snapshot[idx + 2])
                && gap_fn(second_val, prev_val) > OCTAVE_JUMP_THRESHOLD_SEMITONES
                && gap_fn(curr_val, after_val) > OCTAVE_JUMP_THRESHOLD_SEMITONES
                && gap_fn(second_val, after_val) > OCTAVE_JUMP_THRESHOLD_SEMITONES
            {
                cleaned[idx] = None;
                cleaned[idx + 1] = None;
                idx += 2;
                continue;
            }
            idx += 1;
        }
    }

    cleaned
}

fn collect_voiced_runs(contour: &[Option<f32>]) -> Vec<(usize, usize)> {
    let mut runs = Vec::new();
    let mut i = 0_usize;
    while i < contour.len() {
        if contour[i].is_some() {
            let start = i;
            while i < contour.len() && contour[i].is_some() {
                i += 1;
            }
            runs.push((start, i));
        } else {
            i += 1;
        }
    }
    runs
}

fn find_nearest_stable_voiced(
    contour: &[Option<f32>],
    runs: &[(usize, usize)],
    start: usize,
    end: usize,
    max_gap: usize,
) -> Option<f32> {
    let mut best: Option<(usize, f32)> = None;
    for &(r_start, r_end) in runs {
        if r_end - r_start < 3 || (r_start == start && r_end == end) {
            continue;
        }
        if r_end <= start {
            let gap = start - r_end;
            if gap <= max_gap
                && let Some(val) = contour[r_end - 1]
                && best.is_none_or(|(best_gap, _)| gap < best_gap)
            {
                best = Some((gap, val));
            }
        } else if r_start >= end {
            let gap = r_start - end;
            if gap <= max_gap
                && let Some(val) = contour[r_start]
                && best.is_none_or(|(best_gap, _)| gap < best_gap)
            {
                best = Some((gap, val));
            }
        }
    }
    best.map(|(_, val)| val)
}

fn reject_f0_octave_spikes(contour: &[Option<f32>]) -> Vec<Option<f32>> {
    reject_octave_spikes_with_gap(contour, true, semitone_gap_hz)
}

/// Rejects isolated 1–2 frame octave spikes (`> 7` semitones) in a semitone contour.
pub fn reject_semitone_octave_spikes(semitones: &[Option<f32>]) -> Vec<Option<f32>> {
    reject_octave_spikes_with_gap(semitones, false, semitone_gap_st)
}

/// Normalizes voiced `F0` values to semitones relative to the contour's median `F0`.
pub fn normalize_to_semitones(f0_hz: &[Option<f32>]) -> Result<(Vec<Option<f32>>, f32)> {
    let mut voiced: Vec<f32> = f0_hz
        .iter()
        .filter_map(|&val| val.filter(|hz| hz.is_finite() && *hz > 0.0))
        .collect();

    if voiced.is_empty() {
        bail!("No voiced pitch frames were detected for semitone normalization");
    }

    voiced.sort_by(f32::total_cmp);
    let mid = voiced.len() / 2;
    let median_hz = if voiced.len().is_multiple_of(2) {
        0.5 * (voiced[mid - 1] + voiced[mid])
    } else {
        voiced[mid]
    };

    if !median_hz.is_finite() || median_hz <= 0.0 {
        bail!("Computed speaker median F0 is not positive");
    }

    let semitones = f0_hz
        .iter()
        .map(|&val| {
            val.filter(|hz| hz.is_finite() && *hz > 0.0)
                .map(|hz| 12.0 * (hz / median_hz).log2())
        })
        .collect();

    Ok((semitones, median_hz))
}

/// Normalizes a semitone contour to z-scores using outlier winsorization (`±8 st`) and a minimum std floor.
pub fn normalize_semitones_zscore(
    semitones: &[Option<f32>],
    min_std_semitones: f32,
) -> Result<(Vec<Option<f32>>, f32)> {
    if !min_std_semitones.is_finite() || min_std_semitones <= 0.0 {
        bail!("Minimum z-score semitone floor must be finite and greater than 0.0");
    }

    let mut sum = 0.0_f64;
    let mut count = 0_usize;
    for &val in semitones {
        if let Some(st) = val.filter(|v| v.is_finite()) {
            let clamped = st.clamp(-ZSCORE_OUTLIER_CLAMP_SEMITONES, ZSCORE_OUTLIER_CLAMP_SEMITONES);
            sum += f64::from(clamped);
            count += 1;
        }
    }
    if count == 0 {
        bail!("No voiced semitone frames were detected for z-score normalization");
    }

    let mean = sum / count as f64;
    let mut sq_diff_sum = 0.0_f64;
    for &val in semitones {
        if let Some(st) = val.filter(|v| v.is_finite()) {
            let clamped = st.clamp(-ZSCORE_OUTLIER_CLAMP_SEMITONES, ZSCORE_OUTLIER_CLAMP_SEMITONES);
            let diff = f64::from(clamped) - mean;
            sq_diff_sum += diff * diff;
        }
    }
    let raw_std = (sq_diff_sum / count as f64).sqrt() as f32;
    let effective_std = raw_std.max(min_std_semitones);
    let mean_f32 = mean as f32;

    let normalized = semitones
        .iter()
        .map(|&val| {
            val.filter(|v| v.is_finite()).map(|st| {
                let clamped =
                    st.clamp(-ZSCORE_OUTLIER_CLAMP_SEMITONES, ZSCORE_OUTLIER_CLAMP_SEMITONES);
                (clamped - mean_f32) / effective_std
            })
        })
        .collect();

    Ok((normalized, effective_std))
}

/// Returns the center timestamp in milliseconds of YIN `F0` frame `frame_idx`.
pub fn f0_frame_center_ms(
    frame_idx: usize,
    sample_rate: u32,
    config: &PitchExtractionConfig,
) -> f32 {
    if sample_rate == 0 || config.min_f0_hz <= 0.0 || !config.min_f0_hz.is_finite() {
        return 0.0;
    }
    let sr = sample_rate as f32;
    let half_frame = (sr / config.min_f0_hz).ceil();
    let hop = (sr * config.hop_ms / 1000.0).round().max(1.0);
    ((frame_idx as f32 * hop + half_frame) * 1000.0) / sr
}

fn sample_linear_at_progress(voiced: &[f32], progress: f32) -> f32 {
    if voiced.is_empty() {
        return 0.0;
    }
    if voiced.len() == 1 {
        return voiced[0];
    }
    let clamped = progress.clamp(0.0, 1.0);
    let pos = clamped * (voiced.len() - 1) as f32;
    let lo = pos.floor() as usize;
    let hi = (lo + 1).min(voiced.len() - 1);
    let frac = pos - lo as f32;
    voiced[lo] + (voiced[hi] - voiced[lo]) * frac
}

fn compute_contour_slopes(voiced: &[f32]) -> Vec<f32> {
    let len = voiced.len();
    if len <= 1 {
        return vec![0.0; len];
    }

    const SLOPE_HALF_STEP: f32 = 0.06;
    let denom_idx = (len - 1) as f32;
    (0..len)
        .map(|k| {
            let u = k as f32 / denom_idx;
            let u_lo = (u - SLOPE_HALF_STEP).max(0.0);
            let u_hi = (u + SLOPE_HALF_STEP).min(1.0);
            let v_lo = sample_linear_at_progress(voiced, u_lo);
            let v_hi = sample_linear_at_progress(voiced, u_hi);
            let span_scale = (2.0 * SLOPE_HALF_STEP) / (u_hi - u_lo).max(1e-6);
            (v_hi - v_lo) * span_scale
        })
        .collect()
}

#[cfg(test)]
pub(crate) fn dtw_pitch_distance(
    reference: &[Option<f32>],
    user: &[Option<f32>],
    band_ratio: f32,
    slope_weight: f32,
) -> Result<f32> {
    dtw_pitch_distance_and_path(reference, user, band_ratio, slope_weight).map(|(dist, _)| dist)
}

fn dtw_pitch_distance_and_path(
    reference: &[Option<f32>],
    user: &[Option<f32>],
    band_ratio: f32,
    slope_weight: f32,
) -> Result<(f32, Vec<(usize, usize)>)> {
    if !band_ratio.is_finite() || band_ratio <= 0.0 || band_ratio > 1.0 {
        bail!("DTW Sakoe-Chiba band ratio must be finite and within (0.0, 1.0]");
    }
    if !slope_weight.is_finite() || slope_weight < 0.0 {
        bail!("DTW slope weight must be finite and non-negative");
    }

    let ref_voiced: Vec<f32> = reference
        .iter()
        .filter_map(|&val| val.filter(|v| v.is_finite()))
        .collect();
    let user_voiced: Vec<f32> = user
        .iter()
        .filter_map(|&val| val.filter(|v| v.is_finite()))
        .collect();

    if ref_voiced.is_empty() {
        bail!("Reference pitch contour has no voiced frames for DTW alignment");
    }
    if user_voiced.is_empty() {
        bail!("User recording has no voiced pitch frames for DTW alignment");
    }

    const MAX_DTW_CELLS: usize = 4_000_000;
    let n = ref_voiced.len();
    let m = user_voiced.len();
    let _total_cells = n
        .checked_mul(m)
        .filter(|&cells| cells <= MAX_DTW_CELLS)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "Pitch contour DTW grid ({n} x {m}) exceeds safe processing limit"
            )
        })?;

    let ref_slopes = compute_contour_slopes(&ref_voiced);
    let user_slopes = compute_contour_slopes(&user_voiced);

    let min_connected_half = if n <= 1 {
        m
    } else {
        ((m - 1) as f64 / (n - 1) as f64).ceil() as usize
    };
    let half_width = ((m as f32 * band_ratio).ceil() as usize)
        .max(min_connected_half)
        .max(1);

    let band_bounds = |row: usize| -> (usize, usize) {
        let center_j = if n <= 1 {
            0.0
        } else {
            (row as f64 / (n - 1) as f64) * (m - 1) as f64
        };
        let j_start = (center_j.floor() as usize).saturating_sub(half_width);
        let j_end = ((center_j.ceil() as usize).saturating_add(half_width)).min(m - 1);
        (j_start, j_end)
    };

    let cell_cost = |i: usize, j: usize| -> f32 {
        (ref_voiced[i] - user_voiced[j]).abs()
            + slope_weight * (ref_slopes[i] - user_slopes[j]).abs()
    };

    let row_stride = (2 * half_width + 2).min(m);
    let mut row_j_starts = vec![0_usize; n];
    let mut back_dir = vec![u8::MAX; n * row_stride];

    let mut prev_cost = vec![f32::INFINITY; m];
    let mut curr_cost = vec![f32::INFINITY; m];
    let mut prev_steps = vec![0_usize; m];
    let mut curr_steps = vec![0_usize; m];

    let (first_start, first_end) = band_bounds(0);
    row_j_starts[0] = first_start;
    prev_cost[0] = cell_cost(0, 0);
    prev_steps[0] = 1;
    for j in 1..=first_end {
        prev_cost[j] = prev_cost[j - 1] + cell_cost(0, j);
        prev_steps[j] = prev_steps[j - 1] + 1;
        back_dir[j - first_start] = 2;
    }

    for i in 1..n {
        curr_cost.fill(f32::INFINITY);
        curr_steps.fill(0);

        let (j_start, j_end) = band_bounds(i);
        row_j_starts[i] = j_start;
        for j in j_start..=j_end {
            let mut best_cost = prev_cost[j];
            let mut best_steps = prev_steps[j];
            let mut best_dir = 1_u8;

            if j > 0 && prev_cost[j - 1] < best_cost {
                best_cost = prev_cost[j - 1];
                best_steps = prev_steps[j - 1];
                best_dir = 0;
            }
            if j > 0 && curr_cost[j - 1] < best_cost {
                best_cost = curr_cost[j - 1];
                best_steps = curr_steps[j - 1];
                best_dir = 2;
            }

            if best_cost.is_finite() {
                curr_cost[j] = best_cost + cell_cost(i, j);
                curr_steps[j] = best_steps + 1;
                back_dir[i * row_stride + (j - j_start)] = best_dir;
            }
        }

        std::mem::swap(&mut prev_cost, &mut curr_cost);
        std::mem::swap(&mut prev_steps, &mut curr_steps);
    }

    if !prev_cost[m - 1].is_finite() {
        bail!("DTW Sakoe-Chiba band failed to connect endpoints for ({n} x {m})");
    }

    let mut path = Vec::with_capacity(prev_steps[m - 1]);
    let mut i = n - 1;
    let mut j = m - 1;
    path.push((i, j));
    while i > 0 || j > 0 {
        let dir = back_dir[i * row_stride + (j - row_j_starts[i])];
        match dir {
            0 if i > 0 && j > 0 => {
                i -= 1;
                j -= 1;
            }
            1 if i > 0 => {
                i -= 1;
            }
            2 if j > 0 => {
                j -= 1;
            }
            _ => break,
        }
        path.push((i, j));
    }
    path.reverse();

    let total_steps = prev_steps[m - 1].max(1) as f32;
    Ok((prev_cost[m - 1] / total_steps, path))
}

fn align_user_semitones_to_reference(
    reference: &[Option<f32>],
    user: &[Option<f32>],
    path: &[(usize, usize)],
) -> Vec<Option<f32>> {
    let ref_voiced_indices: Vec<usize> = reference
        .iter()
        .enumerate()
        .filter_map(|(idx, &val)| val.filter(|v| v.is_finite()).map(|_| idx))
        .collect();
    let user_voiced_indices: Vec<usize> = user
        .iter()
        .enumerate()
        .filter_map(|(idx, &val)| val.filter(|v| v.is_finite()).map(|_| idx))
        .collect();

    let mut sums = vec![0.0_f64; ref_voiced_indices.len()];
    let mut counts = vec![0_usize; ref_voiced_indices.len()];

    for &(ref_pos, user_pos) in path {
        if let (Some(_), Some(&user_idx)) = (
            ref_voiced_indices.get(ref_pos),
            user_voiced_indices.get(user_pos),
        ) && let Some(val) = user[user_idx].filter(|v| v.is_finite())
        {
            sums[ref_pos] += f64::from(val);
            counts[ref_pos] += 1;
        }
    }

    let mut aligned = vec![None; reference.len()];
    for (ref_pos, &orig_idx) in ref_voiced_indices.iter().enumerate() {
        if counts[ref_pos] > 0 {
            aligned[orig_idx] = Some((sums[ref_pos] / counts[ref_pos] as f64) as f32);
        }
    }
    aligned
}

fn dtw_distance_to_error_percent(dtw_distance_normalized: f32) -> f32 {
    if !dtw_distance_normalized.is_finite() {
        return 100.0;
    }
    if dtw_distance_normalized <= 0.0 {
        return 0.0;
    }
    ((dtw_distance_normalized / 2.0) * 100.0).clamp(0.0, 100.0)
}

/// Resamples a mono `f32` audio buffer from `from_rate` to `to_rate` using a Hann-windowed sinc FIR filter.
pub fn resample_mono(samples: &[f32], from_rate: u32, to_rate: u32) -> Result<Vec<f32>> {
    if from_rate == 0 || to_rate == 0 {
        bail!("Resampling requires positive input and output sample rates");
    }
    if samples.is_empty() || from_rate == to_rate {
        return Ok(samples.to_vec());
    }

    const HALF_TAPS: isize = 16;
    let ratio = f64::from(to_rate) / f64::from(from_rate);
    let cutoff = ratio.min(1.0) * 0.95;
    let out_len = ((samples.len() as f64) * ratio).round().max(1.0) as usize;
    let mut output = Vec::with_capacity(out_len);

    for out_idx in 0..out_len {
        let src_pos = (out_idx as f64) / ratio;
        let center = src_pos.floor() as isize;
        let mut acc = 0.0_f64;
        let mut weight_sum = 0.0_f64;

        for tap in (center - HALF_TAPS)..=(center + HALF_TAPS) {
            if tap < 0 || (tap as usize) >= samples.len() {
                continue;
            }
            let delta = src_pos - (tap as f64);
            let window_arg = delta / (HALF_TAPS as f64);
            if window_arg.abs() >= 1.0 {
                continue;
            }
            let hann = 0.5 * (1.0 + (std::f64::consts::PI * window_arg).cos());
            let sinc = if delta.abs() < 1e-9 {
                cutoff
            } else {
                let x = std::f64::consts::PI * cutoff * delta;
                x.sin() / (std::f64::consts::PI * delta)
            };
            let weight = hann * sinc;
            let sample = samples[tap as usize];
            if sample.is_finite() {
                acc += f64::from(sample) * weight;
            }
            weight_sum += weight;
        }

        let normalized = if weight_sum.abs() > 1e-12 {
            (acc / weight_sum) as f32
        } else {
            0.0
        };
        output.push(normalized);
    }

    Ok(output)
}

/// Prepends and appends `pad_ms` milliseconds of silence to a mono audio buffer.
pub fn pad_silence(samples: &[f32], sample_rate: u32, pad_ms: u64) -> Vec<f32> {
    if sample_rate == 0 || pad_ms == 0 {
        return samples.to_vec();
    }
    let pad_samples = ((u64::from(sample_rate).saturating_mul(pad_ms)) / 1000) as usize;
    let mut padded = Vec::with_capacity(pad_samples.saturating_mul(2).saturating_add(samples.len()));
    padded.resize(pad_samples, 0.0);
    padded.extend_from_slice(samples);
    padded.resize(padded.len() + pad_samples, 0.0);
    padded
}

/// Compares reference and user audio buffers to produce a complete [`PitchAnalysis`].
pub fn analyze_pitch_contour(
    reference: &DecodedAudio,
    user: &DecodedAudio,
    config: &PitchExtractionConfig,
) -> Result<PitchAnalysis> {
    let ref_f0 = extract_f0_contour(reference, config)?;
    let user_f0 = extract_f0_contour(user, config)?;

    let (reference_semitones, reference_median_hz) = normalize_to_semitones(&ref_f0)?;
    let (user_semitones, user_median_hz) = normalize_to_semitones(&user_f0)?;

    let (reference_z, _) =
        normalize_semitones_zscore(&reference_semitones, config.min_zscore_std_semitones)?;
    let (user_z, _) =
        normalize_semitones_zscore(&user_semitones, config.min_zscore_std_semitones)?;

    let (dtw_distance, path) = dtw_pitch_distance_and_path(
        &reference_z,
        &user_z,
        config.dtw_band_ratio,
        config.dtw_slope_weight,
    )?;
    let pitch_error_percent = dtw_distance_to_error_percent(dtw_distance);
    let aligned_user_semitones =
        align_user_semitones_to_reference(&reference_semitones, &user_semitones, &path);

    let analysis = PitchAnalysis::new(
        reference_semitones,
        user_semitones,
        dtw_distance,
        pitch_error_percent,
        reference_median_hz,
        user_median_hz,
        Utc::now(),
    )?;
    Ok(analysis.with_aligned_user_semitones(aligned_user_semitones))
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;

    use super::*;

    fn constant_sine(sample_rate: u32, duration_ms: u64, freq_hz: f32, amp: f32) -> DecodedAudio {
        let len = (u64::from(sample_rate) * duration_ms / 1000) as usize;
        let samples = (0..len)
            .map(|i| (TAU * freq_hz * i as f32 / sample_rate as f32).sin() * amp)
            .collect();
        DecodedAudio {
            samples,
            sample_rate,
            channels: 1,
        }
    }

    fn sweep_sine(
        sample_rate: u32,
        duration_ms: u64,
        start_hz: f32,
        end_hz: f32,
        amp: f32,
    ) -> DecodedAudio {
        let len = (u64::from(sample_rate) * duration_ms / 1000) as usize;
        let mut samples = Vec::with_capacity(len);
        let mut phase = 0.0_f64;
        for i in 0..len {
            let t = i as f64 / (len.saturating_sub(1).max(1)) as f64;
            let freq = f64::from(start_hz) + (f64::from(end_hz) - f64::from(start_hz)) * t;
            phase += std::f64::consts::TAU * freq / f64::from(sample_rate);
            samples.push((phase.sin() as f32) * amp);
        }
        DecodedAudio {
            samples,
            sample_rate,
            channels: 1,
        }
    }

    #[test]
    fn extract_f0_accurately_tracks_synthetic_sine_waves_across_sample_rates() -> Result<()> {
        let cfg = PitchExtractionConfig::default();

        for (sample_rate, freq_hz) in [(16_000_u32, 150.0_f32), (44_100_u32, 280.0_f32)] {
            let audio = constant_sine(sample_rate, 400, freq_hz, 0.5);
            let contour = extract_f0_contour(&audio, &cfg)?;
            let voiced: Vec<f32> = contour.iter().flatten().copied().collect();
            assert!(!voiced.is_empty(), "expected voiced frames for {freq_hz} Hz");

            for &hz in &voiced {
                assert!(
                    (hz - freq_hz).abs() < 2.0,
                    "expected ~{freq_hz} Hz at {sample_rate} Hz SR, got {hz:.2} Hz"
                );
            }

            let (_, median_hz) = normalize_to_semitones(&contour)?;
            assert!((median_hz - freq_hz).abs() < 1.5);
        }
        Ok(())
    }

    #[test]
    fn silence_and_white_noise_produce_no_voiced_pitch_contour() -> Result<()> {
        let cfg = PitchExtractionConfig::default();

        let silence = DecodedAudio {
            samples: vec![0.0; 8_000],
            sample_rate: 16_000,
            channels: 1,
        };
        let silent_f0 = extract_f0_contour(&silence, &cfg)?;
        assert!(silent_f0.iter().all(Option::is_none));
        assert!(normalize_to_semitones(&silent_f0).is_err());

        // Deterministic xorshift32 noise.
        let mut state = 0x1234_5678_u32;
        let mut noise_samples = Vec::with_capacity(8_000);
        for _ in 0..8_000 {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let norm = (state as f32 / u32::MAX as f32) * 2.0 - 1.0;
            noise_samples.push(norm * 0.25);
        }
        let noise = DecodedAudio {
            samples: noise_samples,
            sample_rate: 16_000,
            channels: 1,
        };
        let noise_f0 = extract_f0_contour(&noise, &cfg)?;
        assert!(noise_f0.iter().all(Option::is_none));
        assert!(normalize_to_semitones(&noise_f0).is_err());
        Ok(())
    }

    #[test]
    fn semitone_normalization_and_dtw_are_invariant_to_register_and_tempo() -> Result<()> {
        let cfg = PitchExtractionConfig::default();

        let low_speaker = sweep_sine(16_000, 600, 110.0, 165.0, 0.5);
        let high_speaker = sweep_sine(16_000, 600, 220.0, 330.0, 0.5);
        let register_analysis = analyze_pitch_contour(&low_speaker, &high_speaker, &cfg)?;
        assert!(
            register_analysis.dtw_distance < 0.25,
            "octave-shifted speaker should have near-zero normalized DTW distance, got {}",
            register_analysis.dtw_distance
        );
        assert!(register_analysis.pitch_error_percent < 5.0);

        let normal_pace = sweep_sine(16_000, 800, 140.0, 210.0, 0.5);
        let slow_pace = sweep_sine(16_000, 1200, 140.0, 210.0, 0.5);
        let tempo_analysis = analyze_pitch_contour(&normal_pace, &slow_pace, &cfg)?;
        assert!(
            tempo_analysis.dtw_distance < 0.35,
            "DTW should align differing speaking rates, got {}",
            tempo_analysis.dtw_distance
        );
        assert!(tempo_analysis.pitch_error_percent < 6.0);

        let rising = sweep_sine(16_000, 600, 130.0, 200.0, 0.5);
        let falling = sweep_sine(16_000, 600, 200.0, 130.0, 0.5);
        let mismatch = analyze_pitch_contour(&rising, &falling, &cfg)?;
        assert!(
            mismatch.pitch_error_percent > 35.0,
            "opposing pitch contours should produce high error %, got {}",
            mismatch.pitch_error_percent
        );
        Ok(())
    }

    #[test]
    fn slow_motion_wsola_playback_preserves_extracted_pitch() -> Result<()> {
        let cfg = PitchExtractionConfig::default();
        let original = constant_sine(16_000, 600, 200.0, 0.5);
        let stretched = time_stretch_preserve_pitch(&original, PlaybackSpeed::Slow)?;

        let orig_f0 = extract_f0_contour(&original, &cfg)?;
        let slow_f0 = extract_f0_contour(&stretched, &cfg)?;
        let (_, orig_median) = normalize_to_semitones(&orig_f0)?;
        let (_, slow_median) = normalize_to_semitones(&slow_f0)?;

        assert!(
            (slow_median - orig_median).abs() < 5.0,
            "expected pitch-preserving 0.75x stretch near {orig_median:.1} Hz, got {slow_median:.1} Hz"
        );
        Ok(())
    }

    #[test]
    fn resample_mono_preserves_tone_attenuates_aliasing_and_validates_rates() -> Result<()> {
        assert!(resample_mono(&[0.1, 0.2], 0, 16_000).is_err());
        assert!(resample_mono(&[0.1, 0.2], 16_000, 0).is_err());

        let empty = resample_mono(&[], 48_000, 16_000)?;
        assert!(empty.is_empty());

        let identity = vec![0.25_f32, -0.5, 0.75];
        assert_eq!(resample_mono(&identity, 16_000, 16_000)?, identity);

        let tone_48k = constant_sine(48_000, 400, 440.0, 0.5);
        let resampled = resample_mono(&tone_48k.samples, 48_000, 16_000)?;
        assert_eq!(resampled.len(), 16_000 * 400 / 1000);

        let f0 = extract_f0_contour(
            &DecodedAudio {
                samples: resampled,
                sample_rate: 16_000,
                channels: 1,
            },
            &PitchExtractionConfig::default(),
        )?;
        let (_, median_hz) = normalize_to_semitones(&f0)?;
        assert!(
            (median_hz - 440.0).abs() < 3.0,
            "expected 440 Hz tone preserved after 48k->16k resample, got {median_hz:.2} Hz"
        );

        let high_freq_48k = constant_sine(48_000, 300, 12_000.0, 0.5);
        let attenuated = resample_mono(&high_freq_48k.samples, 48_000, 16_000)?;
        let inner = &attenuated[32..attenuated.len() - 32];
        let (rms, _) = compute_rms_and_peak(inner);
        assert!(
            rms < 0.03,
            "expected 12 kHz above 8 kHz Nyquist to be attenuated, got RMS {rms:.4}"
        );
        Ok(())
    }

    #[test]
    fn pad_silence_prepends_and_appends_requested_duration() {
        let input = vec![0.25_f32; 100];
        let padded = pad_silence(&input, 16_000, 150);
        assert_eq!(padded.len(), 2_400 + 100 + 2_400);
        assert!(padded[..2_400].iter().all(|&s| s == 0.0));
        assert!(padded[2_400..2_500].iter().all(|&s| (s - 0.25).abs() < 1e-6));
        assert!(padded[2_500..].iter().all(|&s| s == 0.0));

        assert_eq!(pad_silence(&input, 16_000, 0), input);
    }

    fn step_contour_sine(sample_rate: u32, segments: &[(u64, f32)], amp: f32) -> DecodedAudio {
        let total_samples: usize = segments
            .iter()
            .map(|&(ms, _)| (u64::from(sample_rate) * ms / 1000) as usize)
            .sum();
        let mut samples = Vec::with_capacity(total_samples);
        let mut phase = 0.0_f64;
        for &(ms, freq) in segments {
            let count = (u64::from(sample_rate) * ms / 1000) as usize;
            for _ in 0..count {
                if freq <= 0.0 {
                    samples.push(0.0);
                } else {
                    phase += std::f64::consts::TAU * f64::from(freq) / f64::from(sample_rate);
                    samples.push((phase.sin() as f32) * amp);
                }
            }
        }
        DecodedAudio {
            samples,
            sample_rate,
            channels: 1,
        }
    }

    #[test]
    fn zscore_normalization_protects_calm_speakers_and_caps_monotone_jitter() -> Result<()> {
        let cfg = PitchExtractionConfig::default();

        // Calm speaker (±1.2 st) vs expressive speaker (±4.8 st) with identical H-L shape.
        let calm_hl = step_contour_sine(16_000, &[(250, 150.0), (250, 130.6)], 0.5);
        let expressive_hl = step_contour_sine(16_000, &[(250, 264.0), (250, 151.7)], 0.5);
        let hl_analysis = analyze_pitch_contour(&expressive_hl, &calm_hl, &cfg)?;
        assert!(
            hl_analysis.pitch_error_percent < 12.0,
            "calm H-L speaker should match expressive H-L speaker, got {:.2}% (dtw {:.3})",
            hl_analysis.pitch_error_percent,
            hl_analysis.dtw_distance
        );

        // Calm speaker (±1.3 st) vs expressive speaker (±4.5 st) with identical L-H-L shape.
        let calm_lhl = step_contour_sine(16_000, &[(200, 135.0), (200, 157.0), (200, 135.0)], 0.5);
        let expressive_lhl =
            step_contour_sine(16_000, &[(200, 180.0), (200, 302.7), (200, 180.0)], 0.5);
        let lhl_analysis = analyze_pitch_contour(&expressive_lhl, &calm_lhl, &cfg)?;
        assert!(
            lhl_analysis.pitch_error_percent < 12.0,
            "calm L-H-L speaker should match expressive L-H-L speaker, got {:.2}% (dtw {:.3})",
            lhl_analysis.pitch_error_percent,
            lhl_analysis.dtw_distance
        );

        // Monotone speech with +/- 0.15 st jitter must NOT amplify into a fake accent curve.
        let jittered_monotone = vec![
            Some(-0.15),
            Some(0.15),
            Some(-0.15),
            Some(0.15),
            Some(-0.15),
            Some(0.15),
        ];
        let (z_jitter, effective_std) =
            normalize_semitones_zscore(&jittered_monotone, cfg.min_zscore_std_semitones)?;
        assert!((effective_std - cfg.min_zscore_std_semitones).abs() < 1e-6);
        assert!(z_jitter.iter().flatten().all(|v| v.abs() < 0.25));

        let flat_monotone = step_contour_sine(16_000, &[(250, 150.0), (250, 152.6)], 0.5);
        let flat_vs_hl = analyze_pitch_contour(&expressive_hl, &flat_monotone, &cfg)?;
        assert!(
            flat_vs_hl.pitch_error_percent > 40.0,
            "monotone speaker against accented H-L must be penalized, got {:.2}%",
            flat_vs_hl.pitch_error_percent
        );
        Ok(())
    }

    #[test]
    fn swapped_accent_patterns_and_band_violations_are_decisively_penalized() -> Result<()> {
        let cfg = PitchExtractionConfig::default();

        // Swapped 2-mora accent: H-L vs L-H.
        let hl = step_contour_sine(16_000, &[(250, 220.0), (250, 146.8)], 0.5);
        let lh = step_contour_sine(16_000, &[(250, 146.8), (250, 220.0)], 0.5);
        let hl_vs_lh = analyze_pitch_contour(&hl, &lh, &cfg)?;
        assert!(
            hl_vs_lh.pitch_error_percent > 55.0,
            "H-L vs L-H must be decisively penalized, got {:.2}%",
            hl_vs_lh.pitch_error_percent
        );

        // Swapped 3-mora accents: Atamadaka (H-L-L) vs Nakadaka (L-H-L) and Heiban (L-H-H).
        let hll = step_contour_sine(16_000, &[(200, 240.0), (200, 160.0), (200, 155.0)], 0.5);
        let lhl = step_contour_sine(16_000, &[(200, 160.0), (200, 240.0), (200, 160.0)], 0.5);
        let lhh = step_contour_sine(16_000, &[(200, 160.0), (200, 240.0), (200, 235.0)], 0.5);

        let hll_vs_lhl = analyze_pitch_contour(&hll, &lhl, &cfg)?;
        let hll_vs_lhh = analyze_pitch_contour(&hll, &lhh, &cfg)?;
        assert!(
            hll_vs_lhl.pitch_error_percent > 55.0,
            "H-L-L vs L-H-L must be decisively penalized, got {:.2}%",
            hll_vs_lhl.pitch_error_percent
        );
        assert!(
            hll_vs_lhh.pitch_error_percent > 55.0,
            "H-L-L vs L-H-H must be decisively penalized, got {:.2}%",
            hll_vs_lhh.pitch_error_percent
        );

        // Verify Sakoe-Chiba band prevents warping an early drop (25%) onto a late drop (75%).
        let mut early_drop = vec![Some(1.0); 10];
        early_drop.extend(vec![Some(-1.0); 30]);
        let mut late_drop = vec![Some(1.0); 30];
        late_drop.extend(vec![Some(-1.0); 10]);

        let banded = dtw_pitch_distance(&early_drop, &late_drop, 0.20, 0.50)?;
        let unbanded = dtw_pitch_distance(&early_drop, &late_drop, 1.0, 0.50)?;
        assert!(
            banded > unbanded * 1.5,
            "Sakoe-Chiba band should block early-vs-late warping (banded {banded:.3} vs unbanded {unbanded:.3})"
        );

        // Verify slope weighting strictly increases distance on opposing contours.
        let up: Vec<Option<f32>> = (0..25).map(|i| Some(-1.5 + 3.0 * (i as f32 / 24.0))).collect();
        let down: Vec<Option<f32>> = (0..25).map(|i| Some(1.5 - 3.0 * (i as f32 / 24.0))).collect();
        let no_slope = dtw_pitch_distance(&up, &down, 0.20, 0.0)?;
        let with_slope = dtw_pitch_distance(&up, &down, 0.20, 0.50)?;
        assert!(
            with_slope > no_slope,
            "slope weight should increase penalty on opposing contours ({with_slope:.3} vs {no_slope:.3})"
        );

        Ok(())
    }

    #[test]
    fn f0_frame_center_ms_matches_yin_window_geometry() {
        let cfg = PitchExtractionConfig::default();
        let center_0 = f0_frame_center_ms(0, 16_000, &cfg);
        let center_1 = f0_frame_center_ms(1, 16_000, &cfg);
        assert!(center_0 > 10.0 && center_0 < 20.0);
        assert!((center_1 - center_0 - 10.0).abs() < 0.1);
        assert_eq!(f0_frame_center_ms(0, 0, &cfg), 0.0);
    }

    #[test]
    fn octave_spike_rejection_winsorization_and_dtw_overlay_alignment() -> Result<()> {
        let cfg = PitchExtractionConfig::default();

        // 2-frame +14st onset spike and 1-frame -12st offset drop should be stripped cleanly.
        let mut noisy_semitones = vec![Some(14.0), Some(14.2), None, Some(2.0), Some(1.8), Some(1.5), Some(1.2), Some(-12.0)];
        let cleaned = reject_semitone_octave_spikes(&noisy_semitones);
        assert!(cleaned[0].is_none() && cleaned[1].is_none());
        assert!(cleaned[7].is_none());
        assert!(cleaned[3..=6].iter().all(Option::is_some));

        // Winsorization clamps extreme ±14st outliers to ±8st before z-score normalization.
        noisy_semitones.extend([Some(0.0), Some(-1.0), Some(-2.0)]);
        let (z_vals, std_used) = normalize_semitones_zscore(&noisy_semitones, 0.75)?;
        assert!(std_used < 6.0);
        assert!(z_vals.iter().flatten().all(|v| v.abs() < 3.0));

        // Differing tempo contours produce reference-aligned user_semitones for Canvas overlay.
        let ref_audio = sweep_sine(16_000, 600, 140.0, 210.0, 0.5);
        let user_audio = sweep_sine(16_000, 900, 140.0, 210.0, 0.5);
        let analysis = analyze_pitch_contour(&ref_audio, &user_audio, &cfg)?;
        assert_eq!(
            analysis.aligned_user_semitones.len(),
            analysis.reference_semitones.len()
        );
        let aligned_voiced: Vec<f32> = analysis.aligned_user_semitones.iter().flatten().copied().collect();
        assert!(!aligned_voiced.is_empty());
        assert!(analysis.pitch_error_percent < 12.0);

        Ok(())
    }

    #[test]
    fn time_stretch_normal_returns_unchanged_and_slow_extends_duration_cleanly() -> Result<()> {
        let sample_rate = 16_000_u32;
        let frames = (sample_rate as usize * 600) / 1000;
        let mono_samples: Vec<f32> = (0..frames)
            .map(|i| (TAU * 220.0 * i as f32 / sample_rate as f32).sin() * 0.5)
            .collect();
        let mono = DecodedAudio {
            samples: mono_samples,
            sample_rate,
            channels: 1,
        };

        let normal = time_stretch_preserve_pitch(&mono, PlaybackSpeed::Normal)?;
        assert_eq!(normal, mono);

        let slow = time_stretch_preserve_pitch(&mono, PlaybackSpeed::Slow)?;
        assert_eq!(slow.sample_rate, sample_rate);
        assert_eq!(slow.channels, 1);
        let ratio = slow.duration_ms() as f32 / mono.duration_ms() as f32;
        assert!(
            (1.25..=1.42).contains(&ratio),
            "expected ~1.33x duration ratio at 0.75x speed, got {ratio:.3}"
        );
        assert!(
            slow.samples
                .iter()
                .all(|&s| s.is_finite() && (-1.0..=1.0).contains(&s))
        );

        let stereo_samples: Vec<f32> = mono.samples.iter().flat_map(|&s| [s, -s]).collect();
        let stereo = DecodedAudio {
            samples: stereo_samples,
            sample_rate,
            channels: 2,
        };
        let slow_stereo = time_stretch_preserve_pitch(&stereo, PlaybackSpeed::Slow)?;
        assert_eq!(slow_stereo.channels, 2);
        assert_eq!(slow_stereo.samples.len() % 2, 0);
        Ok(())
    }

    #[test]
    fn time_stretch_handles_short_and_invalid_buffers_without_panicking() -> Result<()> {
        let tiny = DecodedAudio {
            samples: vec![0.1; 120],
            sample_rate: 16_000,
            channels: 1,
        };
        let stretched_tiny = time_stretch_preserve_pitch(&tiny, PlaybackSpeed::Slow)?;
        assert_eq!(stretched_tiny, tiny);

        let empty = DecodedAudio {
            samples: Vec::new(),
            sample_rate: 16_000,
            channels: 1,
        };
        assert!(time_stretch_preserve_pitch(&empty, PlaybackSpeed::Slow).is_err());
        Ok(())
    }
}
