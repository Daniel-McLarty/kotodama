// SPDX-License-Identifier: MPL-2.0

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use anyhow::Error;
use chrono::{DateTime, Local, NaiveDate, Utc};
use iced::Task;

use crate::audio::capture::{self, MicMonitorHandle, RecordingSession};
use crate::sync::LanSyncServerHandle;
use kotodama_core::models::{
    AnkiCard, AppErrorToast, AppSettings, DailyStreak, DeckConfig, DeckWorkspaceConfig,
    ImportProgress, InputDeviceInfo, LanSyncServerStatus, MicLevelSnapshot, MoraChartCategory,
    NavTab, PairedDevice, PairingQrPayload, PhonemeModelStatus, RecordedTake,
};
use kotodama_core::scoring::model_manager::{self, ModelDownloadHandle, OrtPhonemeCtcBackend};
use kotodama_core::scoring::mora::PhonemeCtcMoraScorer;
use kotodama_core::storage::{self, db::KotodamaDb};
use crate::ui::dashboard::DashboardState;
use crate::ui::learn::LearnSubTab;
use crate::ui::messages::Message;
use crate::ui::practice::PracticeState;
use crate::ui::setup::SetupState;

pub(super) const SAMPLE_PREVIEW_LIMIT: usize = 25;
pub(super) const SYSTEM_DEFAULT_MIC_OPTION: &str = "System Default";
pub(super) const APP_CREATOR: &str = "Daniel McLarty";
pub(super) const APP_LICENSE: &str = "Mozilla Public License 2.0 (MPL-2.0)";
pub(super) const GITHUB_RELEASES_URL: &str = "https://github.com/Daniel-McLarty/kotodama/releases";
pub(super) const RESET_CONFIRMATION_PHRASE: &str = "RESET";

/// Root Iced application state for Kotodama.
pub struct KotodamaApp {
    pub(super) active_tab: NavTab,
    pub(super) learn_sub_tab: LearnSubTab,
    pub(super) selected_lesson_id: &'static str,
    pub(super) selected_mora_category: MoraChartCategory,
    pub(super) selected_mora_kana: &'static str,
    pub(super) is_playing_learn_audio: bool,
    pub(super) show_setup_modal: bool,
    pub(super) show_about_modal: bool,
    pub(super) about_link_copied: bool,
    pub(super) show_reset_progress_modal: bool,
    pub(super) reset_confirm_input: String,
    pub(super) is_resetting_progress: bool,
    pub(super) last_reset_status: Option<String>,
    pub(super) show_factory_reset_modal: bool,
    pub(super) factory_reset_delete_models: bool,
    pub(super) is_factory_resetting: bool,
    pub(super) is_syncing_deck: bool,
    pub(super) sync_progress: Option<ImportProgress>,
    pub(super) bg_verification_progress: Option<ImportProgress>,
    pub(super) bg_verification_cancel: Option<Arc<AtomicBool>>,
    pub(super) bg_verification_running: Arc<AtomicBool>,
    pub(super) auto_close_setup_after_verification: bool,
    pub(super) last_deck_sync_status: Option<String>,
    pub(super) last_checked_local_date: NaiveDate,
    pub(super) deck_workspace: DeckWorkspaceConfig,
    pub(super) loaded_cards: Vec<AnkiCard>,
    pub(super) setup_state: SetupState,
    pub(super) practice_state: PracticeState,
    pub(super) dashboard_state: DashboardState,
    pub(super) practice_recording: Option<RecordingSession>,
    pub(super) practice_mic_level: MicLevelSnapshot,
    pub(super) streak: DailyStreak,
    pub(super) settings: AppSettings,
    pub(super) input_devices: Vec<InputDeviceInfo>,
    pub(super) mic_monitor: Option<MicMonitorHandle>,
    pub(super) mic_recording: Option<RecordingSession>,
    pub(super) mic_level: MicLevelSnapshot,
    pub(super) last_test_take: Option<RecordedTake>,
    pub(super) is_playing_test_take: bool,
    pub(super) system_is_dark: Option<bool>,
    pub(super) settings_path: Option<PathBuf>,
    pub(super) deck_config_path: Option<PathBuf>,
    pub(super) db_path: Option<PathBuf>,
    pub(super) models_dir: Option<PathBuf>,
    pub(super) phoneme_model_status: PhonemeModelStatus,
    pub(super) phoneme_download_handle: Option<Arc<ModelDownloadHandle>>,
    pub(super) phoneme_scorer: Option<Arc<PhonemeCtcMoraScorer<OrtPhonemeCtcBackend>>>,
    pub(super) is_loading_phoneme_session: bool,
    pub(super) last_export_status: Option<String>,
    pub(super) skill_profile: kotodama_core::models::LearnerSkillProfile,
    pub(super) daily_lesson: Option<kotodama_core::models::DailyLessonPlan>,
    pub(super) lan_sync_handle: Option<Arc<LanSyncServerHandle>>,
    pub(super) lan_sync_status: LanSyncServerStatus,
    pub(super) is_starting_lan_sync: bool,
    pub(super) paired_devices: Vec<PairedDevice>,
    pub(super) show_pairing_modal: bool,
    pub(super) pairing_qr_data: Option<iced::widget::qr_code::Data>,
    pub(super) pairing_payload: Option<PairingQrPayload>,
    pub(super) pairing_expires_at: Option<DateTime<Utc>>,
    pub(super) pairing_code_copied: bool,
    pub(super) last_lan_sync_activity: Option<String>,
    pub(super) toasts: Vec<AppErrorToast>,
    pub(super) next_toast_id: u64,
}

impl Default for KotodamaApp {
    fn default() -> Self {
        let settings = AppSettings::default();
        let streak = DailyStreak {
            daily_goal: settings.daily_goal,
            ..DailyStreak::default()
        };
        Self {
            active_tab: NavTab::Dashboard,
            learn_sub_tab: LearnSubTab::MicroLessons,
            selected_lesson_id: "mora-timing-vs-stress",
            selected_mora_category: MoraChartCategory::Gojuon,
            selected_mora_kana: "あ",
            is_playing_learn_audio: false,
            show_setup_modal: true,
            show_about_modal: false,
            about_link_copied: false,
            show_reset_progress_modal: false,
            reset_confirm_input: String::new(),
            is_resetting_progress: false,
            last_reset_status: None,
            show_factory_reset_modal: false,
            factory_reset_delete_models: false,
            is_factory_resetting: false,
            is_syncing_deck: false,
            sync_progress: None,
            bg_verification_progress: None,
            bg_verification_cancel: None,
            bg_verification_running: Arc::new(AtomicBool::new(false)),
            auto_close_setup_after_verification: false,
            last_deck_sync_status: None,
            last_checked_local_date: Local::now().date_naive(),
            deck_workspace: DeckWorkspaceConfig::default(),
            loaded_cards: Vec::new(),
            setup_state: SetupState::default(),
            practice_state: PracticeState::default(),
            dashboard_state: DashboardState::default(),
            practice_recording: None,
            practice_mic_level: MicLevelSnapshot::default(),
            streak,
            settings,
            input_devices: Vec::new(),
            mic_monitor: None,
            mic_recording: None,
            mic_level: MicLevelSnapshot::default(),
            last_test_take: None,
            is_playing_test_take: false,
            system_is_dark: None,
            settings_path: None,
            deck_config_path: None,
            db_path: None,
            models_dir: None,
            phoneme_model_status: PhonemeModelStatus::NotDownloaded,
            phoneme_download_handle: None,
            phoneme_scorer: None,
            is_loading_phoneme_session: false,
            last_export_status: None,
            skill_profile: kotodama_core::models::LearnerSkillProfile::default(),
            daily_lesson: None,
            lan_sync_handle: None,
            lan_sync_status: LanSyncServerStatus::Stopped,
            is_starting_lan_sync: false,
            paired_devices: Vec::new(),
            show_pairing_modal: false,
            pairing_qr_data: None,
            pairing_payload: None,
            pairing_expires_at: None,
            pairing_code_copied: false,
            last_lan_sync_activity: None,
            toasts: Vec::new(),
            next_toast_id: 1,
        }
    }
}

impl KotodamaApp {
    /// Loads persisted local settings, SQLite deck state, and OS color scheme on startup.
    pub fn boot() -> (Self, Task<Message>) {
        let settings_path = storage::default_settings_path().ok();
        let deck_config_path = storage::default_deck_config_path().ok();
        let db_path = storage::default_database_path().ok();
        let models_dir = storage::default_models_dir().ok();

        let mut app = Self::boot_from_paths_with_models(
            settings_path,
            deck_config_path,
            db_path,
            models_dir,
        );

        if app.settings_path.is_none()
            && let Err(err) = storage::default_settings_path()
        {
            app.report_warning(
                "Settings Persistence Unavailable",
                format!("{err:#}"),
                Some("Theme and practice changes will apply for this session only.".to_string()),
            );
        }
        if app.db_path.is_none()
            && let Err(err) = storage::default_database_path()
        {
            app.report_warning(
                "Local Database Unavailable",
                format!("{err:#}"),
                Some("Deck persistence, progress tracking, and exports require a writable data directory.".to_string()),
            );
        }

        let mut startup_tasks = vec![
            iced::system::theme().map(Message::SystemThemeChanged),
            Task::perform(
                run_blocking(capture::list_input_devices),
                Message::InputDevicesLoaded,
            ),
        ];

        match &app.phoneme_model_status {
            PhonemeModelStatus::Ready { cache_dir, .. } => {
                let cache_dir = cache_dir.clone();
                startup_tasks.push(app.launch_load_phoneme_session(cache_dir));
            }
            PhonemeModelStatus::NotDownloaded if app.models_dir.is_some() => {
                startup_tasks.push(app.start_phoneme_model_download());
            }
            _ => {}
        }

        if app.settings.auto_sync_deck_on_launch && app.deck_workspace.active_deck.is_some() {
            startup_tasks.push(app.launch_sync_active_deck());
        }

        if app.settings.lan_sync_enabled {
            startup_tasks.push(app.launch_start_lan_sync_server());
        }

        (app, Task::batch(startup_tasks))
    }

    #[cfg(test)]
    pub(super) fn boot_from_paths(
        settings_path: Option<PathBuf>,
        deck_config_path: Option<PathBuf>,
        db_path: Option<PathBuf>,
    ) -> Self {
        Self::boot_from_paths_with_models(settings_path, deck_config_path, db_path, None)
    }

    pub(super) fn boot_from_paths_with_models(
        settings_path: Option<PathBuf>,
        deck_config_path: Option<PathBuf>,
        db_path: Option<PathBuf>,
        models_dir: Option<PathBuf>,
    ) -> Self {
        let mut app = Self::default();
        let today = Local::now().date_naive();
        app.last_checked_local_date = today;
        if let Some(root) = models_dir {
            let cache_dir = model_manager::default_model_cache_dir(&root);
            app.phoneme_model_status = model_manager::inspect_cached_model(&cache_dir);
            app.models_dir = Some(root);
        }

        if let Some(path) = settings_path {
            match storage::load_settings(&path) {
                Ok(loaded) => {
                    app.streak.daily_goal = loaded.daily_goal;
                    app.settings = loaded;
                }
                Err(err) => {
                    app.report_warning(
                        "Settings Reset to Defaults",
                        format!("{err:#}"),
                        Some("Default preferences are active; new changes will overwrite the file.".to_string()),
                    );
                }
            }
            app.settings_path = Some(path);
        }

        let mut loaded_from_db = false;
        if let Some(db_path_val) = db_path {
            match KotodamaDb::open(&db_path_val) {
                Ok(mut db) => {
                    app.db_path = Some(db_path_val);
                    match db.load_dashboard_snapshot_for_date(today) {
                        Ok(mut snapshot) => {
                            snapshot.streak.daily_goal = app.settings.daily_goal;
                            app.streak = snapshot.streak.clone();
                            app.dashboard_state.snapshot = snapshot;
                            app.dashboard_state.has_loaded = true;
                        }
                        Err(err) => {
                            app.report_warning(
                                "Dashboard History Unavailable",
                                format!("{err:#}"),
                                Some("Daily streak counters and analytics will refresh once the database is readable.".to_string()),
                            );
                        }
                    }

                    match db.load_deck_workspace_metadata() {
                        Ok(mut workspace) => {
                            let has_sqlite_state = workspace.active_deck.is_some()
                                || !workspace.saved_mappings.is_empty()
                                || !workspace.excluded_card_ids.is_empty();

                            if !has_sqlite_state
                                && let Some(ref legacy_path) = deck_config_path
                                && let Ok(legacy_workspace) = storage::load_deck_workspace(legacy_path)
                                && (legacy_workspace.active_deck.is_some()
                                    || !legacy_workspace.saved_mappings.is_empty()
                                    || !legacy_workspace.excluded_card_ids.is_empty())
                            {
                                let _ = db.save_deck_workspace_metadata(&legacy_workspace);
                                workspace = legacy_workspace;
                            }

                            if let Some(active) = &workspace.active_deck {
                                match db.load_imported_cards(&active.deck_name) {
                                    Ok(cards) => {
                                        app.loaded_cards = cards;
                                    }
                                    Err(err) => {
                                        app.report_warning(
                                            "Persisted Cards Unavailable",
                                            format!("{err:#}"),
                                            Some("Use Sync / Update Deck from Anki in Settings to reload cards.".to_string()),
                                        );
                                    }
                                }
                                if let Ok(report_opt) = db.load_active_deck_audio_report() {
                                    app.setup_state.audio_report = report_opt;
                                }
                            }

                            app.setup_state.apply_workspace(&workspace);
                            app.deck_workspace = workspace;
                            loaded_from_db = true;
                        }
                        Err(err) => {
                            app.report_warning(
                                "Deck State Unavailable",
                                format!("{err:#}"),
                                Some("Re-connect your Anki deck to rebuild local deck persistence.".to_string()),
                            );
                        }
                    }

                    if let Ok(devices) = db.list_paired_devices() {
                        app.paired_devices = devices;
                    }
                }
                Err(err) => {
                    app.report_warning(
                        "Database Initialization Warning",
                        format!("{err:#}"),
                        Some("Learning progress and practice history persistence are unavailable.".to_string()),
                    );
                }
            }
        }

        if let Some(path) = deck_config_path {
            if !loaded_from_db {
                match storage::load_deck_workspace(&path) {
                    Ok(workspace) => {
                        app.setup_state.apply_workspace(&workspace);
                        app.deck_workspace = workspace;
                    }
                    Err(err) => {
                        app.report_warning(
                            "Deck Configuration Reset",
                            format!("{err:#}"),
                            Some("Re-select your Anki deck in Manage / Re-import Deck to save a fresh configuration.".to_string()),
                        );
                    }
                }
            }
            app.deck_config_path = Some(path);
        }

        app.show_setup_modal = app.deck_workspace.active_deck.is_none();
        app
    }

    #[cfg(test)]
    pub(super) fn with_config_paths(settings_path: PathBuf, deck_config_path: PathBuf) -> Self {
        Self {
            settings_path: Some(settings_path),
            deck_config_path: Some(deck_config_path),
            ..Self::default()
        }
    }

    /// Creates an application instance bound to explicit config and SQLite database paths for testing.
    #[cfg(test)]
    pub(crate) fn with_storage_paths(
        settings_path: PathBuf,
        deck_config_path: PathBuf,
        db_path: PathBuf,
    ) -> Self {
        Self::boot_from_paths(Some(settings_path), Some(deck_config_path), Some(db_path))
    }

    pub(crate) fn is_deck_processing(&self) -> bool {
        self.setup_state.is_busy || self.is_syncing_deck || self.bg_verification_progress.is_some()
    }

    pub(crate) fn active_deck_processing_progress(&self) -> Option<ImportProgress> {
        self.setup_state
            .import_progress
            .clone()
            .or_else(|| self.sync_progress.clone())
            .or_else(|| self.bg_verification_progress.clone())
            .or_else(|| {
                (self.setup_state.is_busy || self.is_syncing_deck).then(|| ImportProgress {
                    stage_label: self
                        .setup_state
                        .busy_label
                        .clone()
                        .unwrap_or_else(|| "Processing Anki deck...".to_string()),
                    completed: 0,
                    total: 1,
                })
            })
    }

    #[cfg(test)]
    pub(crate) fn active_tab_for_test(&self) -> NavTab {
        self.active_tab
    }

    #[cfg(test)]
    pub(crate) fn show_setup_modal_for_test(&self) -> bool {
        self.show_setup_modal
    }

    #[cfg(test)]
    pub(crate) fn deck_workspace_for_test(&self) -> &DeckWorkspaceConfig {
        &self.deck_workspace
    }

    #[cfg(test)]
    pub(crate) fn loaded_cards_for_test(&self) -> &[AnkiCard] {
        &self.loaded_cards
    }

    #[cfg(test)]
    pub(crate) fn active_media_dir_for_test(&self) -> Option<PathBuf> {
        self.resolve_active_media_dir()
    }

    pub(super) fn report_error(
        &mut self,
        title: impl Into<String>,
        error: &Error,
        recovery_hint: Option<String>,
    ) {
        let id = self.allocate_toast_id();
        self.toasts.push(AppErrorToast::error(
            id,
            title,
            format!("{error:#}"),
            recovery_hint,
            Utc::now(),
        ));
    }

    pub(super) fn report_warning(
        &mut self,
        title: impl Into<String>,
        message: impl Into<String>,
        recovery_hint: Option<String>,
    ) {
        let id = self.allocate_toast_id();
        self.toasts.push(AppErrorToast::warning(
            id,
            title,
            message,
            recovery_hint,
            Utc::now(),
        ));
    }

    pub(super) fn report_error_message(
        &mut self,
        title: impl Into<String>,
        message: impl Into<String>,
        recovery_hint: Option<String>,
    ) {
        let id = self.allocate_toast_id();
        self.toasts.push(AppErrorToast::error(
            id,
            title,
            message,
            recovery_hint,
            Utc::now(),
        ));
    }

    pub(super) fn resolve_db_path(&self) -> anyhow::Result<PathBuf> {
        self.db_path
            .clone()
            .ok_or_else(|| anyhow::anyhow!("Local database path is unavailable."))
            .or_else(|_| storage::default_database_path())
    }

    pub(super) fn resolve_db_path_opt(&self) -> Option<PathBuf> {
        self.db_path
            .clone()
            .or_else(|| storage::default_database_path().ok())
    }

    pub(super) fn allocate_toast_id(&mut self) -> u64 {
        let id = self.next_toast_id;
        self.next_toast_id = self.next_toast_id.saturating_add(1);
        id
    }

    pub(crate) fn active_practice_cards(&self) -> Vec<&AnkiCard> {
        let Some(deck_name) = self.active_or_selected_deck_name() else {
            return Vec::new();
        };
        self.deck_workspace
            .filter_active_cards(deck_name, &self.loaded_cards)
    }

    pub(super) fn active_card_count_for_active_deck(&self) -> usize {
        let Some(deck_name) = self.active_or_selected_deck_name() else {
            return 0;
        };
        self.deck_workspace
            .active_card_count(deck_name, &self.loaded_cards)
    }

    pub(super) fn active_or_selected_deck_name(&self) -> Option<&str> {
        self.setup_state
            .selected_deck_name
            .as_deref()
            .or_else(|| {
                self.deck_workspace
                    .active_deck
                    .as_ref()
                    .map(|deck| deck.deck_name.as_str())
            })
    }

    pub(super) fn excluded_count_for_active_deck(&self) -> usize {
        self.active_or_selected_deck_name()
            .map_or(0, |name| self.deck_workspace.excluded_count_for_deck(name))
    }

    pub(super) fn resolve_active_media_dir(&self) -> Option<PathBuf> {
        self.deck_workspace
            .active_deck
            .as_ref()
            .and_then(DeckConfig::resolved_media_dir)
            .or_else(|| self.setup_state.effective_media_dir())
    }

    pub(super) fn resolve_phoneme_cache_dir(&mut self) -> Option<PathBuf> {
        if self.models_dir.is_none() {
            self.models_dir = storage::default_models_dir().ok();
        }
        self.models_dir
            .as_deref()
            .map(model_manager::default_model_cache_dir)
    }

    pub(super) fn reconcile_local_date_rollover(&mut self, today: NaiveDate) {
        self.last_checked_local_date = today;
        let changed = self.streak.refresh_for_date(today);
        self.dashboard_state.snapshot.streak = self.streak.clone();
        if changed
            && let Some(db_path) = self.db_path.as_deref()
            && let Ok(db) = KotodamaDb::open(db_path)
        {
            let _ = db.save_daily_streak(&self.streak);
        }
    }

    pub(super) fn persist_settings(&mut self) {
        let Some(path) = self.settings_path.as_deref() else {
            return;
        };

        if let Err(err) = storage::save_settings(path, &self.settings) {
            self.report_error(
                "Could Not Save Settings",
                &err,
                Some("Ensure your configuration directory is writable.".to_string()),
            );
        }
    }

    pub(super) fn persist_deck_workspace(&mut self) {
        if let Some(db_path) = self.db_path.as_deref() {
            let result = KotodamaDb::open(db_path)
                .and_then(|mut db| db.save_deck_workspace_metadata(&self.deck_workspace));
            if let Err(err) = result {
                self.report_error(
                    "Could Not Save Deck State to Database",
                    &err,
                    Some("Ensure your local Kotodama database is writable.".to_string()),
                );
            }
        }

        let Some(path) = self.deck_config_path.as_deref() else {
            return;
        };

        if let Err(err) = storage::save_deck_workspace(path, &self.deck_workspace) {
            self.report_error(
                "Could Not Save Deck Configuration",
                &err,
                Some("Ensure your configuration directory is writable.".to_string()),
            );
        }
    }
}

pub(super) async fn run_blocking<T, F>(work: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> anyhow::Result<T> + Send + 'static,
{
    match tokio::task::spawn_blocking(work).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(err)) => Err(format!("{err:#}")),
        Err(err) => Err(format!("Background task stopped unexpectedly: {err}")),
    }
}
