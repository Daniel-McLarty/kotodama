// SPDX-License-Identifier: MPL-2.0

use chrono::{DateTime, NaiveDate, Utc};
use kotodama_scoring::models::PlaybackSpeed;
use serde::{Deserialize, Serialize};

use super::audio::{
    DEFAULT_MIC_INPUT_GAIN, MicLevelSnapshot, default_mic_input_gain,
    default_vad_rms_threshold,
};
use super::scoring::{KanaStats, ScoreThresholds};
use super::storage::{
    CardPitchSummary, DailyAccuracyPoint, DailyGoal, DailyStreak, PitchErrorLogEntry,
};
use super::sync::{DEFAULT_LAN_SYNC_PORT, default_lan_sync_port};

/// Top-level navigation tabs in the Kotodama desktop interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NavTab {
    /// Active pronunciation practice modes (Mora, Pitch, and Shadowing).
    Practice,
    /// Built-in phonetics micro-lessons and interactive kana/mora pronunciation chart.
    Learn,
    /// Daily streaks, accuracy trends, per-kana mistakes, and data exports.
    Dashboard,
    /// Deck sync, audio calibration, VAD, playback speed, daily goal, and FSRS settings.
    Settings,
}

impl NavTab {
    /// Ordered list of all primary navigation tabs.
    pub const ALL: [Self; 4] = [Self::Dashboard, Self::Practice, Self::Learn, Self::Settings];

    /// Short display label for navigation buttons.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Practice => "Practice",
            Self::Learn => "Learn",
            Self::Dashboard => "Dashboard",
            Self::Settings => "Settings",
        }
    }

    /// Brief contextual subtitle describing the active view.
    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::Practice => "Follow your daily lesson or jump into focused listening and speaking drills.",
            Self::Learn => "Explore pitch patterns, mora rhythm, and every Japanese sound with recordings from your deck.",
            Self::Dashboard => "Track your learning path, lesson streak, skill mastery, and tricky sounds.",
            Self::Settings => "Manage your Anki deck, microphone calibration, playback speed, and local sync.",
        }
    }
}

/// User-selected theme preference controlling Light/Dark appearance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ThemePreference {
    /// Follow the operating system's current light or dark appearance.
    #[default]
    System,
    /// Force Kotodama's warm cream Light palette.
    Light,
    /// Force Kotodama's warm charcoal/espresso Dark palette.
    Dark,
}

impl ThemePreference {
    /// Ordered list of all selectable theme preferences.
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    /// Short display label for UI controls.
    pub const fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    /// Cycles to the next preference in `System -> Light -> Dark -> System` order.
    pub const fn cycle_next(self) -> Self {
        match self {
            Self::System => Self::Light,
            Self::Light => Self::Dark,
            Self::Dark => Self::System,
        }
    }

    /// Resolves this preference into a concrete [`ResolvedTheme`] given the OS dark-mode flag.
    pub const fn resolve(self, system_is_dark: Option<bool>) -> ResolvedTheme {
        match self {
            Self::System => match system_is_dark {
                Some(true) => ResolvedTheme::Dark,
                Some(false) | None => ResolvedTheme::Light,
            },
            Self::Light => ResolvedTheme::Light,
            Self::Dark => ResolvedTheme::Dark,
        }
    }
}

/// Concrete Light or Dark color scheme currently rendered by the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ResolvedTheme {
    /// Warm cream and soft slate light appearance.
    Light,
    /// Warm charcoal and espresso dark appearance.
    Dark,
}

impl ResolvedTheme {
    /// Human-readable name of the resolved color scheme.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    /// Returns `true` when the active appearance is Dark mode.
    #[cfg(test)]
    pub const fn is_dark(self) -> bool {
        matches!(self, Self::Dark)
    }
}

/// User-configurable ergonomics, audio, and scheduling settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppSettings {
    /// Color-scheme preference (`System`, `Light`, or `Dark`).
    #[serde(default)]
    pub theme_preference: ThemePreference,
    /// Automatically stop microphone capture after trailing VAD silence.
    pub auto_stop_vad: bool,
    /// Duration of trailing silence in milliseconds before auto-stopping recording.
    pub vad_silence_ms: u64,
    /// Minimum RMS speech threshold used by VAD silence detection and calibration.
    #[serde(default = "default_vad_rms_threshold")]
    pub vad_rms_threshold: f32,
    /// Software microphone input gain multiplier applied prior to VAD and scoring (`0.25..=3.0`).
    #[serde(default = "default_mic_input_gain")]
    pub mic_input_gain: f32,
    /// Optional preferred microphone device name (`None` uses the system default).
    #[serde(default)]
    pub preferred_input_device: Option<String>,
    /// Reference playback speed setting.
    pub playback_speed: PlaybackSpeed,
    /// Hide target text until after recording finishes.
    pub blind_mode: bool,
    /// Daily practice cap target.
    pub daily_goal: DailyGoal,
    /// Score-to-FSRS rating threshold configuration.
    pub score_thresholds: ScoreThresholds,
    /// Automatically check the connected Anki source for new learned cards on launch.
    #[serde(default)]
    pub auto_sync_deck_on_launch: bool,
    /// Enable the local WiFi sync HTTP/mDNS host in Desktop Settings.
    #[serde(default)]
    pub lan_sync_enabled: bool,
    /// Preferred TCP port for the local WiFi sync server.
    #[serde(default = "default_lan_sync_port")]
    pub lan_sync_port: u16,
    /// Optional custom host display name advertised during LAN sync pairing.
    #[serde(default)]
    pub lan_sync_host_name: Option<String>,
    /// Include basic 1-2 mora words (with no sentence audio or phonetic hazards) in the default queue.
    #[serde(default)]
    pub include_basic_short_words: bool,
    /// Optional personalized FSRS weights computed from the user's local review history.
    #[serde(default)]
    pub fsrs_custom_weights: Option<Vec<f32>>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme_preference: ThemePreference::default(),
            auto_stop_vad: true,
            vad_silence_ms: 1000,
            vad_rms_threshold: default_vad_rms_threshold(),
            mic_input_gain: DEFAULT_MIC_INPUT_GAIN,
            preferred_input_device: None,
            playback_speed: PlaybackSpeed::Normal,
            blind_mode: false,
            daily_goal: DailyGoal::default(),
            score_thresholds: ScoreThresholds::default(),
            auto_sync_deck_on_launch: false,
            lan_sync_enabled: false,
            lan_sync_port: DEFAULT_LAN_SYNC_PORT,
            lan_sync_host_name: None,
            include_basic_short_words: false,
            fsrs_custom_weights: None,
        }
    }
}

/// Visual severity level for non-fatal, dismissible user notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ErrorSeverity {
    /// Non-blocking caution such as audio quality flags or preview notices.
    Warning,
    /// Recoverable operation failure such as a missing file or unplugged microphone.
    Error,
}

/// Dismissible notification toast surfaced in the UI for recoverable errors.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppErrorToast {
    /// Unique identifier used to dismiss individual toasts.
    pub id: u64,
    /// Short headline summarizing what went wrong.
    pub title: String,
    /// Friendly explanation of the recoverable error.
    pub message: String,
    /// Optional actionable next step for the user.
    pub recovery_hint: Option<String>,
    /// Visual severity styling level.
    pub severity: ErrorSeverity,
    /// UTC timestamp when the toast was created.
    pub occurred_at: DateTime<Utc>,
}

impl AppErrorToast {
    fn new(
        id: u64,
        title: impl Into<String>,
        message: impl Into<String>,
        recovery_hint: Option<String>,
        severity: ErrorSeverity,
        occurred_at: DateTime<Utc>,
    ) -> Self {
        Self {
            id,
            title: title.into(),
            message: message.into(),
            recovery_hint,
            severity,
            occurred_at,
        }
    }

    /// Creates an error-severity dismissible toast.
    pub fn error(
        id: u64,
        title: impl Into<String>,
        message: impl Into<String>,
        recovery_hint: Option<String>,
        occurred_at: DateTime<Utc>,
    ) -> Self {
        Self::new(
            id,
            title,
            message,
            recovery_hint,
            ErrorSeverity::Error,
            occurred_at,
        )
    }

    /// Creates a warning-severity dismissible toast.
    pub fn warning(
        id: u64,
        title: impl Into<String>,
        message: impl Into<String>,
        recovery_hint: Option<String>,
        occurred_at: DateTime<Utc>,
    ) -> Self {
        Self::new(
            id,
            title,
            message,
            recovery_hint,
            ErrorSeverity::Warning,
            occurred_at,
        )
    }
}

/// Identifies which reference audio clip on a card is targeted during practice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PracticeTargetClip {
    /// Practice against the card's isolated word audio clip.
    Word,
    /// Practice against the card's example sentence audio clip.
    Sentence,
}

impl PracticeTargetClip {
    /// Human-readable label for the selected reference clip button.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Word => "Word Audio",
            Self::Sentence => "Sentence Audio",
        }
    }
}

/// Visual beat state during the pre-recording Combined Shadowing countdown.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadowingCountdownState {
    /// Number of countdown beats remaining (`1..=total_beats`).
    pub beats_remaining: u8,
    /// Total number of countdown beats before recording begins.
    pub total_beats: u8,
    /// Progress across the entire countdown normalized to `0.0..=1.0`.
    pub beat_progress: f32,
}

impl ShadowingCountdownState {
    /// Computes the countdown beat state for `elapsed_ms`, or `None` once the countdown completes.
    pub fn from_elapsed_ms(
        elapsed_ms: u64,
        total_beats: u8,
        beat_duration_ms: u64,
    ) -> Option<Self> {
        if total_beats == 0 || beat_duration_ms == 0 {
            return None;
        }
        let total_ms = u64::from(total_beats).saturating_mul(beat_duration_ms);
        if elapsed_ms >= total_ms {
            return None;
        }
        let completed_beats = (elapsed_ms / beat_duration_ms) as u8;
        let beats_remaining = total_beats.saturating_sub(completed_beats).max(1);
        let beat_progress = (elapsed_ms as f32 / total_ms as f32).clamp(0.0, 1.0);
        Some(Self {
            beats_remaining,
            total_beats,
            beat_progress,
        })
    }
}

/// Aggregated metrics displayed at the end of a practice session.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PracticeSessionSummary {
    /// Total cards rated and persisted during this session.
    pub cards_completed: u32,
    /// Total active session duration in milliseconds.
    pub session_duration_ms: u64,
    /// Mean combined score percentage across evaluated cards in this session.
    pub average_score_percent: Option<f32>,
    /// Mean mora clarity percentage across mora-scored cards in this session.
    pub average_mora_accuracy_percent: Option<f32>,
    /// Mean pitch accent error percentage across pitch-scored cards in this session.
    pub average_pitch_error_percent: Option<f32>,
    /// Whether the user's configured daily goal cap was reached during this session.
    pub daily_cap_reached: bool,
    /// Number of cards whose FSRS rating was manually overridden.
    pub override_count: u32,
}

/// Logical keyboard shortcut action supported on the Practice screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PracticeShortcutAction {
    /// Play the current item's reference audio (`Space`).
    PlayReference,
    /// Start or stop microphone recording (`R`) — active only in Speaking steps.
    ToggleRecord,
    /// Play back the user's most recent recorded take (`T`) — active only in Speaking steps.
    PlayUserTake,
    /// Select a multiple-choice listening option (`1`–`4`, zero-based `0..4`).
    SelectChoice(usize),
    /// Toggle Blind / Audio-Only card text hiding (`B`).
    ToggleBlindMode,
    /// Toggle between `0.75x` slow and `1.0x` normal playback speed (`S`).
    TogglePlaybackSpeed,
    /// Advance to the next step in the active lesson (`Enter`).
    ContinueStep,
    /// Stop an active recording or cancel an active countdown (`Esc`).
    CancelActive,
}

/// Semantic visual state for mora chips in Mora Purity and Combined Shadowing views.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MoraChipTone {
    /// Neutral ungraded target mora chip.
    Neutral,
    /// Target mora matched a valid realization.
    Clear,
    /// Target mora was substituted or classified as unknown.
    Mistake,
}

/// Deck readiness counts passed into the Practice view.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PracticeDeckStatus {
    /// Whether an Anki deck is configured in the workspace.
    pub has_deck: bool,
    /// Number of active non-excluded learned cards ready for practice.
    pub active_card_count: usize,
    /// Number of excluded cards skipped for the active deck.
    pub excluded_card_count: usize,
}

/// Live microphone telemetry snapshot passed into the Practice view.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PracticeMicViewState {
    /// Whether Practice microphone capture is currently active.
    pub is_recording: bool,
    /// Most recent microphone level snapshot.
    pub mic_level: MicLevelSnapshot,
    /// Elapsed milliseconds in the active recording session.
    pub elapsed_ms: u64,
}

/// Time window used to filter trend charts on the Analytics Dashboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum DashboardTimeRange {
    /// Displays the most recent 7 calendar days including today.
    Last7Days,
    /// Displays the most recent 30 calendar days including today.
    #[default]
    Last30Days,
    /// Displays the complete recorded practice history.
    AllTime,
}

impl DashboardTimeRange {
    /// Ordered list of all dashboard time-range options.
    pub const ALL: [Self; 3] = [Self::Last7Days, Self::Last30Days, Self::AllTime];

    /// Short human-readable label for dashboard filter pills.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Last7Days => "7 Days",
            Self::Last30Days => "30 Days",
            Self::AllTime => "All Time",
        }
    }

    /// Maximum number of calendar days included in this range, or `None` for all history.
    pub const fn max_days(self) -> Option<i64> {
        match self {
            Self::Last7Days => Some(7),
            Self::Last30Days => Some(30),
            Self::AllTime => None,
        }
    }
}

/// Sort order applied to the per-kana clarity breakdown list on the Dashboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum KanaSortOrder {
    /// Orders kana with the lowest accuracy percentage first for targeted drilling.
    #[default]
    LowestAccuracy,
    /// Orders kana with the highest total attempt counts first.
    MostPracticed,
    /// Orders kana lexicographically by character.
    Alphabetical,
}

impl KanaSortOrder {
    /// Ordered list of all kana sorting options.
    pub const ALL: [Self; 3] = [
        Self::LowestAccuracy,
        Self::MostPracticed,
        Self::Alphabetical,
    ];

    /// Short human-readable label for kana sort pills.
    pub const fn label(self) -> &'static str {
        match self {
            Self::LowestAccuracy => "Lowest Accuracy",
            Self::MostPracticed => "Most Practiced",
            Self::Alphabetical => "Kana Order",
        }
    }
}

/// Complete analytics snapshot loaded from SQLite for the Dashboard view.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DashboardSnapshot {
    /// Persisted daily streak and goal completion counters.
    pub streak: DailyStreak,
    /// Total number of pronunciation reviews recorded in SQLite.
    pub total_reviews: u64,
    /// Mean mora clarity percentage across all reviews with mora scores.
    pub overall_mora_accuracy_percent: Option<f32>,
    /// Mean pitch accent error percentage across all reviews with pitch scores.
    pub overall_pitch_error_percent: Option<f32>,
    /// Number of distinct kana with recorded clarity statistics.
    pub tracked_kana_count: usize,
    /// Daily aggregated accuracy and pitch error time-series sorted chronologically.
    pub daily_series: Vec<DailyAccuracyPoint>,
    /// Per-kana clarity and confusion statistics across all recorded mora attempts.
    pub kana_stats: Vec<KanaStats>,
    /// Per-card pitch accent error summaries sorted by highest recent error first.
    pub card_pitch_summaries: Vec<CardPitchSummary>,
    /// Detailed per-review pitch error logs ordered newest first.
    pub pitch_error_logs: Vec<PitchErrorLogEntry>,
    /// Sync-safe Learner Skill Profile tracking rolling mastery and sentence length ceiling.
    #[serde(default)]
    pub skill_profile: super::LearnerSkillProfile,
}

impl DashboardSnapshot {
    /// Returns `true` when no review, kana, or pitch history has been recorded yet.
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.total_reviews == 0
            && self.kana_stats.is_empty()
            && self.pitch_error_logs.is_empty()
    }

    /// Returns daily time-series points falling within `range` relative to `today`.
    pub fn filtered_series(
        &self,
        range: DashboardTimeRange,
        today: NaiveDate,
    ) -> Vec<&DailyAccuracyPoint> {
        match range.max_days() {
            Some(days) => {
                let cutoff = today - chrono::Duration::days(days.saturating_sub(1));
                self.daily_series
                    .iter()
                    .filter(|point| point.date >= cutoff)
                    .collect()
            }
            None => self.daily_series.iter().collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use anyhow::Result;

    use super::*;

    #[test]
    fn nav_tab_has_three_tabs_without_setup() {
        assert_eq!(
            NavTab::ALL,
            [
                NavTab::Dashboard,
                NavTab::Practice,
                NavTab::Learn,
                NavTab::Settings
            ]
        );
    }

    #[test]
    fn theme_preference_resolves_and_cycles_deterministically() {
        assert_eq!(ThemePreference::default(), ThemePreference::System);
        assert_eq!(ThemePreference::System.resolve(Some(true)), ResolvedTheme::Dark);
        assert_eq!(ThemePreference::System.resolve(Some(false)), ResolvedTheme::Light);
        assert_eq!(ThemePreference::System.resolve(None), ResolvedTheme::Light);
        assert_eq!(ThemePreference::Light.resolve(Some(true)), ResolvedTheme::Light);
        assert_eq!(ThemePreference::Dark.resolve(Some(false)), ResolvedTheme::Dark);

        assert_eq!(ThemePreference::System.cycle_next(), ThemePreference::Light);
        assert_eq!(ThemePreference::Light.cycle_next(), ThemePreference::Dark);
        assert_eq!(ThemePreference::Dark.cycle_next(), ThemePreference::System);
        assert!(ResolvedTheme::Dark.is_dark());
        assert!(!ResolvedTheme::Light.is_dark());
    }

    #[test]
    fn serde_round_trip_preserves_settings() -> Result<()> {
        let settings = AppSettings {
            theme_preference: ThemePreference::Dark,
            auto_stop_vad: false,
            vad_silence_ms: 1200,
            vad_rms_threshold: 0.04,
            mic_input_gain: 1.75,
            preferred_input_device: Some("Studio USB Mic".to_string()),
            playback_speed: PlaybackSpeed::Slow,
            blind_mode: true,
            daily_goal: DailyGoal::Minutes(15),
            score_thresholds: ScoreThresholds::default(),
            auto_sync_deck_on_launch: true,
            lan_sync_enabled: true,
            lan_sync_port: 49123,
            lan_sync_host_name: Some("Studio Desktop".to_string()),
            include_basic_short_words: true,
            fsrs_custom_weights: None,
        };
        let encoded = serde_json::to_string(&settings)?;
        let decoded: AppSettings = serde_json::from_str(&encoded)?;
        assert_eq!(settings, decoded);
        assert!((decoded.playback_speed.multiplier() - 0.75).abs() < 0.001);

        let legacy_json = r#"{
            "auto_stop_vad": true,
            "vad_silence_ms": 1000,
            "playback_speed": "Normal",
            "blind_mode": false,
            "daily_goal": { "Cards": 10 },
            "score_thresholds": { "hard_min": 50.0, "good_min": 75.0, "easy_min": 90.0 }
        }"#;
        let migrated: AppSettings = serde_json::from_str(legacy_json)?;
        assert_eq!(migrated.theme_preference, ThemePreference::System);
        assert!((migrated.vad_rms_threshold - 0.025).abs() < 1e-6);
        assert!((migrated.mic_input_gain - DEFAULT_MIC_INPUT_GAIN).abs() < 1e-6);
        assert!(!migrated.auto_sync_deck_on_launch);
        assert_eq!(migrated.preferred_input_device, None);
        assert!(!migrated.lan_sync_enabled);
        assert_eq!(migrated.lan_sync_port, DEFAULT_LAN_SYNC_PORT);
        assert_eq!(migrated.lan_sync_host_name, None);
        Ok(())
    }

    #[test]
    fn phase_5_practice_models_validate_countdown_and_clip_labels() {
        assert_eq!(PracticeTargetClip::Word.label(), "Word Audio");
        assert_eq!(PracticeTargetClip::Sentence.label(), "Sentence Audio");

        assert_eq!(ShadowingCountdownState::from_elapsed_ms(0, 0, 500), None);
        assert_eq!(ShadowingCountdownState::from_elapsed_ms(0, 3, 0), None);

        let beat_3 = ShadowingCountdownState::from_elapsed_ms(0, 3, 500)
            .expect("0ms should start at beat 3");
        assert_eq!(beat_3.beats_remaining, 3);
        assert_eq!(beat_3.total_beats, 3);
        assert!((beat_3.beat_progress - 0.0).abs() < 1e-6);

        let beat_2 = ShadowingCountdownState::from_elapsed_ms(500, 3, 500)
            .expect("500ms should transition to beat 2");
        assert_eq!(beat_2.beats_remaining, 2);
        assert!((beat_2.beat_progress - (1.0 / 3.0)).abs() < 1e-4);

        let beat_1 = ShadowingCountdownState::from_elapsed_ms(1499, 3, 500)
            .expect("1499ms should remain on beat 1");
        assert_eq!(beat_1.beats_remaining, 1);

        assert_eq!(ShadowingCountdownState::from_elapsed_ms(1500, 3, 500), None);
        assert_eq!(ShadowingCountdownState::from_elapsed_ms(2200, 3, 500), None);
    }

    #[test]
    fn phase_6_dashboard_models_filter_series_and_options() {
        assert_eq!(DashboardTimeRange::default(), DashboardTimeRange::Last30Days);
        assert_eq!(DashboardTimeRange::Last7Days.label(), "7 Days");
        assert_eq!(DashboardTimeRange::Last7Days.max_days(), Some(7));
        assert_eq!(DashboardTimeRange::Last30Days.max_days(), Some(30));
        assert_eq!(DashboardTimeRange::AllTime.max_days(), None);

        assert_eq!(KanaSortOrder::default(), KanaSortOrder::LowestAccuracy);
        assert_eq!(KanaSortOrder::MostPracticed.label(), "Most Practiced");
        assert_eq!(KanaSortOrder::Alphabetical.label(), "Kana Order");

        let empty_snap = DashboardSnapshot::default();
        assert!(empty_snap.is_empty());

        let today = NaiveDate::from_ymd_opt(2026, 11, 27).unwrap_or(NaiveDate::MIN);
        let snap = DashboardSnapshot {
            total_reviews: 3,
            daily_series: vec![
                DailyAccuracyPoint {
                    date: today - chrono::Duration::days(40),
                    review_count: 1,
                    avg_mora_accuracy_percent: Some(70.0),
                    avg_pitch_error_percent: Some(25.0),
                    avg_combined_score_percent: 72.5,
                },
                DailyAccuracyPoint {
                    date: today - chrono::Duration::days(10),
                    review_count: 2,
                    avg_mora_accuracy_percent: Some(80.0),
                    avg_pitch_error_percent: Some(18.0),
                    avg_combined_score_percent: 81.0,
                },
                DailyAccuracyPoint {
                    date: today - chrono::Duration::days(2),
                    review_count: 3,
                    avg_mora_accuracy_percent: Some(88.0),
                    avg_pitch_error_percent: Some(12.0),
                    avg_combined_score_percent: 88.0,
                },
            ],
            ..DashboardSnapshot::default()
        };
        assert!(!snap.is_empty());
        assert_eq!(snap.filtered_series(DashboardTimeRange::Last7Days, today).len(), 1);
        assert_eq!(snap.filtered_series(DashboardTimeRange::Last30Days, today).len(), 2);
        assert_eq!(snap.filtered_series(DashboardTimeRange::AllTime, today).len(), 3);
    }
}
