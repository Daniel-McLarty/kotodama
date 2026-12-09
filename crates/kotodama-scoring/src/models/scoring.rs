// SPDX-License-Identifier: MPL-2.0

use anyhow::{Result, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::audio::DecodedAudio;

/// Acoustic time span for a single mora projected from CTC forced alignment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MoraTimeSpan {
    /// Normalized hiragana mora label for this span.
    pub kana: String,
    /// Mora start time in unpadded audio milliseconds.
    pub start_ms: f32,
    /// Mora end time in unpadded audio milliseconds.
    pub end_ms: f32,
    /// Vowel nucleus start time in unpadded audio milliseconds (or full mora start when non-vocalic).
    pub nucleus_start_ms: f32,
    /// Vowel nucleus end time in unpadded audio milliseconds (or full mora end when non-vocalic).
    pub nucleus_end_ms: f32,
    /// Inclusive first CTC frame index inside the padded alignment matrix.
    pub start_frame: usize,
    /// Inclusive last CTC frame index inside the padded alignment matrix.
    pub end_frame: usize,
    /// Total frame count of the CTC alignment matrix.
    pub total_frames: usize,
}

/// Canonical Tokyo Japanese mora pitch height (`H` or `L`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PitchLevel {
    /// High mora pitch (`H`).
    High,
    /// Low mora pitch (`L`).
    Low,
}

impl PitchLevel {
    /// Returns the single-character notation (`'H'` or `'L'`).
    pub const fn as_char(self) -> char {
        match self {
            Self::High => 'H',
            Self::Low => 'L',
        }
    }

    /// Returns the human-readable pitch height label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::High => "H",
            Self::Low => "L",
        }
    }
}

/// Canonical Japanese mora metadata produced by dictionary G2P (`jpreprocess`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonicalMora {
    /// Normalized hiragana mora label (e.g., `"わ"` for topic particle `は`, `"っ"`, `"ん"`).
    pub kana: String,
    /// Canonical OpenJTalk phoneme symbols emitted by `jpreprocess`.
    pub phonemes: Vec<String>,
    /// Canonical Tokyo pitch height (`H` or `L`) for this mora.
    pub pitch_level: PitchLevel,
    /// Whether this mora carries the accent nucleus (`H` immediately preceding `H -> L` downstep).
    pub is_accent_nucleus: bool,
    /// Whether `jpreprocess` or voiceless context marks this mora as canonically devoicable.
    pub is_devoiced_canonical: bool,
    /// Whether this mora continues the immediately preceding mora's vowel (long vowel / `ー`).
    pub is_long_vowel_continuation: bool,
    /// Whether this mora represents a geminate consonant closure (`っ` / `"cl"`).
    pub is_geminate: bool,
    /// Zero-based accent phrase index within the utterance.
    pub accent_phrase_index: usize,
}

/// Canonical G2P and dictionary pitch-accent representation for a Japanese word or sentence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonicalUtterance {
    /// Cleaned Japanese source text analyzed by `jpreprocess`.
    pub source_text: String,
    /// Concatenated canonical hiragana reading across all morae.
    pub canonical_kana: String,
    /// Ordered canonical morae with phonemes, pitch heights, and timing flags.
    pub morae: Vec<CanonicalMora>,
    /// Number of accent phrases detected by `jpreprocess`.
    pub accent_phrase_count: usize,
    /// Zero-based mora indices where a canonical `H -> L` downstep begins.
    pub downstep_mora_indices: Vec<usize>,
}

impl CanonicalUtterance {
    /// Returns the compact `H`/`L` canonical pitch pattern string (e.g., `"LHH"`, `"HLL"`).
    pub fn pitch_pattern_string(&self) -> String {
        self.morae.iter().map(|m| m.pitch_level.as_char()).collect()
    }

    /// Returns a deterministic key identifying canonical reading and pitch target for caching.
    pub fn canonical_target_key(&self) -> String {
        format!("{}:{}", self.canonical_kana, self.pitch_pattern_string())
    }
}

/// Direction of normalized pitch movement entering a mora relative to the previous voiced mora.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PitchTransition {
    /// First voiced mora establishing the reference pitch level.
    Start,
    /// Noticeable upward pitch transition (`Δz >= +0.55`).
    Rise,
    /// Level pitch continuation (`|Δz| < 0.55`).
    Flat,
    /// Noticeable downward pitch transition (`Δz <= -0.55`), indicating an accent drop or fall.
    Drop,
    /// Mora without voiced pitch frames (e.g., geminate `っ` or devoiced high vowel).
    Unvoiced,
}

impl PitchTransition {
    /// Human-readable label describing the pitch transition.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Start => "Start",
            Self::Rise => "Rise",
            Self::Flat => "Flat",
            Self::Drop => "Drop",
            Self::Unvoiced => "Unvoiced",
        }
    }

    /// Compact directional arrow glyph rendered on mora pitch chips.
    pub const fn arrow(self) -> &'static str {
        match self {
            Self::Start => "•",
            Self::Rise => "↗",
            Self::Flat => "→",
            Self::Drop => "↘",
            Self::Unvoiced => "○",
        }
    }
}

/// Per-mora pitch level and transition comparison between reference and user audio.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MoraPitchComparison {
    /// Zero-based mora position within the utterance.
    pub mora_index: usize,
    /// Normalized hiragana mora label.
    pub kana: String,
    /// Median z-scored semitone value inside the reference mora span (`None` when unvoiced).
    pub reference_median_z: Option<f32>,
    /// Median z-scored semitone value inside the user mora span (`None` when unvoiced).
    pub user_median_z: Option<f32>,
    /// Median raw semitone value inside the reference mora span (`None` when unvoiced).
    pub reference_median_semitones: Option<f32>,
    /// Median raw semitone value inside the user mora span (`None` when unvoiced).
    pub user_median_semitones: Option<f32>,
    /// Pitch transition entering this mora in the reference utterance.
    pub reference_transition: PitchTransition,
    /// Pitch transition entering this mora in the user utterance.
    pub user_transition: PitchTransition,
    /// Canonical `jpreprocess` pitch height for this mora when available.
    #[serde(default)]
    pub canonical_pitch: Option<PitchLevel>,
    /// Decoded Viterbi `H`/`L` pitch height for the reference audio (`None` when unvoiced).
    #[serde(default)]
    pub reference_pitch: Option<PitchLevel>,
    /// Decoded Viterbi `H`/`L` pitch height for the user recording (`None` when unvoiced).
    #[serde(default)]
    pub user_pitch: Option<PitchLevel>,
    /// Whether the user's transition matches the reference transition.
    pub transition_matched: bool,
    /// Optional concise note highlighting early/late drops or mismatched transitions.
    pub note: Option<String>,
}

/// High-level diagnosis of where the speaker placed the Japanese pitch accent downstep.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AccentDropDiagnosis {
    /// Neither reference nor user dropped steeply (flat / heiban-like contour matched).
    MatchedUnaccented,
    /// User placed the primary pitch drop on the same mora as the reference.
    MatchedDrop {
        /// Zero-based mora index of the matched drop.
        mora_index: usize,
        /// Kana of the mora where the drop occurred.
        kana: String,
    },
    /// User dropped pitch earlier than the reference accent nucleus.
    DroppedEarly {
        /// Zero-based mora index where the user dropped pitch.
        user_mora_index: usize,
        /// Kana where the user dropped pitch.
        user_kana: String,
        /// Zero-based mora index where the reference dropped, if any.
        expected_mora_index: Option<usize>,
        /// Kana where the reference dropped, if any.
        expected_kana: Option<String>,
    },
    /// User dropped pitch later than the reference accent nucleus.
    DroppedLate {
        /// Zero-based mora index where the user dropped pitch.
        user_mora_index: usize,
        /// Kana where the user dropped pitch.
        user_kana: String,
        /// Zero-based mora index where the reference dropped.
        expected_mora_index: usize,
        /// Kana where the reference dropped.
        expected_kana: String,
    },
    /// Reference dropped pitch, but user stayed flat or rose throughout.
    MissedDrop {
        /// Zero-based mora index where the reference dropped.
        expected_mora_index: usize,
        /// Kana where the reference dropped.
        expected_kana: String,
    },
    /// Reference had no drop, but user introduced an unexpected pitch drop.
    UnexpectedDrop {
        /// Zero-based mora index where the user dropped pitch.
        user_mora_index: usize,
        /// Kana where the user dropped pitch.
        user_kana: String,
    },
    /// Drop placement matched or was absent, but one or more earlier/later transitions differed.
    TransitionMismatch {
        /// Number of mismatched comparable mora transitions.
        mismatched_count: usize,
    },
}

/// Mora-aligned pitch transition breakdown and accent drop timing diagnosis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MoraPitchAnalysis {
    /// Ordered per-mora pitch comparisons across the utterance.
    pub morae: Vec<MoraPitchComparison>,
    /// Percentage of comparable mora transitions matched (`0.0..=100.0`).
    pub transition_accuracy_percent: f32,
    /// Structured diagnosis of accent downstep timing.
    pub drop_diagnosis: AccentDropDiagnosis,
    /// Human-readable feedback summary displayed in the Practice UI.
    pub feedback_summary: String,
}

/// Result of comparing user pitch contour against reference audio.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PitchAnalysis {
    /// Reference F0 values normalized to semitones relative to reference median (`None` = unvoiced).
    pub reference_semitones: Vec<Option<f32>>,
    /// User F0 values normalized to semitones relative to user median (`None` = unvoiced).
    pub user_semitones: Vec<Option<f32>>,
    /// User semitone contour warped onto the reference frame timeline for Canvas overlay alignment.
    #[serde(default)]
    pub aligned_user_semitones: Vec<Option<f32>>,
    /// Dynamic Time Warping alignment distance between shape-normalized contours.
    pub dtw_distance: f32,
    /// Overall pitch accent error percentage in the range `0.0..=100.0`.
    pub pitch_error_percent: f32,
    /// Reference speaker median F0 in Hertz.
    pub reference_median_hz: f32,
    /// User speaker median F0 in Hertz.
    pub user_median_hz: f32,
    /// Timestamp when the pitch analysis was computed.
    pub analyzed_at: DateTime<Utc>,
    /// Optional mora-aligned pitch transition evaluation when CTC alignment is available.
    #[serde(default)]
    pub mora_pitch: Option<MoraPitchAnalysis>,
}

impl PitchAnalysis {
    /// Creates a validated [`PitchAnalysis`] record.
    pub fn new(
        reference_semitones: Vec<Option<f32>>,
        user_semitones: Vec<Option<f32>>,
        dtw_distance: f32,
        pitch_error_percent: f32,
        reference_median_hz: f32,
        user_median_hz: f32,
        analyzed_at: DateTime<Utc>,
    ) -> Result<Self> {
        if !dtw_distance.is_finite() || dtw_distance < 0.0 {
            bail!("DTW distance must be a finite non-negative number");
        }
        if !pitch_error_percent.is_finite() || !(0.0..=100.0).contains(&pitch_error_percent) {
            bail!("Pitch error percent must be within 0.0..=100.0");
        }
        if !reference_median_hz.is_finite() || reference_median_hz <= 0.0 {
            bail!("Reference median Hz must be positive and finite");
        }
        if !user_median_hz.is_finite() || user_median_hz <= 0.0 {
            bail!("User median Hz must be positive and finite");
        }

        Ok(Self {
            reference_semitones,
            user_semitones,
            aligned_user_semitones: Vec::new(),
            dtw_distance,
            pitch_error_percent,
            reference_median_hz,
            user_median_hz,
            analyzed_at,
            mora_pitch: None,
        })
    }

    /// Attaches a user semitone contour aligned to the reference timeline for overlay rendering.
    pub fn with_aligned_user_semitones(mut self, aligned: Vec<Option<f32>>) -> Self {
        self.aligned_user_semitones = aligned;
        self
    }

    /// Attaches a [`MoraPitchAnalysis`] and updates `pitch_error_percent` with the blended error.
    pub fn with_mora_pitch(
        mut self,
        mora_pitch: MoraPitchAnalysis,
        blended_error_percent: f32,
    ) -> Result<Self> {
        if !blended_error_percent.is_finite() || !(0.0..=100.0).contains(&blended_error_percent) {
            bail!("Blended pitch error percent must be within 0.0..=100.0");
        }
        self.pitch_error_percent = blended_error_percent;
        self.mora_pitch = Some(mora_pitch);
        Ok(self)
    }

    /// Returns pitch accuracy percentage (`100.0 - pitch_error_percent`).
    pub fn accuracy_percent(&self) -> f32 {
        (100.0 - self.pitch_error_percent).clamp(0.0, 100.0)
    }
}

/// Standard Japanese phonetic realization accepted for a target kana mora.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhoneticRealization {
    /// IPA transcription representing the accepted surface realization.
    pub ipa: String,
    /// Human-readable description of the allophonic or devoiced realization.
    pub label: String,
    /// Whether this realization involves standard high-vowel devoicing.
    pub is_devoiced: bool,
}

/// Equivalence and allophone acceptance rule for a single Japanese mora.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoraEquivalenceRule {
    /// Canonical normalized hiragana representation of the mora.
    pub canonical_kana: String,
    /// Surface kana spellings considered phonemically equivalent (e.g., `じ`/`ぢ`).
    pub equivalent_kana: Vec<String>,
    /// Standard phonetic realizations accepted for this mora.
    pub valid_realizations: Vec<PhoneticRealization>,
    /// Whether high-vowel devoicing is permitted in voiceless contexts.
    pub allows_vowel_devoicing: bool,
}

/// Single mora or unmapped phoneme cluster derived directly from native reference audio via CTC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DerivedMoraUnit {
    /// Kana label (e.g., `"わ"`, `"し"`) or raw phoneme fallback label (e.g., `"sh"`, `"kye"`) when no 1:1 kana exists.
    pub label: String,
    /// OpenJTalk CTC phoneme symbols decoded from the reference audio for this unit.
    pub phonemes: Vec<String>,
}

/// Forced-alignment mora spans and optional derived units extracted from reference audio.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReferenceMoraAlignment {
    /// Per-mora acoustic time spans aligned to the reference audio.
    pub mora_spans: Vec<MoraTimeSpan>,
    /// Full target mora/phoneme units derived directly from reference audio CTC decoding when text kana was unavailable.
    #[serde(default)]
    pub derived_mora_units: Option<Vec<DerivedMoraUnit>>,
}

/// Acoustic reading and Viterbi `H`/`L` pitch realization observed on a verified native reference clip.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReferenceRealization {
    /// Concatenated kana or phoneme reading decoded from the reference audio clip.
    pub reference_kana: String,
    /// Ordered mora/phoneme units produced by the native speaker on the reference clip.
    pub mora_units: Vec<DerivedMoraUnit>,
    /// Per-mora Viterbi `H`/`L` pitch states observed on the reference clip (`None` when unvoiced).
    pub pitch_levels: Vec<Option<PitchLevel>>,
}

/// Single mora pronunciation judgement evaluated against a target kana without storage or sync metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MoraJudgement {
    /// Expected target kana/mora.
    pub expected_kana: String,
    /// Recognized kana/mora, or `None` when recognition confidence was inconclusive.
    pub heard_kana: Option<String>,
    /// Scorer confidence in `0.0..=1.0`.
    pub confidence: f32,
}

impl MoraJudgement {
    /// Returns `true` when the recognized mora matches `expected_kana`.
    pub fn is_correct(&self) -> bool {
        self.heard_kana.as_deref() == Some(self.expected_kana.as_str())
    }

    /// Returns the recognized kana label or `"unknown"` when unclassifiable.
    pub fn heard_label(&self) -> &str {
        self.heard_kana.as_deref().unwrap_or("unknown")
    }
}

/// Input payload passed to a pluggable mora scorer implementation.
#[derive(Debug, Clone, PartialEq)]
pub struct MoraScoreRequest {
    /// Expected kana reading sequence for the utterance.
    pub target_kana_sequence: String,
    /// Whether the target reading represents a sentence rather than an isolated word.
    pub is_sentence: bool,
    /// Optional reference-derived mora/phoneme units overriding kana text segmentation when present.
    pub target_mora_units: Option<Vec<DerivedMoraUnit>>,
    /// Optional canonical G2P target generated by `jpreprocess` with phonemes, pitch, and timing flags.
    pub canonical_utterance: Option<CanonicalUtterance>,
    /// Trimmed mono or stereo user microphone recording.
    pub user_audio: DecodedAudio,
}

/// Aggregated output returned by a mora pronunciation scorer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MoraEvaluation {
    /// Per-mora classification judgements in target sequence order.
    pub attempts: Vec<MoraJudgement>,
    /// Overall mora clarity percentage in `0.0..=100.0`.
    pub mora_accuracy_percent: f32,
    /// Identifier of the scorer backend that produced this evaluation.
    pub scorer_name: String,
    /// Informational notes describing accepted allophones or devoiced morae.
    pub accepted_allophone_notes: Vec<String>,
    /// Free CTC-decoded Japanese phoneme tokens observed across the utterance.
    #[serde(default)]
    pub recognized_phonemes: Vec<String>,
    /// Per-mora acoustic time spans projected from CTC forced alignment.
    #[serde(default)]
    pub mora_spans: Vec<MoraTimeSpan>,
}

/// Frame-major CTC output logit matrix returned by a phoneme recognition backend.
#[derive(Debug, Clone, PartialEq)]
pub struct CtcLogitsMatrix {
    /// Number of acoustic time frames (`T`).
    pub frames: usize,
    /// Vocabulary size (`V`).
    pub vocab_size: usize,
    /// Row-major logits of length `frames * vocab_size`.
    pub logits: Vec<f32>,
    /// Ordered vocabulary symbols indexed by token ID (`0..vocab_size`).
    pub vocab: Vec<String>,
    /// Index of the CTC blank/pad token inside `vocab`.
    pub blank_id: usize,
}

impl CtcLogitsMatrix {
    /// Constructs a validated [`CtcLogitsMatrix`] checking dimensions and blank token bounds.
    pub fn new(
        frames: usize,
        vocab_size: usize,
        logits: Vec<f32>,
        vocab: Vec<String>,
        blank_id: usize,
    ) -> Result<Self> {
        if vocab_size == 0 {
            bail!("CTC vocabulary size must be greater than zero");
        }
        if vocab.len() != vocab_size {
            bail!(
                "CTC vocabulary length ({}) does not match vocab_size ({vocab_size})",
                vocab.len()
            );
        }
        if blank_id >= vocab_size {
            bail!("CTC blank token index ({blank_id}) is out of bounds for vocab_size ({vocab_size})");
        }
        let expected_len = frames
            .checked_mul(vocab_size)
            .ok_or_else(|| anyhow::anyhow!("CTC logit buffer dimensions overflowed usize"))?;
        if logits.len() != expected_len {
            bail!(
                "CTC logit buffer length ({}) does not match frames * vocab_size ({expected_len})",
                logits.len()
            );
        }
        Ok(Self {
            frames,
            vocab_size,
            logits,
            vocab,
            blank_id,
        })
    }
}

/// Structural phonetic challenge present in a Japanese word or sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PronunciationHazard {
    /// Geminate consonant (`っ` / *sokuon* stop closure).
    Sokuon,
    /// Long vowel continuation (`ー`, `おう`, `えい`, or doubled vowel).
    LongVowel,
    /// Multi-mora pitch contour with at least 3 voiced morae.
    MultiMoraPitch,
    /// Tricky mora (`ふ`, `つ`/`す`/`ず`, `ら`-row, devoiced `い`/`う`, or assimilated `ん`).
    TrickyMora,
    /// Deck-internal minimal pair (same reading with differing pitch accent, or length contrast).
    MinimalPair,
}

impl PronunciationHazard {
    /// Human-readable label for UI filters and summaries.
    pub fn label(self) -> &'static str {
        match self {
            Self::Sokuon => "Doubled Consonant (っ)",
            Self::LongVowel => "Long Vowel",
            Self::MultiMoraPitch => "Multi-Mora Pitch",
            Self::TrickyMora => "Tricky Mora",
            Self::MinimalPair => "Minimal Pair",
        }
    }

    /// Short badge label displayed on active practice cards.
    pub fn badge(self) -> &'static str {
        match self {
            Self::Sokuon => "っ Sokuon",
            Self::LongVowel => "ー Long Vowel",
            Self::MultiMoraPitch => "Pitch 3+",
            Self::TrickyMora => "Tricky Mora",
            Self::MinimalPair => "Minimal Pair",
        }
    }
}

/// Deterministic phonetic hazard summary and curriculum difficulty score for an utterance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PhoneticProfile {
    /// Distinct phonetic hazards detected in the utterance.
    #[serde(default)]
    pub hazards: Vec<PronunciationHazard>,
    /// Total canonical mora count.
    #[serde(default)]
    pub base_mora_count: usize,
    /// Number of voiced (non-devoiced, non-geminate) morae.
    #[serde(default)]
    pub voiced_mora_count: usize,
    /// Deterministic curriculum difficulty score (lower = introduced earlier).
    #[serde(default)]
    pub difficulty_score: u16,
    /// Whether this item participates in a deck-internal minimal pair contrast.
    #[serde(default)]
    pub is_minimal_pair: bool,
}

impl PhoneticProfile {
    /// Returns `true` when `hazard` is present in this profile.
    pub fn has_hazard(&self, hazard: PronunciationHazard) -> bool {
        self.hazards.contains(&hazard)
    }

    /// Returns `true` when this is a short (`<= 2` mora) baseline word with no phoneme/pitch hazards.
    pub fn is_basic_short_word(&self) -> bool {
        self.base_mora_count <= 2 && self.hazards.is_empty() && !self.is_minimal_pair
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::sample_time;

    #[test]
    fn pitch_analysis_validates_ranges_and_computes_accuracy() -> Result<()> {
        let analysis = PitchAnalysis::new(
            vec![Some(0.0), Some(3.0), None],
            vec![Some(-1.0), Some(2.5), None],
            1.4,
            14.5,
            135.0,
            210.0,
            sample_time(),
        )?;
        assert!((analysis.accuracy_percent() - 85.5).abs() < 0.001);

        assert!(
            PitchAnalysis::new(vec![], vec![], -0.1, 10.0, 120.0, 120.0, sample_time()).is_err()
        );
        assert!(
            PitchAnalysis::new(vec![], vec![], 0.5, 105.0, 120.0, 120.0, sample_time()).is_err()
        );
        assert!(
            PitchAnalysis::new(vec![], vec![], 0.5, 10.0, 0.0, 120.0, sample_time()).is_err()
        );
        Ok(())
    }

    #[test]
    fn ctc_logits_matrix_validates_dimensions() -> Result<()> {
        let matrix = CtcLogitsMatrix::new(
            2,
            3,
            vec![0.1, 0.2, 0.3, 0.4, 0.5, 0.6],
            vec!["PAD".to_string(), "a".to_string(), "i".to_string()],
            0,
        )?;
        assert_eq!(matrix.frames, 2);
        assert_eq!(matrix.vocab_size, 3);

        assert!(
            CtcLogitsMatrix::new(
                2,
                3,
                vec![0.1],
                vec!["PAD".into(), "a".into(), "i".into()],
                0
            )
            .is_err()
        );
        assert!(CtcLogitsMatrix::new(1, 2, vec![0.1, 0.2], vec!["PAD".into()], 0).is_err());
        assert!(
            CtcLogitsMatrix::new(1, 2, vec![0.1, 0.2], vec!["PAD".into(), "a".into()], 2).is_err()
        );
        Ok(())
    }

    #[test]
    fn phase_12_pitch_transition_and_mora_pitch_work() -> Result<()> {
        assert_eq!(PitchTransition::Start.label(), "Start");
        assert_eq!(PitchTransition::Rise.arrow(), "↗");
        assert_eq!(PitchTransition::Flat.arrow(), "→");
        assert_eq!(PitchTransition::Drop.arrow(), "↘");
        assert_eq!(PitchTransition::Unvoiced.label(), "Unvoiced");

        let base = PitchAnalysis::new(
            vec![Some(1.0), Some(-1.0)],
            vec![Some(0.8), Some(-0.8)],
            0.3,
            13.6,
            150.0,
            180.0,
            sample_time(),
        )?;
        assert!(base.mora_pitch.is_none());

        let mora_pitch = MoraPitchAnalysis {
            morae: vec![MoraPitchComparison {
                mora_index: 0,
                kana: "は".to_string(),
                reference_median_z: Some(1.0),
                user_median_z: Some(1.0),
                reference_median_semitones: Some(2.0),
                user_median_semitones: Some(1.0),
                reference_transition: PitchTransition::Start,
                user_transition: PitchTransition::Start,
                canonical_pitch: None,
                reference_pitch: None,
                user_pitch: None,
                transition_matched: true,
                note: None,
            }],
            transition_accuracy_percent: 100.0,
            drop_diagnosis: AccentDropDiagnosis::MatchedUnaccented,
            feedback_summary: "Pitch transitions matched.".to_string(),
        };

        assert!(
            base.clone()
                .with_mora_pitch(mora_pitch.clone(), 105.0)
                .is_err()
        );
        let with_mora = base.with_mora_pitch(mora_pitch, 8.2)?;
        assert!(with_mora.mora_pitch.is_some());
        assert!((with_mora.pitch_error_percent - 8.2).abs() < 1e-4);
        Ok(())
    }

    #[test]
    fn legacy_mora_evaluation_json_deserializes_with_defaults_and_ignores_sync_fields() -> Result<()> {
        let legacy_mora_json = r#"{"attempts":[{"event_id":"e1","device_id":"d1","card_id":42,"expected_kana":"つ","heard_kana":"つ","confidence":0.95,"recorded_at":"2026-11-26T12:00:00Z"}],"mora_accuracy_percent":100.0,"scorer_name":"test","accepted_allophone_notes":[]}"#;
        let eval: MoraEvaluation = serde_json::from_str(legacy_mora_json)?;
        assert!(eval.mora_spans.is_empty());
        assert!(eval.recognized_phonemes.is_empty());
        assert_eq!(eval.attempts.len(), 1);
        assert!(eval.attempts[0].is_correct());
        assert_eq!(eval.attempts[0].heard_label(), "つ");
        Ok(())
    }
}
