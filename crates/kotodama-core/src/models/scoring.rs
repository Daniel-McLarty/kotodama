// SPDX-License-Identifier: MPL-2.0

use std::collections::BTreeMap;

use anyhow::{Result, bail};
use chrono::{DateTime, Utc};
pub use kotodama_scoring::models::{
    CanonicalUtterance, MoraEvaluation, MoraJudgement, PhoneticProfile, PitchAnalysis,
    PronunciationHazard,
};
use serde::{Deserialize, Serialize};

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

/// Targeted drill filter for Practice sessions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum PracticeFocus {
    /// Standard due FSRS pronunciation queue.
    #[default]
    AllDue,
    /// Cards containing doubled consonants (`っ` / *sokuon*).
    DoubledConsonants,
    /// Cards containing long vowels (*chōon* `ー`, `おう`, `えい`, doubled vowels).
    LongVowels,
    /// Cards participating in deck-internal pitch or length minimal pairs.
    PitchMinimalPairs,
    /// Cards containing tricky morae (`ふ`, `つ`/`す`/`ず`, `ら`-row, devoiced `い`/`う`, `ん`).
    TrickyMorae,
    /// Cards containing the learner's weakest kana from `KanaStats`.
    WeakestKana,
}

impl PracticeFocus {
    /// Ordered list of all practice focus options.
    pub const ALL: [Self; 6] = [
        Self::AllDue,
        Self::DoubledConsonants,
        Self::LongVowels,
        Self::PitchMinimalPairs,
        Self::TrickyMorae,
        Self::WeakestKana,
    ];

    /// Human-readable label for the Practice Focus selector.
    pub const fn label(self) -> &'static str {
        match self {
            Self::AllDue => "All Due",
            Self::DoubledConsonants => "Doubled Consonants (っ)",
            Self::LongVowels => "Long Vowels",
            Self::PitchMinimalPairs => "Minimal Pairs",
            Self::TrickyMorae => "Tricky Morae",
            Self::WeakestKana => "Weakest Kana",
        }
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
    /// Converts a pure [`MoraJudgement`] into a storage- and sync-ready [`MoraAttempt`].
    pub fn from_judgement(
        judgement: &MoraJudgement,
        card_id: i64,
        recorded_at: DateTime<Utc>,
    ) -> Self {
        Self {
            event_id: None,
            device_id: None,
            card_id,
            expected_kana: judgement.expected_kana.clone(),
            heard_kana: judgement.heard_kana.clone(),
            confidence: judgement.confidence,
            recorded_at,
        }
    }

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

    /// Numeric FSRS rating (`1` = Again, `2` = Hard, `3` = Good, `4` = Easy).
    pub const fn as_u32(self) -> u32 {
        match self {
            Self::Again => 1,
            Self::Hard => 2,
            Self::Good => 3,
            Self::Easy => 4,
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
    /// Concise pattern, rhythm, and loudness coaching cues for this take.
    #[serde(default)]
    pub coaching_cues: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::sample_time;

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
    fn mora_attempt_from_judgement_populates_storage_fields() {
        let now = sample_time();
        let judgement = MoraJudgement {
            expected_kana: "つ".to_string(),
            heard_kana: Some("す".to_string()),
            confidence: 0.42,
        };
        let attempt = MoraAttempt::from_judgement(&judgement, 99, now);
        assert_eq!(attempt.card_id, 99);
        assert_eq!(attempt.expected_kana, "つ");
        assert_eq!(attempt.heard_kana.as_deref(), Some("す"));
        assert!((attempt.confidence - 0.42).abs() < 1e-6);
        assert_eq!(attempt.recorded_at, now);
        assert!(attempt.event_id.is_none());
        assert!(attempt.device_id.is_none());
    }
}
