// SPDX-License-Identifier: MPL-2.0

use std::path::PathBuf;

use anyhow::{Result, bail};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use super::anki::FieldMapping;
use super::scoring::{FsrsRating, KanaStats, MoraAttempt, PracticeMode};

/// Independent FSRS scheduling state stored locally per Anki card ID.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FsrsCardState {
    /// Associated Anki card ID.
    pub card_id: i64,
    /// FSRS memory stability estimate in days.
    pub stability: f64,
    /// FSRS-7 fast stability trace in days.
    #[serde(default)]
    pub stability_fast: f64,
    /// FSRS item difficulty estimate.
    pub difficulty: f64,
    /// Days elapsed since the previous pronunciation review.
    pub elapsed_days: u32,
    /// Scheduled interval in days for the next review.
    pub scheduled_days: u32,
    /// Total number of pronunciation reviews completed.
    pub reps: u32,
    /// Number of times the card was rated `Again`.
    pub lapses: u32,
    /// Next due timestamp in UTC.
    pub due_at: DateTime<Utc>,
    /// Timestamp of the most recent pronunciation review.
    pub last_reviewed_at: Option<DateTime<Utc>>,
    /// Most recent FSRS rating applied to this card.
    pub last_rating: Option<FsrsRating>,
}

impl FsrsCardState {
    /// Creates an unseen pronunciation scheduling state due immediately.
    pub fn new_unseen(card_id: i64, now: DateTime<Utc>) -> Self {
        Self {
            card_id,
            stability: 0.0,
            stability_fast: 0.0,
            difficulty: 0.0,
            elapsed_days: 0,
            scheduled_days: 0,
            reps: 0,
            lapses: 0,
            due_at: now,
            last_reviewed_at: None,
            last_rating: None,
        }
    }

    /// Returns `true` when the card is due for practice at `now`.
    pub fn is_due(&self, now: DateTime<Utc>) -> bool {
        self.due_at <= now
    }
}

/// Configurable daily practice target measured in completed lessons, minutes, or legacy cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DailyGoal {
    /// Daily target number of completed adaptive Daily Lessons.
    Lessons(u32),
    /// Legacy daily target number of reviewed cards.
    Cards(u32),
    /// Daily target active practice duration in minutes.
    Minutes(u32),
}

impl Default for DailyGoal {
    fn default() -> Self {
        Self::Lessons(1)
    }
}

impl DailyGoal {
    /// Formats the daily goal for display in UI headers and settings.
    pub fn label(self) -> String {
        match self {
            Self::Lessons(count) => {
                if count == 1 {
                    "1 lesson / day".to_string()
                } else {
                    format!("{count} lessons / day")
                }
            }
            Self::Cards(count) => format!("{count} cards / day"),
            Self::Minutes(minutes) => format!("{minutes} min / day"),
        }
    }

    /// Returns the canonical kind identifier for database storage (`"Lessons"`, `"Cards"`, or `"Minutes"`).
    pub const fn kind_str(self) -> &'static str {
        match self {
            Self::Lessons(_) => "Lessons",
            Self::Cards(_) => "Cards",
            Self::Minutes(_) => "Minutes",
        }
    }

    /// Returns the numeric target value for this daily goal.
    pub const fn target_value(self) -> u32 {
        match self {
            Self::Lessons(count) => count,
            Self::Cards(count) => count,
            Self::Minutes(minutes) => minutes,
        }
    }

    /// Reconstructs a [`DailyGoal`] from persisted database columns.
    pub fn from_parts(kind: &str, value: u32) -> Result<Self> {
        match kind.trim() {
            "Lessons" => Ok(Self::Lessons(value)),
            "Cards" => Ok(Self::Cards(value)),
            "Minutes" => Ok(Self::Minutes(value)),
            other => bail!("Unknown daily goal kind '{other}'"),
        }
    }
}

/// Tracks consecutive practice days, daily goal progress, and lifetime sessions.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DailyStreak {
    /// Current consecutive days practiced.
    pub current_streak_days: u32,
    /// All-time longest consecutive day streak.
    pub longest_streak_days: u32,
    /// Total completed practice sessions.
    pub total_sessions: u64,
    /// Cards practiced on `last_practice_date`.
    pub cards_practiced_today: u32,
    /// Minutes practiced on `last_practice_date`.
    pub minutes_practiced_today: u32,
    /// Completed adaptive Daily Lessons on `last_practice_date`.
    #[serde(default)]
    pub lessons_completed_today: u32,
    /// Calendar date of the most recent practice activity.
    pub last_practice_date: Option<NaiveDate>,
    /// Active daily target used for progress tracking.
    pub daily_goal: DailyGoal,
}

impl DailyStreak {
    /// Reconciles daily goal and streak counters against the current local calendar date `today`.
    ///
    /// Resets daily counters when at least one calendar day has elapsed since `last_practice_date`,
    /// and breaks the active streak when more than one calendar day has elapsed. Returns `true`
    /// when any persisted field changed.
    pub fn refresh_for_date(&mut self, today: NaiveDate) -> bool {
        let Some(last_date) = self.last_practice_date else {
            let changed = self.current_streak_days != 0
                || self.cards_practiced_today != 0
                || self.minutes_practiced_today != 0
                || self.lessons_completed_today != 0;
            self.current_streak_days = 0;
            self.cards_practiced_today = 0;
            self.minutes_practiced_today = 0;
            self.lessons_completed_today = 0;
            return changed;
        };

        let elapsed_days = today.signed_duration_since(last_date).num_days();
        if elapsed_days <= 0 {
            return false;
        }

        let mut changed = false;
        if self.cards_practiced_today != 0 {
            self.cards_practiced_today = 0;
            changed = true;
        }
        if self.minutes_practiced_today != 0 {
            self.minutes_practiced_today = 0;
            changed = true;
        }
        if self.lessons_completed_today != 0 {
            self.lessons_completed_today = 0;
            changed = true;
        }
        if elapsed_days > 1 && self.current_streak_days != 0 {
            self.current_streak_days = 0;
            changed = true;
        }
        changed
    }

    /// Records a completed practice session for `date` and updates streak counters.
    pub fn record_practice(
        &mut self,
        date: NaiveDate,
        cards_completed: u32,
        minutes_spent: u32,
    ) {
        self.total_sessions = self.total_sessions.saturating_add(1);

        match self.last_practice_date {
            Some(prev_date) if date == prev_date => {
                self.cards_practiced_today =
                    self.cards_practiced_today.saturating_add(cards_completed);
                self.minutes_practiced_today =
                    self.minutes_practiced_today.saturating_add(minutes_spent);
            }
            Some(prev_date) if date.signed_duration_since(prev_date).num_days() == 1 => {
                self.current_streak_days = self.current_streak_days.saturating_add(1);
                self.cards_practiced_today = cards_completed;
                self.minutes_practiced_today = minutes_spent;
                self.lessons_completed_today = 0;
                self.last_practice_date = Some(date);
            }
            Some(prev_date) if date < prev_date => {}
            _ => {
                self.current_streak_days = 1;
                self.cards_practiced_today = cards_completed;
                self.minutes_practiced_today = minutes_spent;
                self.lessons_completed_today = 0;
                self.last_practice_date = Some(date);
            }
        }

        if self.current_streak_days > self.longest_streak_days {
            self.longest_streak_days = self.current_streak_days;
        }
    }

    /// Records a completed adaptive Daily Lesson for `date` and updates streak counters.
    pub fn record_lesson_completed(&mut self, date: NaiveDate, minutes_spent: u32) {
        self.total_sessions = self.total_sessions.saturating_add(1);

        match self.last_practice_date {
            Some(prev_date) if date == prev_date => {
                self.lessons_completed_today = self.lessons_completed_today.saturating_add(1);
                self.minutes_practiced_today =
                    self.minutes_practiced_today.saturating_add(minutes_spent);
            }
            Some(prev_date) if date.signed_duration_since(prev_date).num_days() == 1 => {
                self.current_streak_days = self.current_streak_days.saturating_add(1);
                self.lessons_completed_today = 1;
                self.cards_practiced_today = 0;
                self.minutes_practiced_today = minutes_spent;
                self.last_practice_date = Some(date);
            }
            Some(prev_date) if date < prev_date => {}
            _ => {
                self.current_streak_days = 1;
                self.lessons_completed_today = 1;
                self.cards_practiced_today = 0;
                self.minutes_practiced_today = minutes_spent;
                self.last_practice_date = Some(date);
            }
        }

        if self.current_streak_days > self.longest_streak_days {
            self.longest_streak_days = self.current_streak_days;
        }
    }

    /// Returns normalized daily goal completion ratio clamped to `0.0..=1.0`.
    pub fn goal_progress_ratio(&self) -> f32 {
        self.goal_progress_ratio_with_minutes(self.minutes_practiced_today)
    }

    /// Returns normalized daily goal completion ratio using `minutes_practiced_today`
    /// when tracking a time-based daily goal, clamped to `0.0..=1.0`.
    pub fn goal_progress_ratio_with_minutes(&self, minutes_practiced_today: u32) -> f32 {
        let (done, target) = match self.daily_goal {
            DailyGoal::Lessons(goal) => (self.lessons_completed_today, goal),
            DailyGoal::Cards(goal) => (self.cards_practiced_today, goal),
            DailyGoal::Minutes(goal) => (minutes_practiced_today, goal),
        };
        if target == 0 {
            return 1.0;
        }
        (done as f32 / target as f32).clamp(0.0, 1.0)
    }

    /// Formats today's daily goal fraction (e.g. `"1 / 1 lesson"` or `"5 / 15 min"`).
    pub fn goal_progress_label(&self) -> String {
        self.goal_progress_label_with_minutes(self.minutes_practiced_today)
    }

    /// Formats today's daily goal fraction using `minutes_practiced_today` when tracking
    /// a time-based daily goal.
    pub fn goal_progress_label_with_minutes(&self, minutes_practiced_today: u32) -> String {
        match self.daily_goal {
            DailyGoal::Lessons(target) => {
                let unit = if target == 1 { "lesson" } else { "lessons" };
                format!("{} / {} {unit}", self.lessons_completed_today, target)
            }
            DailyGoal::Cards(target) => {
                let unit = if target == 1 { "item" } else { "items" };
                format!("{} / {} {unit}", self.cards_practiced_today, target)
            }
            DailyGoal::Minutes(target) => {
                format!("{minutes_practiced_today} / {target} min")
            }
        }
    }

    /// Returns `true` when today's practice meets or exceeds `daily_goal`.
    pub fn is_daily_goal_met(&self) -> bool {
        match self.daily_goal {
            DailyGoal::Lessons(goal) => self.lessons_completed_today >= goal,
            DailyGoal::Cards(goal) => self.cards_practiced_today >= goal,
            DailyGoal::Minutes(goal) => self.minutes_practiced_today >= goal,
        }
    }
}

/// Persisted review session record stored in Kotodama's local SQLite database.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReviewLogEntry {
    /// SQLite row identifier (`None` before insertion).
    pub id: Option<i64>,
    /// Client-generated UUID identifying this review event across synced devices.
    #[serde(default)]
    pub event_id: Option<String>,
    /// Persistent UUID of the device that recorded this review.
    #[serde(default)]
    pub device_id: Option<String>,
    /// Associated Anki card ID.
    pub card_id: i64,
    /// Name of the Anki deck containing this card.
    pub deck_name: String,
    /// Target Japanese word or expression.
    pub word: String,
    /// Target kana reading.
    pub kana: String,
    /// Practice mode used during this review.
    pub practice_mode: PracticeMode,
    /// Mora clarity percentage (`0.0..=100.0`) when evaluated.
    pub mora_accuracy_percent: Option<f32>,
    /// Pitch accent error percentage (`0.0..=100.0`) when evaluated.
    pub pitch_error_percent: Option<f32>,
    /// Mean semitone DTW distance when pitch contour was analyzed.
    pub dtw_distance: Option<f32>,
    /// Combined numeric score percentage (`0.0..=100.0`).
    pub combined_score_percent: f32,
    /// Rating suggested automatically from score thresholds.
    pub recommended_rating: FsrsRating,
    /// Final FSRS rating persisted (either recommended or manual override).
    pub applied_rating: FsrsRating,
    /// Whether the user manually overrode the automated rating.
    pub was_manual_override: bool,
    /// Active drill duration in milliseconds.
    pub duration_ms: u64,
    /// UTC timestamp when the review was recorded.
    pub reviewed_at: DateTime<Utc>,
}

/// Per-review pitch accent error log record used for history views and exports.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PitchErrorLogEntry {
    /// Identifier of the parent [`ReviewLogEntry`].
    pub review_id: i64,
    /// Client-generated UUID of the parent [`ReviewLogEntry`].
    #[serde(default)]
    pub event_id: Option<String>,
    /// Persistent UUID of the device that recorded the parent review.
    #[serde(default)]
    pub device_id: Option<String>,
    /// Associated Anki card ID.
    pub card_id: i64,
    /// Name of the Anki deck containing this card.
    pub deck_name: String,
    /// Target Japanese word or expression.
    pub word: String,
    /// Target kana reading.
    pub kana: String,
    /// Pitch accent error percentage (`0.0..=100.0`).
    pub pitch_error_percent: f32,
    /// Mean semitone DTW distance between reference and user contours.
    pub dtw_distance: f32,
    /// UTC timestamp when the review was recorded.
    pub reviewed_at: DateTime<Utc>,
}

/// Daily aggregated accuracy summary point for analytics time-series charts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DailyAccuracyPoint {
    /// UTC calendar date of the aggregated reviews.
    pub date: NaiveDate,
    /// Total reviews completed on `date`.
    pub review_count: u64,
    /// Average mora clarity percentage across reviews with mora scores.
    pub avg_mora_accuracy_percent: Option<f32>,
    /// Average pitch accent error percentage across reviews with pitch scores.
    pub avg_pitch_error_percent: Option<f32>,
    /// Average combined score percentage across all reviews on `date`.
    pub avg_combined_score_percent: f32,
}

/// Outcome returned after applying an FSRS review transition to a card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FsrsSchedulingOutcome {
    /// Card FSRS state prior to this review.
    pub previous_state: FsrsCardState,
    /// Updated card FSRS state after applying `applied_rating`.
    pub next_state: FsrsCardState,
    /// Automated rating recommended by score thresholds.
    pub recommended_rating: FsrsRating,
    /// Final rating applied to the FSRS memory model.
    pub applied_rating: FsrsRating,
    /// Whether `applied_rating` differed from `recommended_rating` via manual override.
    pub was_manual_override: bool,
    /// Prospective scheduled intervals in days for `[Again, Hard, Good, Easy]`.
    pub preview_intervals_days: [u32; 4],
}

/// Complete JSON export snapshot of Kotodama's local pronunciation database.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportBundle {
    /// UTC timestamp when this export snapshot was generated.
    pub exported_at: DateTime<Utc>,
    /// Kotodama application version that produced the export.
    pub app_version: String,
    /// Persisted daily streak and goal progress.
    pub streak: DailyStreak,
    /// Full chronological pronunciation review history.
    pub review_history: Vec<ReviewLogEntry>,
    /// Aggregated per-kana clarity and substitution matrix.
    pub kana_stats: Vec<KanaStats>,
    /// Pitch accent error log entries across reviewed cards.
    pub pitch_error_logs: Vec<PitchErrorLogEntry>,
    /// Independent FSRS scheduling states per Anki card ID.
    pub fsrs_states: Vec<FsrsCardState>,
}

/// Summary report describing the CSV files written to an export directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CsvExportReport {
    /// Output path of the review history CSV file.
    pub reviews_path: PathBuf,
    /// Output path of the per-kana confusion matrix CSV file.
    pub kana_confusion_path: PathBuf,
    /// Output path of the pitch accent error log CSV file.
    pub pitch_errors_path: PathBuf,
    /// Number of review log data rows exported.
    pub review_rows: usize,
    /// Number of kana confusion data rows exported.
    pub kana_rows: usize,
    /// Number of pitch error data rows exported.
    pub pitch_rows: usize,
}

/// Aggregated per-card pitch accent error summary and recent trend samples.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CardPitchSummary {
    /// Associated Anki card ID.
    pub card_id: i64,
    /// Name of the Anki deck containing this card.
    pub deck_name: String,
    /// Target Japanese word or expression.
    pub word: String,
    /// Target kana reading.
    pub kana: String,
    /// Number of pitch-scored reviews recorded for this card.
    pub review_count: u64,
    /// Most recent pitch accent error percentage (`0.0..=100.0`).
    pub latest_pitch_error_percent: f32,
    /// Mean pitch accent error percentage across all recorded reviews.
    pub average_pitch_error_percent: f32,
    /// Lowest (best) pitch accent error percentage achieved on this card.
    pub best_pitch_error_percent: f32,
    /// Mean semitone DTW distance from the most recent review.
    pub latest_dtw_distance: f32,
    /// UTC timestamp of the most recent pitch-scored review.
    pub last_reviewed_at: DateTime<Utc>,
    /// Chronological oldest-to-newest pitch error % samples (up to the last 12 reviews).
    pub recent_errors: Vec<f32>,
}

impl CardPitchSummary {
    /// Formats a concise human-readable label for pitch history lists.
    pub fn display_label(&self) -> String {
        super::format_card_display_label(self.card_id, &self.word, &self.kana)
    }

    /// Returns the net change in pitch error percentage across `recent_errors` (`latest - earliest`), or `None` with fewer than 2 samples.
    pub fn trend_delta_percent(&self) -> Option<f32> {
        let first = self.recent_errors.first().copied()?;
        let last = self.recent_errors.last().copied()?;
        if self.recent_errors.len() < 2 {
            return None;
        }
        Some(last - first)
    }
}

/// Bundle combining an append-only review log entry and its associated mora attempts for sync.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncReviewEvent {
    /// Parent review log record carrying a client-generated `event_id` and `device_id`.
    pub review: ReviewLogEntry,
    /// Child mora attempts belonging to `review`.
    pub mora_attempts: Vec<MoraAttempt>,
}

/// Summary report returned after idempotently merging remote review events into SQLite.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewMergeReport {
    /// Number of new review log events inserted.
    pub inserted_reviews: usize,
    /// Number of incoming review events skipped because their `event_id` was already present.
    pub duplicate_reviews_skipped: usize,
    /// Number of new mora attempt events inserted.
    pub inserted_mora_attempts: usize,
    /// Number of incoming mora attempts skipped because their `event_id` was already present.
    pub duplicate_attempts_skipped: usize,
    /// Number of distinct Anki cards whose FSRS states were deterministically replayed.
    pub replayed_cards: usize,
}

/// Last-Write-Wins (LWW) sync record for a per-deck card exclusion or tombstone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LwwExclusionRecord {
    /// Owning Anki deck name.
    pub deck_name: String,
    /// Excluded (or restored when `deleted` is `true`) Anki card ID.
    pub card_id: i64,
    /// Cached display label for the excluded card.
    pub display_label: String,
    /// Millisecond Unix timestamp of the last local modification.
    pub updated_at_ms: i64,
    /// Tombstone flag (`true` means the card exclusion was removed/restored).
    pub deleted: bool,
}

/// Last-Write-Wins (LWW) sync record for a per-deck field mapping or tombstone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LwwFieldMappingRecord {
    /// Owning Anki deck name.
    pub deck_name: String,
    /// Mapped Anki note fields for `deck_name`.
    pub field_mapping: FieldMapping,
    /// Millisecond Unix timestamp of the last local modification.
    pub updated_at_ms: i64,
    /// Tombstone flag (`true` means the saved mapping was deleted).
    pub deleted: bool,
}

/// Last-Write-Wins (LWW) sync record for a persisted key-value application setting or tombstone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LwwSettingRecord {
    /// Unique setting key identifier.
    pub setting_key: String,
    /// JSON-serialized setting payload.
    pub value_json: String,
    /// Millisecond Unix timestamp of the last local modification.
    pub updated_at_ms: i64,
    /// Tombstone flag (`true` means the setting entry was deleted).
    pub deleted: bool,
}

/// Summary of an LWW table merge operation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LwwMergeOutcome {
    /// Number of incoming records applied because they were new or newer.
    pub applied: usize,
    /// Number of incoming records ignored because local state was newer or equal.
    pub skipped_stale: usize,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::sample_time;

    #[test]
    fn fsrs_card_state_new_unseen_is_due() {
        let now = sample_time();
        let state = FsrsCardState::new_unseen(7, now);
        assert!(state.is_due(now));
    }

    #[test]
    fn daily_goal_from_parts_round_trips() -> Result<()> {
        for goal in [DailyGoal::Cards(15), DailyGoal::Minutes(10)] {
            assert_eq!(
                DailyGoal::from_parts(goal.kind_str(), goal.target_value())?,
                goal
            );
        }
        assert!(DailyGoal::from_parts("Hours", 1).is_err());
        Ok(())
    }

    #[test]
    fn daily_streak_updates_consecutive_same_day_and_gap_resets() {
        let mut streak = DailyStreak {
            daily_goal: DailyGoal::Cards(10),
            ..DailyStreak::default()
        };
        let day1 = NaiveDate::from_ymd_opt(2026, 11, 24).unwrap_or(NaiveDate::MIN);
        let day2 = NaiveDate::from_ymd_opt(2026, 11, 25).unwrap_or(NaiveDate::MIN);
        let day5 = NaiveDate::from_ymd_opt(2026, 11, 28).unwrap_or(NaiveDate::MIN);

        streak.record_practice(day1, 4, 3);
        assert_eq!(streak.current_streak_days, 1);
        assert_eq!(streak.cards_practiced_today, 4);
        assert!(!streak.is_daily_goal_met());

        streak.record_practice(day1, 6, 4);
        assert_eq!(streak.current_streak_days, 1);
        assert_eq!(streak.cards_practiced_today, 10);
        assert!(streak.is_daily_goal_met());
        assert!((streak.goal_progress_ratio() - 1.0).abs() < 0.001);

        streak.record_practice(day2, 5, 2);
        assert_eq!(streak.current_streak_days, 2);
        assert_eq!(streak.longest_streak_days, 2);
        assert_eq!(streak.cards_practiced_today, 5);

        streak.record_practice(day5, 3, 2);
        assert_eq!(streak.current_streak_days, 1);
        assert_eq!(streak.longest_streak_days, 2);
        assert_eq!(streak.total_sessions, 4);
    }

    #[test]
    fn daily_streak_refresh_resets_daily_goal_next_day_and_breaks_streak_after_missed_day() {
        let mut streak = DailyStreak::default();
        let day1 = NaiveDate::from_ymd_opt(2026, 11, 24).unwrap_or(NaiveDate::MIN);
        let day2 = NaiveDate::from_ymd_opt(2026, 11, 25).unwrap_or(NaiveDate::MIN);
        let day4 = NaiveDate::from_ymd_opt(2026, 11, 27).unwrap_or(NaiveDate::MIN);

        assert!(!streak.refresh_for_date(day1));

        streak.record_practice(day1, 8, 5);
        assert!(!streak.refresh_for_date(day1));
        assert_eq!(streak.cards_practiced_today, 8);
        assert_eq!(streak.minutes_practiced_today, 5);
        assert_eq!(streak.current_streak_days, 1);

        assert!(streak.refresh_for_date(day2));
        assert_eq!(streak.cards_practiced_today, 0);
        assert_eq!(streak.minutes_practiced_today, 0);
        assert_eq!(streak.current_streak_days, 1);
        assert_eq!(streak.longest_streak_days, 1);
        assert!(!streak.refresh_for_date(day2));

        streak.record_practice(day2, 1, 0);
        assert_eq!(streak.current_streak_days, 2);
        assert_eq!(streak.longest_streak_days, 2);

        assert!(streak.refresh_for_date(day4));
        assert_eq!(streak.cards_practiced_today, 0);
        assert_eq!(streak.minutes_practiced_today, 0);
        assert_eq!(streak.current_streak_days, 0);
        assert_eq!(streak.longest_streak_days, 2);
        assert_eq!(streak.total_sessions, 2);
    }

    #[test]
    fn phase_4_scoring_and_export_models_round_trip_json() -> Result<()> {
        let now = sample_time();
        let state = FsrsCardState::new_unseen(42, now);
        assert!((state.stability_fast - 0.0).abs() < f64::EPSILON);

        let bundle = ExportBundle {
            exported_at: now,
            app_version: "0.4.0".to_string(),
            streak: DailyStreak::default(),
            review_history: vec![ReviewLogEntry {
                id: Some(1),
                event_id: None,
                device_id: None,
                card_id: 42,
                deck_name: "Core 2k".to_string(),
                word: "靴".to_string(),
                kana: "くつ".to_string(),
                practice_mode: PracticeMode::CombinedShadowing,
                mora_accuracy_percent: Some(90.0),
                pitch_error_percent: Some(8.5),
                dtw_distance: Some(0.51),
                combined_score_percent: 90.75,
                recommended_rating: FsrsRating::Easy,
                applied_rating: FsrsRating::Good,
                was_manual_override: true,
                duration_ms: 1200,
                reviewed_at: now,
            }],
            kana_stats: vec![KanaStats::new("つ")],
            pitch_error_logs: vec![PitchErrorLogEntry {
                review_id: 1,
                event_id: None,
                device_id: None,
                card_id: 42,
                deck_name: "Core 2k".to_string(),
                word: "靴".to_string(),
                kana: "くつ".to_string(),
                pitch_error_percent: 8.5,
                dtw_distance: 0.51,
                reviewed_at: now,
            }],
            fsrs_states: vec![state],
        };

        let encoded = serde_json::to_string(&bundle)?;
        let decoded: ExportBundle = serde_json::from_str(&encoded)?;
        assert_eq!(bundle, decoded);

        let csv_report = CsvExportReport {
            reviews_path: PathBuf::from("/tmp/reviews.csv"),
            kana_confusion_path: PathBuf::from("/tmp/kana.csv"),
            pitch_errors_path: PathBuf::from("/tmp/pitch.csv"),
            review_rows: 1,
            kana_rows: 1,
            pitch_rows: 1,
        };
        assert_eq!(csv_report.review_rows, 1);
        Ok(())
    }

    #[test]
    fn card_pitch_summary_display_label_and_trend_delta() {
        let mut summary = CardPitchSummary {
            card_id: 7,
            deck_name: "Core 2k".to_string(),
            word: "橋".to_string(),
            kana: "はし".to_string(),
            review_count: 1,
            latest_pitch_error_percent: 24.0,
            average_pitch_error_percent: 24.0,
            best_pitch_error_percent: 24.0,
            latest_dtw_distance: 1.2,
            last_reviewed_at: sample_time(),
            recent_errors: vec![],
        };
        assert_eq!(summary.display_label(), "橋 (はし)");
        assert_eq!(summary.trend_delta_percent(), None);

        summary.recent_errors = vec![24.0];
        assert_eq!(summary.trend_delta_percent(), None);

        summary.recent_errors = vec![30.0, 22.0, 14.5];
        let delta = summary
            .trend_delta_percent()
            .expect("multi-sample pitch history should yield delta");
        assert!((delta - (-15.5)).abs() < 1e-5);

        let same_kana = CardPitchSummary {
            word: "みず".to_string(),
            kana: "みず".to_string(),
            ..summary.clone()
        };
        assert_eq!(same_kana.display_label(), "みず");

        let blank_card = CardPitchSummary {
            word: "  ".to_string(),
            kana: "".to_string(),
            ..summary
        };
        assert_eq!(blank_card.display_label(), "Card #7");
    }
}
