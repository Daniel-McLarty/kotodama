// SPDX-License-Identifier: MPL-2.0

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Result, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::audio::DecodedAudio;

/// Available pronunciation drill modes in Kotodama.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PracticeMode {
    /// Focuses on isolated kana/mora articulation clarity.
    MoraPurity,
    /// Compares normalized pitch contour against reference audio via DTW.
    PitchAccent,
    /// Combines countdown shadowing with simultaneous mora and pitch scoring.
    CombinedShadowing,
}

impl PracticeMode {
    /// Ordered list of all practice modes.
    pub const ALL: [Self; 3] = [
        Self::MoraPurity,
        Self::PitchAccent,
        Self::CombinedShadowing,
    ];

    /// Display name for the practice mode.
    pub const fn label(self) -> &'static str {
        match self {
            Self::MoraPurity => "Mora Purity",
            Self::PitchAccent => "Pitch Accent",
            Self::CombinedShadowing => "Combined Shadowing",
        }
    }

    /// Short description displayed in the practice mode selector card.
    pub const fn short_description(self) -> &'static str {
        match self {
            Self::MoraPurity => "Isolate individual kana clarity and spot subtle consonant/vowel swaps.",
            Self::PitchAccent => "Match normalized F0 pitch curves against native audio with DTW.",
            Self::CombinedShadowing => "Shadow full sentences after a countdown with combined mora + pitch grading.",
        }
    }

    /// Returns the canonical database string representation for this practice mode.
    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::MoraPurity => "MoraPurity",
            Self::PitchAccent => "PitchAccent",
            Self::CombinedShadowing => "CombinedShadowing",
        }
    }

    /// Parses a [`PracticeMode`] from its canonical database string representation.
    pub fn from_db_str(raw: &str) -> Result<Self> {
        match raw.trim() {
            "MoraPurity" => Ok(Self::MoraPurity),
            "PitchAccent" => Ok(Self::PitchAccent),
            "CombinedShadowing" => Ok(Self::CombinedShadowing),
            other => bail!("Unknown practice mode '{other}'"),
        }
    }
}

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

/// Single mora pronunciation attempt evaluated against a target kana.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MoraAttempt {
    /// Client-generated UUID identifying this attempt across synced devices.
    #[serde(default)]
    pub event_id: Option<String>,
    /// Persistent UUID of the device that recorded this attempt.
    #[serde(default)]
    pub device_id: Option<String>,
    /// Identifier of the practiced Anki card.
    pub card_id: i64,
    /// Expected target kana/mora.
    pub expected_kana: String,
    /// Recognized kana/mora, or `None` when recognition confidence was inconclusive.
    pub heard_kana: Option<String>,
    /// Scorer confidence in `0.0..=1.0`.
    pub confidence: f32,
    /// Timestamp when the attempt was recorded.
    pub recorded_at: DateTime<Utc>,
}

impl MoraAttempt {
    /// Returns `true` when the recognized mora matches `expected_kana`.
    pub fn is_correct(&self) -> bool {
        self.heard_kana.as_deref() == Some(self.expected_kana.as_str())
    }

    /// Returns the recognized kana label or `"unknown"` when unclassifiable.
    pub fn heard_label(&self) -> &str {
        self.heard_kana.as_deref().unwrap_or("unknown")
    }
}

/// Aggregated confusion count and percentage for a specific mispronounced kana.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KanaMistakeEntry {
    /// Kana label (or `"unknown"`) heard instead of the target kana.
    pub heard_kana: String,
    /// Number of times this substitution occurred.
    pub count: u64,
    /// Share of total attempts for the target kana (`0.0..=100.0`).
    pub percentage: f32,
}

/// Cumulative pronunciation clarity statistics for a single target kana.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KanaStats {
    /// Target kana character or mora.
    pub kana: String,
    /// Total recorded attempts for this kana.
    pub total_attempts: u64,
    /// Number of attempts matching `kana`.
    pub correct_attempts: u64,
    /// Frequency map of confused outputs (`heard_kana` or `"unknown"`) to counts.
    pub mistake_counts: BTreeMap<String, u64>,
}

impl KanaStats {
    /// Initializes empty clarity statistics for a target kana.
    pub fn new(kana: impl Into<String>) -> Self {
        Self {
            kana: kana.into(),
            total_attempts: 0,
            correct_attempts: 0,
            mistake_counts: BTreeMap::new(),
        }
    }

    /// Incorporates a [`MoraAttempt`] into accuracy and confusion counters.
    pub fn record_attempt(&mut self, attempt: &MoraAttempt) {
        self.total_attempts = self.total_attempts.saturating_add(1);
        if attempt.is_correct() {
            self.correct_attempts = self.correct_attempts.saturating_add(1);
        } else {
            let label = attempt.heard_label().to_string();
            let entry = self.mistake_counts.entry(label).or_insert(0);
            *entry = entry.saturating_add(1);
        }
    }

    /// Returns accuracy percentage in `0.0..=100.0` (returns `0.0` when there are no attempts).
    pub fn accuracy_percent(&self) -> f32 {
        if self.total_attempts == 0 {
            return 0.0;
        }
        (self.correct_attempts as f32 / self.total_attempts as f32) * 100.0
    }

    /// Returns up to `limit` most frequent mistakes sorted descending by count.
    pub fn top_mistakes(&self, limit: usize) -> Vec<KanaMistakeEntry> {
        if self.total_attempts == 0 || limit == 0 {
            return Vec::new();
        }
        let mut entries: Vec<(&str, u64)> = self
            .mistake_counts
            .iter()
            .map(|(heard_kana, &count)| (heard_kana.as_str(), count))
            .collect();

        entries.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(right.0)));
        entries.truncate(limit);

        let total = self.total_attempts as f32;
        entries
            .into_iter()
            .map(|(heard_kana, count)| KanaMistakeEntry {
                heard_kana: heard_kana.to_string(),
                count,
                percentage: (count as f32 / total) * 100.0,
            })
            .collect()
    }

    /// Formats a human-readable clarity and top-5 mistake summary for UI display.
    pub fn format_breakdown(&self) -> String {
        if self.total_attempts == 0 {
            return format!("{}: no attempts yet", self.kana);
        }

        let accuracy = self.accuracy_percent().round() as u64;
        let mistakes = self.top_mistakes(5);
        if mistakes.is_empty() {
            return format!("{}: {}% correct", self.kana, accuracy);
        }

        let formatted_mistakes: Vec<String> = mistakes
            .into_iter()
            .map(|entry| format!("{}% {}", entry.percentage.round() as u64, entry.heard_kana))
            .collect();

        format!(
            "{}: {}% correct — {}",
            self.kana,
            accuracy,
            formatted_mistakes.join(", ")
        )
    }
}

/// FSRS review ratings supported for manual override and automated score mapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FsrsRating {
    /// Pronunciation needs immediate re-drilling.
    Again,
    /// Pronunciation passed with notable mora or pitch errors.
    Hard,
    /// Pronunciation was clear and natural.
    Good,
    /// Pronunciation closely matched native clarity and pitch.
    Easy,
}

impl FsrsRating {
    /// All FSRS ratings in shortcut order (`1` through `4`).
    pub const ALL: [Self; 4] = [Self::Again, Self::Hard, Self::Good, Self::Easy];

    /// Keyboard shortcut key assigned to this rating.
    pub const fn shortcut_key(self) -> char {
        match self {
            Self::Again => '1',
            Self::Hard => '2',
            Self::Good => '3',
            Self::Easy => '4',
        }
    }

    /// Human-readable label for buttons and history logs.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Again => "Again",
            Self::Hard => "Hard",
            Self::Good => "Good",
            Self::Easy => "Easy",
        }
    }

    /// Returns the canonical database string representation for this FSRS rating.
    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::Again => "Again",
            Self::Hard => "Hard",
            Self::Good => "Good",
            Self::Easy => "Easy",
        }
    }

    /// Parses an [`FsrsRating`] from its canonical database string representation.
    pub fn from_db_str(raw: &str) -> Result<Self> {
        match raw.trim() {
            "Again" => Ok(Self::Again),
            "Hard" => Ok(Self::Hard),
            "Good" => Ok(Self::Good),
            "Easy" => Ok(Self::Easy),
            other => bail!("Unknown FSRS rating '{other}'"),
        }
    }
}

/// Configurable percentage thresholds mapping combined practice scores to FSRS ratings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScoreThresholds {
    /// Minimum score percentage required for [`FsrsRating::Hard`].
    pub hard_min: f32,
    /// Minimum score percentage required for [`FsrsRating::Good`].
    pub good_min: f32,
    /// Minimum score percentage required for [`FsrsRating::Easy`].
    pub easy_min: f32,
}

impl Default for ScoreThresholds {
    fn default() -> Self {
        Self::balanced()
    }
}

impl ScoreThresholds {
    /// Returns lenient score thresholds (`40% / 65% / 85%`) suited for early shadowing practice.
    pub const fn lenient() -> Self {
        Self {
            hard_min: 40.0,
            good_min: 65.0,
            easy_min: 85.0,
        }
    }

    /// Returns balanced default score thresholds (`50% / 75% / 90%`).
    pub const fn balanced() -> Self {
        Self {
            hard_min: 50.0,
            good_min: 75.0,
            easy_min: 90.0,
        }
    }

    /// Returns strict score thresholds (`60% / 80% / 92%`) for precision drilling.
    pub const fn strict() -> Self {
        Self {
            hard_min: 60.0,
            good_min: 80.0,
            easy_min: 92.0,
        }
    }

    /// Validates that thresholds are finite, ordered, and within `0.0..=100.0`.
    pub fn validate(&self) -> Result<()> {
        if !self.hard_min.is_finite() || !self.good_min.is_finite() || !self.easy_min.is_finite() {
            bail!("Score thresholds must be finite percentages");
        }
        if self.hard_min < 0.0 || self.easy_min > 100.0 {
            bail!("Score thresholds must stay within 0.0..=100.0");
        }
        if !(self.hard_min < self.good_min && self.good_min < self.easy_min) {
            bail!("Score thresholds must strictly increase: hard_min < good_min < easy_min");
        }
        Ok(())
    }

    /// Maps a numeric score percentage (`0.0..=100.0`) to an [`FsrsRating`].
    pub fn rate_score(&self, score_percent: f32) -> FsrsRating {
        if score_percent >= self.easy_min {
            FsrsRating::Easy
        } else if score_percent >= self.good_min {
            FsrsRating::Good
        } else if score_percent >= self.hard_min {
            FsrsRating::Hard
        } else {
            FsrsRating::Again
        }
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

/// Forced-alignment mora spans and observed dominant CTC phonemes extracted from reference audio.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReferenceMoraAlignment {
    /// Per-mora acoustic time spans aligned to the reference audio.
    pub mora_spans: Vec<MoraTimeSpan>,
    /// Dominant non-blank CTC phoneme sequence observed within each mora span of the reference audio.
    pub observed_mora_phonemes: Vec<Vec<String>>,
    /// Full target mora/phoneme units derived directly from reference audio CTC decoding when text kana was unavailable.
    #[serde(default)]
    pub derived_mora_units: Option<Vec<DerivedMoraUnit>>,
}

/// Input payload passed to a pluggable mora scorer implementation.
#[derive(Debug, Clone, PartialEq)]
pub struct MoraScoreRequest {
    /// Identifier of the Anki card being evaluated.
    pub card_id: i64,
    /// Expected kana reading sequence for the utterance.
    pub target_kana_sequence: String,
    /// Whether the target reading represents a sentence rather than an isolated word.
    pub is_sentence: bool,
    /// Optional dominant phoneme realizations observed in the reference audio per mora.
    pub reference_mora_phonemes: Option<Vec<Vec<String>>>,
    /// Optional reference-derived mora/phoneme units overriding kana text segmentation when present.
    pub target_mora_units: Option<Vec<DerivedMoraUnit>>,
    /// Optional canonical G2P target generated by `jpreprocess` with phonemes, pitch, and timing flags.
    pub canonical_utterance: Option<CanonicalUtterance>,
    /// Trimmed mono or stereo user microphone recording.
    pub user_audio: DecodedAudio,
    /// UTC timestamp when the recording was captured.
    pub recorded_at: DateTime<Utc>,
}

/// Aggregated output returned by a mora pronunciation scorer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MoraEvaluation {
    /// Per-mora classification attempts in target sequence order.
    pub attempts: Vec<MoraAttempt>,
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

/// Combined pronunciation score breakdown and recommended FSRS rating for a review.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CombinedScoreBreakdown {
    /// Practice mode used to weight mora and pitch metrics.
    pub mode: PracticeMode,
    /// Mora clarity percentage (`0.0..=100.0`) when applicable.
    pub mora_accuracy_percent: Option<f32>,
    /// Pitch contour accuracy percentage (`0.0..=100.0`) when applicable.
    pub pitch_accuracy_percent: Option<f32>,
    /// Pitch accent error percentage (`0.0..=100.0`) when applicable.
    pub pitch_error_percent: Option<f32>,
    /// Weighted combined score percentage (`0.0..=100.0`).
    pub combined_score_percent: f32,
    /// Automated FSRS rating recommended from `combined_score_percent`.
    pub recommended_rating: FsrsRating,
}

/// Resolved target kana sequence for mora scoring on a card's active clip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoraTargetResolution {
    /// Scorable kana sequence ready for mora segmentation and CTC scoring.
    Ready {
        /// Target kana string (word reading or sentence reading).
        kana: String,
        /// Whether this reading represents the example sentence rather than the base word.
        is_sentence: bool,
        /// Canonical G2P analysis from `jpreprocess` when available.
        canonical: Option<CanonicalUtterance>,
    },
    /// Sentence clip lacks full kana/furigana text and must derive target morae from reference audio via HuBERT CTC.
    DeriveFromReferenceAudio {
        /// Raw example sentence text displayed alongside the derived CTC morae.
        sentence_text: String,
    },
}

/// Complete pronunciation evaluation produced after recording a practice take.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PracticeEvaluationResult {
    /// Identifier of the evaluated Anki card.
    pub card_id: i64,
    /// Practice mode under which the recording was scored.
    pub mode: PracticeMode,
    /// Mora clarity evaluation when applicable to the mode.
    pub mora_evaluation: Option<MoraEvaluation>,
    /// Pitch contour DTW comparison when applicable to the mode.
    pub pitch_analysis: Option<PitchAnalysis>,
    /// Combined numeric score and automated FSRS rating recommendation.
    pub breakdown: CombinedScoreBreakdown,
    /// Active drill duration in milliseconds.
    pub duration_ms: u64,
    /// UTC timestamp when evaluation finished.
    pub evaluated_at: DateTime<Utc>,
}

/// Metadata describing a local ONNX Japanese phoneme CTC recognition model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhonemeModelSpec {
    /// Hugging Face repository or canonical identifier for the model.
    pub model_id: String,
    /// User-facing display name for Settings and status banners.
    pub display_name: String,
    /// Upstream open-source license identifier (e.g., `Apache-2.0`).
    pub license: String,
    /// Approximate download size in megabytes.
    pub expected_size_mb: u32,
}

/// Live progress snapshot reported while downloading local ONNX phoneme model assets.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhonemeModelDownloadProgress {
    /// Cumulative bytes written so far across all downloaded files.
    pub bytes_downloaded: u64,
    /// Expected total bytes for the active download when reported by `Content-Length`.
    pub total_bytes: Option<u64>,
    /// Name of the file currently being fetched.
    pub current_file: String,
    /// Number of files finished so far.
    pub completed_files: usize,
    /// Total number of model files required for local inference.
    pub total_files: usize,
}

impl PhonemeModelDownloadProgress {
    /// Returns normalized download progress clamped to `0.0..=1.0`.
    pub fn progress_ratio(&self) -> f32 {
        match self.total_bytes {
            Some(total) if total > 0 => (self.bytes_downloaded as f32 / total as f32).clamp(0.0, 1.0),
            _ if self.total_files > 0 => {
                (self.completed_files as f32 / self.total_files as f32).clamp(0.0, 1.0)
            }
            _ => 0.0,
        }
    }
}

/// Availability state of the local Japanese phoneme CTC ONNX model.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PhonemeModelStatus {
    /// Model files have not been downloaded to the local cache yet.
    #[default]
    NotDownloaded,
    /// Model files are currently downloading into the local cache.
    Downloading(PhonemeModelDownloadProgress),
    /// Model files are cached locally and ready for offline ONNX inference.
    Ready {
        /// Identifier of the cached phoneme model.
        model_id: String,
        /// Directory containing `model_q4.onnx`, `vocab.json`, and `preprocessor_config.json`.
        cache_dir: PathBuf,
        /// Combined size on disk in bytes across cached model files.
        size_bytes: u64,
    },
    /// Model download or loading failed with a recoverable explanation.
    Error {
        /// Human-readable description of what failed.
        message: String,
        /// Whether the failure indicates an offline or unreachable network condition.
        is_offline: bool,
    },
}

impl PhonemeModelStatus {
    /// Returns `true` when the phoneme model is cached and ready for inference.
    pub const fn is_ready(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }

    /// Returns `true` while a model download is actively running.
    pub const fn is_downloading(&self) -> bool {
        matches!(self, Self::Downloading(_))
    }

    /// Returns normalized progress in `0.0..=1.0` (`1.0` when `Ready`, `0.0` when idle/errored).
    #[cfg(test)]
    pub fn progress_ratio(&self) -> f32 {
        match self {
            Self::Ready { .. } => 1.0,
            Self::Downloading(progress) => progress.progress_ratio(),
            Self::NotDownloaded | Self::Error { .. } => 0.0,
        }
    }

    /// Returns a concise status badge string suitable for UI pills.
    pub const fn status_badge(&self) -> &'static str {
        match self {
            Self::NotDownloaded => "Not Downloaded",
            Self::Downloading(_) => "Downloading",
            Self::Ready { .. } => "Ready (Offline)",
            Self::Error {
                is_offline: true, ..
            } => "Offline",
            Self::Error {
                is_offline: false, ..
            } => "Error",
        }
    }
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
    fn kana_stats_computes_accuracy_and_top_five_breakdown() {
        let mut stats = KanaStats::new("つ");
        assert_eq!(stats.format_breakdown(), "つ: no attempts yet");

        let now = sample_time();
        for _ in 0..82 {
            stats.record_attempt(&MoraAttempt {
                event_id: None,
                device_id: None,
                card_id: 1,
                expected_kana: "つ".to_string(),
                heard_kana: Some("つ".to_string()),
                confidence: 0.95,
                recorded_at: now,
            });
        }
        for (heard, count) in [
            (None, 6),
            (Some("す"), 5),
            (Some("ず"), 4),
            (Some("すう"), 3),
        ] {
            for _ in 0..count {
                stats.record_attempt(&MoraAttempt {
                    event_id: None,
                    device_id: None,
                    card_id: 1,
                    expected_kana: "つ".to_string(),
                    heard_kana: heard.map(str::to_string),
                    confidence: 0.4,
                    recorded_at: now,
                });
            }
        }

        assert_eq!(stats.total_attempts, 100);
        assert!((stats.accuracy_percent() - 82.0).abs() < 0.01);
        assert_eq!(
            stats.format_breakdown(),
            "つ: 82% correct — 6% unknown, 5% す, 4% ず, 3% すう"
        );
    }

    #[test]
    fn kana_stats_top_mistakes_truncates_to_limit() {
        let mut stats = KanaStats::new("さ");
        let now = sample_time();
        for (idx, label) in ["ざ", "た", "しゃ", "ち", "か", "は"].iter().enumerate() {
            for _ in 0..=(idx + 1) {
                stats.record_attempt(&MoraAttempt {
                    event_id: None,
                    device_id: None,
                    card_id: 2,
                    expected_kana: "さ".to_string(),
                    heard_kana: Some((*label).to_string()),
                    confidence: 0.5,
                    recorded_at: now,
                });
            }
        }
        let top_five = stats.top_mistakes(5);
        assert_eq!(top_five.len(), 5);
        assert_eq!(top_five[0].heard_kana, "は");
        assert_eq!(top_five[4].heard_kana, "た");
    }

    #[test]
    fn score_thresholds_validate_and_rate_scores() -> Result<()> {
        let thresholds = ScoreThresholds::default();
        thresholds.validate()?;

        assert_eq!(thresholds.rate_score(95.0), FsrsRating::Easy);
        assert_eq!(thresholds.rate_score(78.0), FsrsRating::Good);
        assert_eq!(thresholds.rate_score(55.0), FsrsRating::Hard);
        assert_eq!(thresholds.rate_score(49.9), FsrsRating::Again);

        let invalid = ScoreThresholds {
            hard_min: 80.0,
            good_min: 75.0,
            easy_min: 90.0,
        };
        assert!(invalid.validate().is_err());

        for preset in [
            ScoreThresholds::lenient(),
            ScoreThresholds::balanced(),
            ScoreThresholds::strict(),
        ] {
            preset.validate()?;
        }
        assert_eq!(ScoreThresholds::default(), ScoreThresholds::balanced());
        Ok(())
    }

    #[test]
    fn practice_mode_and_fsrs_rating_db_round_trips() -> Result<()> {
        for mode in PracticeMode::ALL {
            assert_eq!(PracticeMode::from_db_str(mode.as_db_str())?, mode);
        }
        assert!(PracticeMode::from_db_str("UnknownMode").is_err());

        for rating in FsrsRating::ALL {
            assert_eq!(FsrsRating::from_db_str(rating.as_db_str())?, rating);
        }
        assert!(FsrsRating::from_db_str("Perfect").is_err());
        Ok(())
    }

    #[test]
    fn phase_8_phoneme_model_status_and_ctc_logits_validate() -> Result<()> {
        let progress = PhonemeModelDownloadProgress {
            bytes_downloaded: 31_500_000,
            total_bytes: Some(63_000_000),
            current_file: "model_q4.onnx".to_string(),
            completed_files: 2,
            total_files: 3,
        };
        assert!((progress.progress_ratio() - 0.5).abs() < 1e-4);

        let fallback_progress = PhonemeModelDownloadProgress {
            bytes_downloaded: 500,
            total_bytes: None,
            current_file: "vocab.json".to_string(),
            completed_files: 1,
            total_files: 3,
        };
        assert!((fallback_progress.progress_ratio() - (1.0 / 3.0)).abs() < 1e-4);

        let idle = PhonemeModelStatus::default();
        assert!(!idle.is_ready());
        assert!(!idle.is_downloading());
        assert_eq!(idle.status_badge(), "Not Downloaded");

        let downloading = PhonemeModelStatus::Downloading(progress);
        assert!(downloading.is_downloading());
        assert_eq!(downloading.status_badge(), "Downloading");
        assert!((downloading.progress_ratio() - 0.5).abs() < 1e-4);

        let ready = PhonemeModelStatus::Ready {
            model_id: "air-air/japanese-hubert-base-phoneme-ctc-v4-ONNX".to_string(),
            cache_dir: PathBuf::from("/tmp/models"),
            size_bytes: 63_000_000,
        };
        assert!(ready.is_ready());
        assert_eq!(ready.status_badge(), "Ready (Offline)");
        assert!((ready.progress_ratio() - 1.0).abs() < 1e-6);

        let offline = PhonemeModelStatus::Error {
            message: "No network".to_string(),
            is_offline: true,
        };
        assert_eq!(offline.status_badge(), "Offline");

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
    fn phase_12_pitch_transition_mora_pitch_and_serde_defaults_work() -> Result<()> {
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

        let legacy_mora_json = r#"{"attempts":[],"mora_accuracy_percent":100.0,"scorer_name":"test","accepted_allophone_notes":[]}"#;
        let eval: MoraEvaluation = serde_json::from_str(legacy_mora_json)?;
        assert!(eval.mora_spans.is_empty());
        assert!(eval.recognized_phonemes.is_empty());
        Ok(())
    }
}
