// SPDX-License-Identifier: MPL-2.0

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use kotodama_core::models::{
    AnkiCard, AnkiCollectionSummary, AnkiRawNote, CsvExportReport, DailyStreak, DashboardSnapshot,
    DashboardTimeRange, DecodedAudio, DeckConfig, DeckSyncReport, FsrsCardState, FsrsRating,
    FsrsSchedulingOutcome, ImportProgress, InputDeviceInfo, KanaSortOrder, NavTab, PairedDevice,
    PhonemeModelStatus, PlaybackSpeed, PracticeEvaluationResult, PracticeFocus, PracticeMode,
    PracticeShortcutAction, PracticeTargetClip, ReferenceContourPreview,
    ReferenceVerificationRecord, ScoreThresholds, ThemePreference,
};
use kotodama_core::scoring::model_manager::OrtPhonemeCtcBackend;
use kotodama_core::scoring::mora::PhonemeCtcMoraScorer;
use crate::sync::LanSyncServerHandle;
use crate::ui::setup::SetupSourceMode;

/// Completed incremental Anki deck sync payload delivered to the UI update loop.
#[derive(Debug, Clone)]
pub(crate) struct DeckSyncOutcome {
    /// Updated deck configuration including any newly discovered `collection.media` path.
    pub deck_config: DeckConfig,
    /// Updated list of learned (`queue = 2`) cards for the active deck.
    pub cards: Vec<AnkiCard>,
    /// Incremental SQLite sync statistics and audio pre-flight report.
    pub sync_report: DeckSyncReport,
    /// Newly discovered `collection.media` directory path, if resolved during sync.
    pub discovered_media: Option<PathBuf>,
}

/// Prepared practice queue and initial card scheduling context delivered to the UI update loop.
#[derive(Debug, Clone)]
pub(crate) struct PreparedPracticeDeck {
    /// Complete learned card list for the active deck.
    pub cards: Vec<AnkiCard>,
    /// Card IDs ordered for the active practice session queue.
    pub ordered_ids: Vec<i64>,
    /// Most recent pitch accent error percentage recorded per card ID.
    pub latest_pitch: BTreeMap<i64, f32>,
    /// Newly discovered `collection.media` directory path, if resolved during preparation.
    pub discovered_media: Option<PathBuf>,
    /// Existing FSRS state for the first card in `ordered_ids`, if any.
    pub first_fsrs: Option<FsrsCardState>,
    /// Prospective day intervals `[Again, Hard, Good, Easy]` for the first card.
    pub first_previews: [u32; 4],
}

/// Summary emitted when low-priority background reference audio verification finishes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BackgroundVerificationOutcome {
    /// Owning deck name whose clips were verified.
    pub deck_name: String,
    /// Number of newly verified clips recorded in SQLite.
    pub verified_clips: usize,
    /// Number of newly auto-excluded cards flagged as true GIGO mismatches.
    pub auto_excluded_cards: usize,
}

/// Top-level UI messages handled by [`crate::ui::KotodamaApp`].
#[derive(Debug, Clone)]
pub enum Message {
    /// Switches the active sidebar navigation tab.
    SelectTab(NavTab),
    /// Switches between Micro-Lessons and the Mora Pronunciation Chart in Learn.
    SelectLearnSubTab(crate::ui::learn::LearnSubTab),
    /// Selects a built-in phonetics micro-lesson by slug ID.
    SelectLearnLesson(&'static str),
    /// Filters the interactive mora pronunciation chart by category.
    SelectLearnMoraCategory(kotodama_core::models::MoraChartCategory),
    /// Selects a mora in the pronunciation chart to inspect its IPA and deck examples.
    SelectLearnMora(&'static str),
    /// Plays a matching Anki deck audio example from the Learn view.
    PlayLearnExampleAudio(String),
    /// Receives completion status for Learn deck example audio playback.
    LearnExamplePlaybackFinished(Result<(), String>),
    /// Changes the selected pronunciation practice mode.
    SelectPracticeMode(PracticeMode),
    SelectPracticeFocus(PracticeFocus),
    PracticeStartFocusChallenge(PracticeFocus),
    /// Updates the cached OS light/dark preference when detected or changed live.
    SystemThemeChanged(iced::theme::Mode),
    /// Sets the user's theme preference (`System`, `Light`, or `Dark`).
    SetThemePreference(ThemePreference),
    /// Cycles the quick theme toggle (`System -> Light -> Dark -> System`).
    CycleThemePreference,
    /// Enables or disables automatic trailing-silence recording stop.
    ToggleAutoStopVad(bool),
    /// Enables or disables Blind / Audio-Only card display.
    ToggleBlindMode(bool),
    ToggleIncludeBasicShortWords(bool),
    /// Switches reference playback speed (`0.75x` or `1.0x`).
    SelectPlaybackSpeed(PlaybackSpeed),
    /// Updates the daily lesson goal preset.
    SetDailyGoalLessons(u32),
    /// Updates the daily card goal preset.
    SetDailyGoalCards(u32),
    /// Updates the daily practice duration goal preset in minutes.
    SetDailyGoalMinutes(u32),
    /// Updates the score-to-FSRS rating thresholds.
    SetScoreThresholds(ScoreThresholds),
    /// Prompts for a folder and exports review history, kana stats, and pitch logs to CSV.
    ExportCsvRequested,
    /// Receives the outcome of exporting database records to CSV files.
    CsvExportCompleted(Result<Option<CsvExportReport>, String>),
    /// Prompts for a file path and exports the full local database snapshot to JSON.
    ExportJsonRequested,
    /// Receives the outcome of exporting the full local database snapshot to JSON.
    JsonExportCompleted(Result<Option<PathBuf>, String>),
    /// Refreshes the list of available microphone input devices.
    RefreshInputDevices,
    /// Receives the enumerated list of microphone input devices.
    InputDevicesLoaded(Result<Vec<InputDeviceInfo>, String>),
    /// Selects a preferred microphone input device (`System Default` clears override).
    SelectInputDevice(String),
    /// Adjusts the Voice Activity Detection RMS speech sensitivity threshold.
    SetVadRmsThreshold(f32),
    /// Adjusts the software microphone input gain multiplier (`0.25x..=3.0x`).
    SetMicInputGain(f32),
    /// Resets the microphone input gain multiplier back to `1.0x`.
    ResetMicInputGain,
    /// Adjusts the trailing silence auto-stop duration preset in milliseconds.
    SetVadSilenceMs(u64),
    /// Starts or stops the live microphone calibration level monitor in Settings.
    ToggleMicCalibration,
    /// Polls live microphone monitor or active recording telemetry on a timer tick.
    MicMonitorTick,
    /// Starts or stops a short microphone test recording in Settings.
    ToggleTestRecording,
    /// Plays back the most recently recorded Settings test take.
    PlayTestTake,
    /// Receives the completion result of playing the Settings test take.
    TestTakePlaybackFinished(Result<(), String>),
    /// Switches between local `collection.anki2` and AnkiConnect setup modes.
    SelectSetupSourceMode(SetupSourceMode),
    /// Updates the local `collection.anki2` path input.
    CollectionPathChanged(String),
    /// Updates the local `collection.media` directory input.
    MediaDirChanged(String),
    /// Updates the AnkiConnect HTTP endpoint URL input.
    AnkiConnectUrlChanged(String),
    /// Opens a native file dialog to pick `collection.anki2`.
    BrowseCollectionFile,
    /// Receives the result of picking `collection.anki2`.
    CollectionFilePicked(Result<Option<PathBuf>, String>),
    /// Opens a native folder dialog to pick `collection.media`.
    BrowseMediaDir,
    /// Receives the result of picking `collection.media`.
    MediaDirPicked(Result<Option<PathBuf>, String>),
    /// Starts inspecting the selected local collection or AnkiConnect endpoint.
    LoadCollection,
    /// Receives inspected collection decks, note types, and optional media path.
    CollectionLoaded(Result<(AnkiCollectionSummary, Option<PathBuf>), String>),
    /// Selects a deck and loads sample graduated (`queue = 2`) notes for preview.
    SelectDeck(String),
    /// Receives sample learned notes for the selected deck.
    DeckSamplesLoaded(Result<Vec<AnkiRawNote>, String>),
    /// Updates the Target Word / Expression field mapping.
    MapWordField(String),
    /// Updates the Kana Reading field mapping.
    MapKanaField(String),
    /// Updates the optional Example Sentence field mapping.
    MapSentenceField(String),
    /// Updates the optional Sentence Kana / Furigana field mapping.
    MapSentenceKanaField(String),
    /// Updates the Word Audio field mapping.
    MapWordAudioField(String),
    /// Updates the optional Sentence Audio field mapping.
    MapSentenceAudioField(String),
    /// Moves to the previous sample card in the Setup live preview.
    PrevPreviewCard,
    /// Moves to the next sample card in the Setup live preview.
    NextPreviewCard,
    /// Plays the sample preview card's word or sentence reference audio clip.
    PlayPreviewAudio {
        /// Whether to play the optional sentence clip instead of word audio.
        sentence: bool,
    },
    /// Receives the completion result of playing a sample preview audio clip.
    AudioPlaybackFinished(Result<(), String>),
    /// Validates and imports all graduated cards for the mapped deck, then saves config.
    ValidateAndSaveDeck,
    /// Receives staged progress updates during initial deck import and audio validation.
    DeckImportProgress(ImportProgress),
    /// Receives the validated deck config, learned cards, and SQLite sync report.
    DeckImportCompleted(Result<(DeckConfig, Vec<AnkiCard>, DeckSyncReport), String>),
    /// Opens the Anki deck onboarding / management modal overlay.
    OpenSetupModal,
    /// Closes the Anki deck onboarding / management modal overlay.
    CloseSetupModal,
    /// Triggers an incremental Anki sync for the active deck while preserving FSRS history.
    SyncActiveDeckFromAnki,
    /// Receives staged progress updates during incremental Anki deck sync.
    DeckSyncProgress(ImportProgress),
    /// Receives the outcome of an incremental Anki deck sync.
    DeckSyncCompleted(Result<DeckSyncOutcome, String>),
    /// Receives low-priority background reference verification progress updates.
    BackgroundVerificationProgress(ImportProgress),
    /// Receives completion notification from the low-priority background reference verifier.
    BackgroundVerificationCompleted(Result<BackgroundVerificationOutcome, String>),
    /// Toggles automatic Anki sync checking on application launch.
    ToggleAutoSyncOnLaunch(bool),
    /// Excludes the currently previewed card from Kotodama practice queues.
    ExcludePreviewCard,
    /// Restores a previously excluded card back into active practice for `deck_name`.
    RestoreCard {
        /// Deck containing the excluded card.
        deck_name: String,
        /// Anki card ID to restore.
        card_id: i64,
    },
    /// Excludes all cards with flagged audio quality warnings for the active deck.
    AutoExcludeInvalidAudioCards,
    /// Restores all excluded cards for the given deck name.
    RestoreAllExcludedCards(String),
    /// Toggles visibility of the excluded-cards list in Setup.
    ToggleExcludedCardsList,
    /// Starts a pronunciation practice session (`extra_study` bypasses the due-only filter).
    PracticeStartSession {
        /// Whether to include all active cards instead of only due/unseen cards.
        extra_study: bool,
    },
    /// Receives loaded active cards, due queue order, pitch history, media dir, and initial FSRS context.
    PracticeDeckPrepared(Result<PreparedPracticeDeck, String>),
    /// Ends the active practice session and returns to the Practice Lobby.
    PracticeEndSession,
    /// Continues practicing beyond the daily cap or due queue.
    PracticeContinueExtra,
    /// Switches between word and sentence audio for the active practice card.
    PracticeSelectTargetClip(PracticeTargetClip),
    /// Selects a target mora chip in Mora Purity or Combined Shadowing views.
    PracticeSelectMora(usize),
    /// Reveals masked Japanese text early while in Blind / Audio-Only Mode.
    PracticeRevealText,
    /// Enables or disables automatic countdown recording after Combined Shadowing playback.
    PracticeToggleShadowAutoRecord(bool),
    /// Plays the reference clip and triggers the 3-2-1 Combined Shadowing countdown.
    PracticeStartShadowFlow,
    /// Decodes (if needed) and plays the active card's reference audio clip.
    PracticePlayReference,
    /// Receives decoded reference audio, optional precomputed `F0` contour, and lazy verification record.
    PracticeReferenceDecoded {
        /// Card generation token preventing stale updates across card switches.
        generation: u64,
        /// Decoded PCM audio, optional normalized pitch contour, and cached/lazy verification record.
        result: Result<
            (
                DecodedAudio,
                Option<ReferenceContourPreview>,
                Option<ReferenceVerificationRecord>,
            ),
            String,
        >,
    },
    /// Receives completion notification for reference audio playback.
    PracticeReferencePlaybackFinished {
        /// Card generation token matching the clip that finished playing.
        generation: u64,
        /// Playback completion status.
        result: Result<(), String>,
    },
    /// Starts or stops Practice microphone capture.
    PracticeToggleRecording,
    /// Receives background mora and/or pitch scoring results for a completed take.
    PracticeTakeEvaluated {
        /// Take generation token preventing stale evaluation updates.
        take_generation: u64,
        /// Evaluated mora and/or pitch scoring result.
        result: Result<PracticeEvaluationResult, String>,
    },
    /// Plays back the user's most recent recorded take at the active playback speed.
    PracticePlayUserTake,
    /// Receives completion notification for playing the user's recorded take.
    PracticeUserTakePlaybackFinished(Result<(), String>),
    /// Submits an FSRS rating (`Again`, `Hard`, `Good`, `Easy`) for the active card.
    PracticeSubmitRating {
        /// Selected FSRS rating.
        rating: FsrsRating,
        /// Whether this rating came from a manual user choice rather than auto-accept.
        is_manual: bool,
    },
    /// Receives the persisted FSRS scheduling outcome and updated streak after committing a review.
    PracticeReviewCommitted {
        /// Card generation token ensuring the commit belongs to the active card.
        card_generation: u64,
        /// Whether the applied rating differed from the automated recommendation.
        was_manual_override: bool,
        /// Scheduling outcome, updated daily streak, and latest pitch error percentage.
        result: Result<(FsrsSchedulingOutcome, DailyStreak, Option<f32>), String>,
    },
    /// Receives FSRS state and prospective day intervals for the current practice card.
    PracticeCardContextLoaded {
        /// Card generation token matching the requested card.
        card_generation: u64,
        /// Existing FSRS state and prospective `[Again, Hard, Good, Easy]` intervals in days.
        result: Result<(Option<FsrsCardState>, [u32; 4]), String>,
    },
    /// Skips the current practice card without recording an FSRS review.
    PracticeSkipCard,
    /// Dispatches a keyboard shortcut captured while the Practice tab is active.
    PracticeKeyShortcut(PracticeShortcutAction),
    /// Increments the active practice session timer once per second.
    PracticeSessionTick,
    /// Periodically checks whether the local calendar date crossed midnight.
    CalendarDateCheckTick,
    /// Requests a fresh SQLite analytics snapshot for the Dashboard view.
    DashboardRefreshRequested,
    /// Receives a loaded analytics snapshot for the Dashboard view.
    DashboardLoaded(Result<DashboardSnapshot, String>),
    /// Changes the trend chart calendar window on the Dashboard.
    DashboardSelectTimeRange(DashboardTimeRange),
    /// Changes the sorting order of the per-kana breakdown list on the Dashboard.
    DashboardSelectKanaSort(KanaSortOrder),
    /// Updates the search filter for per-kana clarity rows on the Dashboard.
    DashboardKanaFilterChanged(String),
    /// Expands or collapses a specific kana breakdown detail panel on the Dashboard.
    DashboardSelectKana(Option<String>),
    /// Updates the search filter for per-card pitch history rows on the Dashboard.
    DashboardPitchCardFilterChanged(String),
    /// Expands or collapses a specific card's pitch error history panel on the Dashboard.
    DashboardSelectPitchCard(Option<i64>),
    /// Starts downloading the local Japanese ONNX phoneme CTC model.
    DownloadPhonemeModel,
    /// Cancels an in-flight phoneme model download.
    CancelPhonemeModelDownload,
    /// Deletes any cached phoneme model files and triggers a fresh download.
    RedownloadPhonemeModel,
    /// Polls live download progress from the background model download handle.
    PhonemeModelDownloadTick,
    /// Receives the completion result of downloading the phoneme model.
    PhonemeModelDownloadFinished(Result<PhonemeModelStatus, (String, bool)>),
    /// Receives the initialized ONNX Runtime phoneme scorer session.
    PhonemeModelSessionLoaded(Result<Arc<PhonemeCtcMoraScorer<OrtPhonemeCtcBackend>>, String>),
    /// Opens the About / Info modal dialog.
    OpenAboutModal,
    /// Closes the About / Info modal dialog.
    CloseAboutModal,
    /// Opens an external URL in the system default web browser.
    OpenExternalUrl(String),
    /// Copies the GitHub Releases URL to the system clipboard.
    CopyReleasesUrl,
    /// Opens the verified Progress Reset confirmation modal in Settings.
    OpenResetProgressModal,
    /// Closes the verified Progress Reset confirmation modal.
    CloseResetProgressModal,
    /// Updates the confirmation phrase text input inside the Progress Reset modal.
    ResetConfirmInputChanged(String),
    /// Executes the verified full progress reset in local SQLite.
    ConfirmResetProgress,
    /// Receives the completion result of resetting all local pronunciation progress.
    ResetProgressCompleted(Result<DailyStreak, String>),
    /// Opens the Factory Reset & Restart confirmation modal in Settings.
    OpenFactoryResetModal,
    /// Closes the Factory Reset & Restart confirmation modal.
    CloseFactoryResetModal,
    /// Toggles whether Factory Reset also deletes downloaded ML models and dictionary caches.
    ToggleFactoryResetDeleteModels(bool),
    /// Shuts down active services/DB handles, deletes all Kotodama data, and restarts the app.
    ConfirmFactoryReset,
    /// Receives the completion result of wiping Kotodama data before restarting.
    FactoryResetCompleted(Result<(), String>),
    /// Enables or disables the embedded Desktop Local WiFi Sync HTTP/mDNS server.
    ToggleLanSync(bool),
    /// Receives the started LAN sync server handle or startup failure message.
    LanSyncServerStarted(Result<Arc<LanSyncServerHandle>, String>),
    /// Opens the QR Code Pairing modal and issues a fresh single-use pairing token.
    OpenPairingModal,
    /// Closes the QR Code Pairing modal and invalidates any unused pairing token.
    ClosePairingModal,
    /// Issues a fresh single-use pairing token and updates the displayed QR code.
    RegeneratePairingToken,
    /// Copies the serialized JSON pairing payload to the system clipboard.
    CopyPairingPayload,
    /// Revokes an active paired companion device by `device_id`.
    RevokePairedDevice(String),
    /// Receives the refreshed list of active paired companion devices from SQLite.
    PairedDevicesLoaded(Result<Vec<PairedDevice>, String>),
    /// Polls running LAN sync server lifecycle events and QR expiry countdown every second.
    LanSyncPollTick,
    /// Dismisses a single toast notification by ID.
    DismissToast(u64),
    /// Requests loading or refreshing Today's Lesson and the Learner Skill Profile.
    LoadDailyLesson,
    /// Receives the loaded Learner Skill Profile and Today's Lesson plan.
    DailyLessonLoaded(
        Result<
            (
                kotodama_core::models::LearnerSkillProfile,
                Option<kotodama_core::models::DailyLessonPlan>,
            ),
            String,
        >,
    ),
    /// Starts Today's adaptive Daily Lesson from Block 1.
    StartDailyLesson,
    /// Starts the optional Placement / Test-Out perception check.
    StartPlacementCheck,
    /// Selects a Kotu-style `1`–`4` pitch-shape perception option.
    AnswerPerceptionOption(usize),
    /// Advances to the next item or block in Today's Lesson.
    AdvanceLessonItem,
    /// Opens the linked Phase 17 micro-lesson guide in the Learn tab.
    OpenLessonGuide(String),
    /// Receives the updated DailyStreak after completing Today's Lesson.
    DailyStreakRefreshed(DailyStreak),
    /// Receives an updated Learner Skill Profile after a skill attempt or placement test-out.
    SkillProfileUpdated(Result<kotodama_core::models::LearnerSkillProfile, String>),
    /// Resets the Placement / Test-Out Check flag in Settings.
    ResetPlacementTestOut,
    /// Receives completion status for automatic A/B (`Native → 300ms → Your Take`) playback.
    AbPlaybackFinished(Result<(), String>),
    /// Clears all currently visible toast notifications.
    ClearAllToasts,
}
