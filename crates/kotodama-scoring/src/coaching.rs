// SPDX-License-Identifier: MPL-2.0

//! Rhythm timing analysis, RMS loudness-spike detection, and pattern coaching cues.

use serde::{Deserialize, Serialize};

use crate::models::{
    CanonicalUtterance, DecodedAudio, MoraPitchAnalysis, MoraPitchComparison, MoraTimeSpan,
    PitchLevel,
};

const RUSHED_CHOON_RATIO_THRESHOLD: f32 = 1.5;
const CLIPPED_GEMINATE_RATIO_THRESHOLD: f32 = 0.55;
const LOUDNESS_SPIKE_RATIO_THRESHOLD: f32 = 1.45;
const LOUDNESS_SPIKE_CUE: &str = "Keep volume steady—change pitch, not loudness";

/// Classification of a mora-level timing or rhythm error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RhythmIssueKind {
    /// Long vowel (*chōon*) combined duration was shorter than `1.5x` the average mora duration.
    RushedChoon,
    /// Geminate (`っ`) closure duration was clipped below `0.55x` the average mora duration.
    ClippedGeminate,
}

/// Single timing/rhythm issue flagged from forced CTC mora alignments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MoraRhythmIssue {
    /// Zero-based mora index where the rhythm issue occurred.
    pub mora_index: usize,
    /// Kana label for the affected mora (or long-vowel pair).
    pub kana: String,
    /// Specific rhythm issue classification.
    pub kind: RhythmIssueKind,
    /// Measured duration in milliseconds.
    pub duration_ms: f32,
    /// Ratio relative to the utterance's average regular-mora duration.
    pub ratio_to_average: f32,
    /// Plain-language coaching message for this timing issue.
    pub message: String,
}

/// Summary of relative mora duration ratios and timing issues across an utterance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RhythmTimingReport {
    /// Mean duration (in milliseconds) of regular non-geminate, non-continuation morae.
    pub average_mora_ms: f32,
    /// Duration ratio (`mora_ms / average_mora_ms`) for each aligned mora span.
    pub per_mora_ratios: Vec<f32>,
    /// Any rushed long-vowel or clipped geminate issues detected.
    pub issues: Vec<MoraRhythmIssue>,
}

impl RhythmTimingReport {
    /// Returns `true` when at least one rhythm timing issue was detected.
    pub fn has_issues(&self) -> bool {
        !self.issues.is_empty()
    }
}

/// Result of checking whether high-pitch morae were produced with a volume spike.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoudnessPitchReport {
    /// Mean RMS amplitude across morae realized at High pitch.
    pub high_mora_mean_rms: Option<f32>,
    /// Mean RMS amplitude across morae realized at Low pitch.
    pub low_mora_mean_rms: Option<f32>,
    /// Ratio of High-mora mean RMS to Low-mora mean RMS.
    pub high_to_low_rms_ratio: Option<f32>,
    /// `true` when High morae were significantly louder than Low morae (`>= 1.45x`).
    pub loudness_spike_detected: bool,
    /// Coaching cue emitted when a loudness spike is detected.
    pub coaching_cue: Option<String>,
}

fn span_duration_ms(span: &MoraTimeSpan) -> f32 {
    (span.end_ms - span.start_ms).max(0.0)
}

fn is_geminate_mora(idx: usize, span: &MoraTimeSpan, canonical: Option<&CanonicalUtterance>) -> bool {
    if let Some(canon) = canonical
        && let Some(mora) = canon.morae.get(idx)
    {
        return mora.is_geminate;
    }
    matches!(span.kana.as_str(), "っ" | "ッ")
}

fn is_long_vowel_continuation_mora(
    idx: usize,
    spans: &[MoraTimeSpan],
    canonical: Option<&CanonicalUtterance>,
) -> bool {
    if let Some(canon) = canonical
        && let Some(mora) = canon.morae.get(idx)
    {
        return mora.is_long_vowel_continuation;
    }
    if spans[idx].kana == "ー" {
        return true;
    }
    if idx == 0 {
        return false;
    }
    let prev = spans[idx - 1].kana.as_str();
    let curr = spans[idx].kana.as_str();
    matches!(
        (prev, curr),
        (_, "ー")
            | ("あ" | "か" | "さ" | "た" | "な" | "は" | "ま" | "や" | "ら" | "わ" | "が" | "ざ" | "だ" | "ば" | "ぱ", "あ")
            | ("い" | "き" | "し" | "ち" | "に" | "ひ" | "み" | "り" | "ぎ" | "じ" | "び" | "ぴ", "い")
            | ("う" | "く" | "す" | "つ" | "ぬ" | "ふ" | "む" | "ゆ" | "る" | "ぐ" | "ず" | "ぶ" | "ぷ", "う")
            | ("え" | "け" | "せ" | "て" | "ね" | "へ" | "め" | "れ" | "げ" | "ぜ" | "で" | "べ" | "ぺ", "え" | "い")
            | ("お" | "こ" | "そ" | "と" | "の" | "ほ" | "も" | "よ" | "ろ" | "をご" | "ご" | "ぞ" | "ど" | "ぼ" | "ぽ", "お" | "う")
    )
}

/// Evaluates mora duration ratios from CTC forced alignments and flags rushed *chōon* (`< 1.5x`)
/// and clipped geminates (`っ`).
pub fn evaluate_mora_rhythm(
    spans: &[MoraTimeSpan],
    canonical: Option<&CanonicalUtterance>,
) -> RhythmTimingReport {
    if spans.is_empty() {
        return RhythmTimingReport {
            average_mora_ms: 0.0,
            per_mora_ratios: Vec::new(),
            issues: Vec::new(),
        };
    }

    let durations_ms: Vec<f32> = spans.iter().map(span_duration_ms).collect();
    let regular_durations: Vec<f32> = spans
        .iter()
        .enumerate()
        .filter(|(idx, span)| {
            durations_ms[*idx] > 0.0
                && !is_geminate_mora(*idx, span, canonical)
                && !is_long_vowel_continuation_mora(*idx, spans, canonical)
        })
        .map(|(idx, _)| durations_ms[idx])
        .collect();

    let baseline_pool = if !regular_durations.is_empty() {
        &regular_durations
    } else {
        &durations_ms
    };
    let average_mora_ms = if baseline_pool.is_empty() {
        0.0
    } else {
        baseline_pool.iter().sum::<f32>() / baseline_pool.len() as f32
    };

    if average_mora_ms <= f32::EPSILON {
        return RhythmTimingReport {
            average_mora_ms: 0.0,
            per_mora_ratios: vec![0.0; spans.len()],
            issues: Vec::new(),
        };
    }

    let per_mora_ratios: Vec<f32> = durations_ms
        .iter()
        .map(|&d| d / average_mora_ms)
        .collect();

    let mut issues = Vec::new();
    for (idx, span) in spans.iter().enumerate() {
        if is_long_vowel_continuation_mora(idx, spans, canonical) {
            let combined_ms = if idx > 0 {
                durations_ms[idx - 1] + durations_ms[idx]
            } else {
                durations_ms[idx]
            };
            let ratio = combined_ms / average_mora_ms;
            if ratio < RUSHED_CHOON_RATIO_THRESHOLD {
                let label = if idx > 0 {
                    format!("{}{}", spans[idx - 1].kana, span.kana)
                } else {
                    span.kana.clone()
                };
                issues.push(MoraRhythmIssue {
                    mora_index: idx,
                    kana: label.clone(),
                    kind: RhythmIssueKind::RushedChoon,
                    duration_ms: combined_ms,
                    ratio_to_average: ratio,
                    message: format!(
                        "Hold the long vowel \"{label}\" a bit longer (measured {ratio:.1}x a normal beat; aim for at least 1.5x)."
                    ),
                });
            }
        } else if is_geminate_mora(idx, span, canonical) {
            let ratio = per_mora_ratios[idx];
            if ratio < CLIPPED_GEMINATE_RATIO_THRESHOLD {
                issues.push(MoraRhythmIssue {
                    mora_index: idx,
                    kana: span.kana.clone(),
                    kind: RhythmIssueKind::ClippedGeminate,
                    duration_ms: durations_ms[idx],
                    ratio_to_average: ratio,
                    message: format!(
                        "Pause for a full silent beat on \"{}\" (measured {ratio:.1}x a normal beat).",
                        span.kana
                    ),
                });
            }
        }
    }

    RhythmTimingReport {
        average_mora_ms,
        per_mora_ratios,
        issues,
    }
}

/// Detects RMS loudness spikes on High-pitch morae compared to Low-pitch morae.
pub fn detect_rms_loudness_spikes(
    audio: &DecodedAudio,
    spans: &[MoraTimeSpan],
    comparisons: &[MoraPitchComparison],
) -> LoudnessPitchReport {
    if audio.samples.is_empty() || audio.sample_rate == 0 || spans.is_empty() || comparisons.is_empty() {
        return LoudnessPitchReport {
            high_mora_mean_rms: None,
            low_mora_mean_rms: None,
            high_to_low_rms_ratio: None,
            loudness_spike_detected: false,
            coaching_cue: None,
        };
    }

    let mut high_rms = Vec::new();
    let mut low_rms = Vec::new();

    for (span, cmp) in spans.iter().zip(comparisons.iter()) {
        let Some(level) = cmp.user_pitch.or(cmp.canonical_pitch) else {
            continue;
        };
        let start_idx =
            ((span.start_ms.max(0.0) / 1000.0) * audio.sample_rate as f32).floor() as usize;
        let end_idx = ((span.end_ms.max(span.start_ms) / 1000.0) * audio.sample_rate as f32)
            .ceil() as usize;
        let clamped_start = start_idx.min(audio.samples.len());
        let clamped_end = end_idx.min(audio.samples.len());
        if clamped_end <= clamped_start {
            continue;
        }
        let slice = &audio.samples[clamped_start..clamped_end];
        let mean_sq = slice.iter().map(|&s| s * s).sum::<f32>() / slice.len() as f32;
        let rms = mean_sq.sqrt();
        match level {
            PitchLevel::High => high_rms.push(rms),
            PitchLevel::Low => low_rms.push(rms),
        }
    }

    let high_mora_mean_rms = (!high_rms.is_empty())
        .then(|| high_rms.iter().sum::<f32>() / high_rms.len() as f32);
    let low_mora_mean_rms = (!low_rms.is_empty())
        .then(|| low_rms.iter().sum::<f32>() / low_rms.len() as f32);

    let high_to_low_rms_ratio = match (high_mora_mean_rms, low_mora_mean_rms) {
        (Some(h), Some(l)) if l > 1e-5 => Some(h / l),
        _ => None,
    };

    let loudness_spike_detected = high_to_low_rms_ratio
        .is_some_and(|ratio| ratio >= LOUDNESS_SPIKE_RATIO_THRESHOLD);
    let coaching_cue = loudness_spike_detected.then(|| LOUDNESS_SPIKE_CUE.to_string());

    LoudnessPitchReport {
        high_mora_mean_rms,
        low_mora_mean_rms,
        high_to_low_rms_ratio,
        loudness_spike_detected,
        coaching_cue,
    }
}

/// Generates concise, plain-language coaching cues tied to active pitch and rhythm rules.
pub fn generate_pattern_coaching_cues(
    canonical: &CanonicalUtterance,
    mora_pitch: Option<&MoraPitchAnalysis>,
    rhythm: Option<&RhythmTimingReport>,
    loudness: Option<&LoudnessPitchReport>,
) -> Vec<String> {
    let mut cues = Vec::new();

    if let Some(cue) = loudness.and_then(|l| l.coaching_cue.as_ref()) {
        cues.push(cue.clone());
    }

    if let Some(rhythm_report) = rhythm {
        for issue in &rhythm_report.issues {
            cues.push(issue.message.clone());
        }
    }

    if canonical.accent_phrase_count > 1 {
        cues.push(format!(
            "This sentence has {} pitch phrases — start each new phrase cleanly and let your pitch relax slightly toward the end.",
            canonical.accent_phrase_count
        ));
    } else if !canonical.morae.is_empty() {
        let drop_pos = canonical.downstep_mora_indices.first().copied();
        let n = canonical.morae.len();
        let pattern_cue = match drop_pos {
            None => "Flat pattern (Heiban): start low on beat 1, step up on beat 2, and stay high to the end.".to_string(),
            Some(0) => "Head-high pattern (Atamadaka): start high on beat 1, then drop right onto beat 2.".to_string(),
            Some(idx) if idx + 1 == n => format!(
                "Tail-high pattern (Odaka): step up on beat 2, stay high through beat {n}, and drop onto the next particle."
            ),
            Some(idx) => format!(
                "Mid-drop pattern (Nakadaka): step up on beat 2 and drop right after beat {}.",
                idx + 1
            ),
        };
        cues.push(pattern_cue);
    }

    if canonical.morae.iter().any(|m| m.is_devoiced_canonical) {
        cues.push("Whispered vowel: keep devoiced い/う light without skipping its beat.".to_string());
    }

    if let Some(pitch) = mora_pitch
        && !pitch.feedback_summary.trim().is_empty()
        && pitch.transition_accuracy_percent < 99.9
    {
        cues.push(pitch.feedback_summary.clone());
    }

    cues
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::g2p::analyze_japanese_text;
    use crate::models::PitchTransition;

    fn span(kana: &str, start_ms: f32, end_ms: f32) -> MoraTimeSpan {
        MoraTimeSpan {
            kana: kana.to_string(),
            start_ms,
            end_ms,
            nucleus_start_ms: start_ms,
            nucleus_end_ms: end_ms,
            start_frame: 0,
            end_frame: 0,
            total_frames: 0,
        }
    }

    #[test]
    fn rhythm_report_flags_rushed_choon_below_1_5x_and_clipped_geminate() {
        let canon = analyze_japanese_text("おばあさん").expect("g2p succeeds");
        // Regular morae: お(120ms), ば(100ms), さ(120ms), ん(120ms) -> avg ~115ms.
        // Combined ば+あ = 100ms + 40ms = 140ms -> 1.22x (< 1.5x -> rushed!).
        let spans = vec![
            span("お", 0.0, 120.0),
            span("ば", 120.0, 220.0),
            span("あ", 220.0, 260.0),
            span("さ", 260.0, 380.0),
            span("ん", 380.0, 500.0),
        ];
        let report = evaluate_mora_rhythm(&spans, Some(&canon));
        assert!(report.has_issues());
        assert!(report.issues.iter().any(|i| i.kind == RhythmIssueKind::RushedChoon));

        // Healthy long vowel (>= 1.5x): ば(120ms) + あ(110ms) = 230ms -> ~1.92x.
        let healthy_spans = vec![
            span("お", 0.0, 120.0),
            span("ば", 120.0, 240.0),
            span("あ", 240.0, 350.0),
            span("さ", 350.0, 470.0),
            span("ん", 470.0, 590.0),
        ];
        let healthy = evaluate_mora_rhythm(&healthy_spans, Some(&canon));
        assert!(!healthy.has_issues());

        // Clipped geminate: き(120ms), っ(30ms -> 0.25x), て(120ms).
        let kitte_canon = analyze_japanese_text("切手").expect("g2p succeeds");
        let kitte_spans = vec![
            span("き", 0.0, 120.0),
            span("っ", 120.0, 150.0),
            span("て", 150.0, 270.0),
        ];
        let kitte_report = evaluate_mora_rhythm(&kitte_spans, Some(&kitte_canon));
        assert!(
            kitte_report
                .issues
                .iter()
                .any(|i| i.kind == RhythmIssueKind::ClippedGeminate)
        );
    }

    #[test]
    fn rms_loudness_spike_detection_flags_louder_high_morae() {
        let sample_rate = 16_000_u32;
        let mut samples = vec![0.05_f32; 3_200]; // 0.0..200ms (Low)
        samples.extend(vec![0.25_f32; 3_200]); // 200..400ms (High: 5x RMS!)
        let audio = DecodedAudio {
            samples,
            sample_rate,
            channels: 1,
        };
        let spans = vec![span("あ", 0.0, 200.0), span("め", 200.0, 400.0)];
        let comparisons = vec![
            MoraPitchComparison {
                mora_index: 0,
                kana: "あ".to_string(),
                reference_median_z: None,
                user_median_z: Some(-0.8),
                reference_median_semitones: None,
                user_median_semitones: Some(-2.0),
                reference_transition: PitchTransition::Start,
                user_transition: PitchTransition::Start,
                canonical_pitch: Some(PitchLevel::Low),
                reference_pitch: None,
                user_pitch: Some(PitchLevel::Low),
                transition_matched: true,
                note: None,
            },
            MoraPitchComparison {
                mora_index: 1,
                kana: "め".to_string(),
                reference_median_z: None,
                user_median_z: Some(0.9),
                reference_median_semitones: None,
                user_median_semitones: Some(2.0),
                reference_transition: PitchTransition::Rise,
                user_transition: PitchTransition::Rise,
                canonical_pitch: Some(PitchLevel::High),
                reference_pitch: None,
                user_pitch: Some(PitchLevel::High),
                transition_matched: true,
                note: None,
            },
        ];

        let report = detect_rms_loudness_spikes(&audio, &spans, &comparisons);
        assert!(report.loudness_spike_detected);
        assert_eq!(
            report.coaching_cue.as_deref(),
            Some("Keep volume steady—change pitch, not loudness")
        );

        let canon = analyze_japanese_text("飴").expect("g2p succeeds");
        let cues = generate_pattern_coaching_cues(&canon, None, None, Some(&report));
        assert!(cues.iter().any(|c| c.contains("Keep volume steady")));
    }
}
