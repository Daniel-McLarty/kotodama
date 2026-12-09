// SPDX-License-Identifier: MPL-2.0

use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use chrono::Local;
use iced::Task;

use kotodama_core::models::{DailyGoal, DashboardSnapshot, NavTab, PhonemeModelStatus};
use kotodama_core::scoring::model_manager::{self, ModelDownloadHandle, OrtPhonemeCtcBackend};
use kotodama_core::scoring::mora::PhonemeCtcMoraScorer;
use kotodama_core::storage::{self, FactoryResetPaths, db::KotodamaDb};
use crate::ui::handlers::open_external_url;
use crate::ui::messages::Message;
use crate::ui::practice::PracticePhase;
use crate::ui::state::{
    GITHUB_RELEASES_URL, KotodamaApp, RESET_CONFIRMATION_PHRASE, run_blocking,
};

impl KotodamaApp {
    pub(crate) fn handle_settings_message(
        &mut self,
        message: Message,
    ) -> ControlFlow<Task<Message>, Message> {
        match message {
            Message::SelectTab(tab) => {
                self.reconcile_local_date_rollover(Local::now().date_naive());
                if self.active_tab == NavTab::Settings && tab != NavTab::Settings {
                    self.stop_mic_activity();
                }
                if self.active_tab == NavTab::Practice && tab != NavTab::Practice {
                    self.stop_practice_audio_and_countdown();
                }
                self.active_tab = tab;
                if tab == NavTab::Dashboard {
                    return ControlFlow::Break(self.launch_dashboard_refresh());
                }
            }
            Message::SelectPracticeMode(mode) => {
                self.active_mode = mode;
                if self.practice_state.phase == PracticePhase::ActiveCard {
                    self.stop_practice_audio_and_countdown();
                    self.practice_state
                        .prepare_current_card(self.active_mode, self.settings.blind_mode);
                    return ControlFlow::Break(self.launch_active_card_background_tasks());
                }
            }
            Message::SystemThemeChanged(mode) => {
                self.system_is_dark = match mode {
                    iced::theme::Mode::Dark => Some(true),
                    iced::theme::Mode::Light => Some(false),
                    iced::theme::Mode::None => None,
                };
            }
            Message::SetThemePreference(preference) => {
                self.settings.theme_preference = preference;
                self.persist_settings();
            }
            Message::CycleThemePreference => {
                self.settings.theme_preference = self.settings.theme_preference.cycle_next();
                self.persist_settings();
            }
            Message::ToggleAutoStopVad(enabled) => {
                self.settings.auto_stop_vad = enabled;
                self.persist_settings();
            }
            Message::ToggleBlindMode(enabled) => {
                self.settings.blind_mode = enabled;
                if !enabled {
                    self.practice_state.text_revealed = true;
                }
                self.persist_settings();
            }
            Message::ToggleIncludeBasicShortWords(enabled) => {
                self.settings.include_basic_short_words = enabled;
                self.persist_settings();
            }
            Message::SelectPlaybackSpeed(speed) => {
                self.settings.playback_speed = speed;
                self.persist_settings();
            }
            Message::SetDailyGoalCards(cards) => {
                let goal = DailyGoal::Cards(cards);
                self.settings.daily_goal = goal;
                self.streak.daily_goal = goal;
                self.dashboard_state.snapshot.streak.daily_goal = goal;
                self.persist_settings();
            }
            Message::SetDailyGoalMinutes(minutes) => {
                let goal = DailyGoal::Minutes(minutes);
                self.settings.daily_goal = goal;
                self.streak.daily_goal = goal;
                self.dashboard_state.snapshot.streak.daily_goal = goal;
                self.persist_settings();
            }
            Message::SetScoreThresholds(thresholds) => match thresholds.validate() {
                Ok(()) => {
                    self.settings.score_thresholds = thresholds;
                    self.persist_settings();
                }
                Err(err) => {
                    self.report_error(
                        "Invalid FSRS Thresholds",
                        &err,
                        Some("Ensure Hard < Good < Easy within 0%..=100%.".to_string()),
                    );
                }
            },
            Message::OptimizeFsrsParameters => {
                if self.is_optimizing_fsrs {
                    return ControlFlow::Break(Task::none());
                }
                let db_path = match self.resolve_db_path() {
                    Ok(path) => path,
                    Err(err) => {
                        self.report_error("Database Unavailable", &err, None);
                        return ControlFlow::Break(Task::none());
                    }
                };
                self.is_optimizing_fsrs = true;
                self.last_fsrs_optimize_status = Some("Optimizing FSRS parameters...".to_string());
                return ControlFlow::Break(Task::perform(
                    run_blocking(move || {
                        let db = KotodamaDb::open(&db_path)?;
                        let reviews = db.list_review_logs(None)?;
                        kotodama_core::scoring::fsrs_bridge::optimize_fsrs_parameters(&reviews)
                    }),
                    Message::FsrsParametersOptimized,
                ));
            }
            Message::FsrsParametersOptimized(result) => {
                self.is_optimizing_fsrs = false;
                match result {
                    Ok(weights) => {
                        let count = weights.len();
                        self.settings.fsrs_custom_weights = Some(weights);
                        self.persist_settings();
                        self.last_fsrs_optimize_status = Some(format!(
                            "Personalized FSRS weights updated ({count} parameters)."
                        ));
                    }
                    Err(err_msg) => {
                        self.last_fsrs_optimize_status = None;
                        self.report_error_message(
                            "FSRS Optimization Failed",
                            err_msg,
                            Some("Continue practicing until you have at least 400 logged reviews.".to_string()),
                        );
                    }
                }
            }
            Message::ResetFsrsParameters => {
                self.settings.fsrs_custom_weights = None;
                self.persist_settings();
                self.last_fsrs_optimize_status =
                    Some("Reset to default FSRS weights.".to_string());
            }
            Message::CalendarDateCheckTick => {
                self.reconcile_local_date_rollover(Local::now().date_naive());
            }
            Message::DownloadPhonemeModel => {
                return ControlFlow::Break(self.start_phoneme_model_download());
            }
            Message::CancelPhonemeModelDownload => {
                if let Some(handle) = self.phoneme_download_handle.take() {
                    handle.cancel();
                }
                self.phoneme_model_status = PhonemeModelStatus::NotDownloaded;
            }
            Message::RedownloadPhonemeModel => {
                if let Some(handle) = self.phoneme_download_handle.take() {
                    handle.cancel();
                }
                self.phoneme_scorer = None;
                self.is_loading_phoneme_session = false;
                if let Some(cache_dir) = self.resolve_phoneme_cache_dir() {
                    let _ = model_manager::delete_cached_model(&cache_dir);
                }
                return ControlFlow::Break(self.start_phoneme_model_download());
            }
            Message::PhonemeModelDownloadTick => {
                if self.phoneme_model_status.is_downloading()
                    && let Some(handle) = &self.phoneme_download_handle
                {
                    self.phoneme_model_status = PhonemeModelStatus::Downloading(handle.snapshot());
                }
            }
            Message::PhonemeModelDownloadFinished(result) => {
                self.phoneme_download_handle = None;
                match result {
                    Ok(status) => {
                        let ready_cache = match &status {
                            PhonemeModelStatus::Ready { cache_dir, .. } => Some(cache_dir.clone()),
                            _ => None,
                        };
                        self.phoneme_model_status = status;
                        if let Some(cache_dir) = ready_cache {
                            return ControlFlow::Break(self.launch_load_phoneme_session(cache_dir));
                        }
                    }
                    Err((msg, is_offline)) => {
                        if msg.contains("cancelled") {
                            if let Some(cache_dir) = self.resolve_phoneme_cache_dir() {
                                self.phoneme_model_status =
                                    model_manager::inspect_cached_model(&cache_dir);
                            } else {
                                self.phoneme_model_status = PhonemeModelStatus::NotDownloaded;
                            }
                            return ControlFlow::Break(Task::none());
                        }
                        self.phoneme_model_status = PhonemeModelStatus::Error {
                            message: msg.clone(),
                            is_offline,
                        };
                        if is_offline {
                            self.report_warning(
                                "Offline: Phoneme Model Unavailable",
                                msg,
                                Some("Pitch Accent mode still works offline. Connect to the internet and click Retry in Practice or Settings to download the ~63 MB Japanese phoneme model.".to_string()),
                            );
                        } else {
                            self.report_error_message(
                                "Phoneme Model Download Failed",
                                msg,
                                Some("Click Retry in Practice or Settings to download the Japanese phoneme model again.".to_string()),
                            );
                        }
                    }
                }
            }
            Message::PhonemeModelSessionLoaded(result) => {
                self.is_loading_phoneme_session = false;
                match result {
                    Ok(scorer) => {
                        self.phoneme_scorer = Some(scorer);
                        if self.deck_workspace.active_deck.is_some()
                            && !self.loaded_cards.is_empty()
                        {
                            return ControlFlow::Break(
                                self.launch_background_reference_verification(),
                            );
                        }
                    }
                    Err(err_msg) => {
                        self.phoneme_scorer = None;
                        self.phoneme_model_status = PhonemeModelStatus::Error {
                            message: err_msg.clone(),
                            is_offline: false,
                        };
                        self.report_error_message(
                            "Could Not Load Phoneme Model",
                            err_msg,
                            Some("Click Re-download Model in Settings if the cached ONNX file is corrupted.".to_string()),
                        );
                    }
                }
            }
            Message::OpenAboutModal => {
                self.show_about_modal = true;
                self.about_link_copied = false;
            }
            Message::CloseAboutModal => {
                self.show_about_modal = false;
                self.about_link_copied = false;
            }
            Message::OpenExternalUrl(url) => {
                if let Err(err) = open_external_url(&url) {
                    self.report_warning(
                        "Could Not Open Browser",
                        format!("{err:#}"),
                        Some("Use Copy Releases URL to copy the link to your clipboard.".to_string()),
                    );
                }
            }
            Message::CopyReleasesUrl => {
                self.about_link_copied = true;
                return ControlFlow::Break(iced::clipboard::write(GITHUB_RELEASES_URL.to_string()));
            }
            Message::OpenResetProgressModal => {
                self.stop_mic_activity();
                self.stop_practice_audio_and_countdown();
                self.reset_confirm_input.clear();
                self.show_reset_progress_modal = true;
            }
            Message::CloseResetProgressModal => {
                if !self.is_resetting_progress {
                    self.show_reset_progress_modal = false;
                    self.reset_confirm_input.clear();
                }
            }
            Message::ResetConfirmInputChanged(value) => {
                self.reset_confirm_input = value;
            }
            Message::ConfirmResetProgress => {
                if self.is_resetting_progress
                    || !self
                        .reset_confirm_input
                        .trim()
                        .eq_ignore_ascii_case(RESET_CONFIRMATION_PHRASE)
                {
                    return ControlFlow::Break(Task::none());
                }
                let db_path = match self.resolve_db_path() {
                    Ok(path) => path,
                    Err(err) => {
                        self.report_error(
                            "Database Unavailable",
                            &err,
                            Some("Ensure your system data directory is writable.".to_string()),
                        );
                        return ControlFlow::Break(Task::none());
                    }
                };
                let daily_goal = self.settings.daily_goal;
                self.is_resetting_progress = true;
                return ControlFlow::Break(Task::perform(
                    run_blocking(move || {
                        let mut db = KotodamaDb::open(&db_path)?;
                        db.reset_all_progress(daily_goal)
                    }),
                    Message::ResetProgressCompleted,
                ));
            }
            Message::ResetProgressCompleted(result) => {
                self.is_resetting_progress = false;
                match result {
                    Ok(fresh_streak) => {
                        self.streak = fresh_streak.clone();
                        self.total_review_count = 0;
                        self.dashboard_state.snapshot = DashboardSnapshot {
                            streak: fresh_streak,
                            ..DashboardSnapshot::default()
                        };
                        self.dashboard_state.selected_kana = None;
                        self.dashboard_state.selected_pitch_card_id = None;
                        self.dashboard_state.has_loaded = true;
                        self.practice_state.reset_to_lobby();
                        for card in &mut self.loaded_cards {
                            card.last_pitch_error_percent = None;
                        }
                        self.last_export_status = None;
                        self.show_reset_progress_modal = false;
                        self.reset_confirm_input.clear();
                        self.last_reset_status = Some(
                            "All pronunciation progress has been reset to a fresh start."
                                .to_string(),
                        );
                    }
                    Err(err_msg) => {
                        self.report_error_message(
                            "Could Not Reset Progress",
                            err_msg,
                            Some(
                                "Ensure your local Kotodama database is writable and try again."
                                    .to_string(),
                            ),
                        );
                    }
                }
            }
            Message::OpenFactoryResetModal => {
                self.stop_mic_activity();
                self.stop_practice_audio_and_countdown();
                self.factory_reset_delete_models = false;
                self.show_factory_reset_modal = true;
            }
            Message::CloseFactoryResetModal => {
                if !self.is_factory_resetting {
                    self.show_factory_reset_modal = false;
                    self.factory_reset_delete_models = false;
                }
            }
            Message::ToggleFactoryResetDeleteModels(checked) => {
                if !self.is_factory_resetting {
                    self.factory_reset_delete_models = checked;
                }
            }
            Message::ConfirmFactoryReset => {
                if self.is_factory_resetting {
                    return ControlFlow::Break(Task::none());
                }
                self.is_factory_resetting = true;
                self.stop_mic_activity();
                self.stop_practice_audio_and_countdown();
                if let Some(handle) = self.phoneme_download_handle.take() {
                    handle.cancel();
                }
                self.phoneme_scorer = None;
                self.is_loading_phoneme_session = false;
                self.cancel_background_verification();
                self.clear_pairing_modal_state();
                self.is_starting_lan_sync = false;
                let lan_sync_handle = self.lan_sync_handle.take();
                self.lan_sync_status = kotodama_core::models::LanSyncServerStatus::Stopped;

                let paths = FactoryResetPaths {
                    db_path: self
                        .db_path
                        .clone()
                        .or_else(|| storage::default_database_path().ok()),
                    settings_path: self
                        .settings_path
                        .clone()
                        .or_else(|| storage::default_settings_path().ok()),
                    deck_config_path: self
                        .deck_config_path
                        .clone()
                        .or_else(|| storage::default_deck_config_path().ok()),
                    models_dir: self
                        .models_dir
                        .clone()
                        .or_else(|| storage::default_models_dir().ok()),
                };
                let delete_models = self.factory_reset_delete_models;
                let bg_running = Arc::clone(&self.bg_verification_running);

                return ControlFlow::Break(Task::perform(
                    async move {
                        if let Some(handle) = lan_sync_handle {
                            handle.stop_and_wait().await;
                        }
                        for _ in 0..40 {
                            if !bg_running.load(Ordering::Acquire) {
                                break;
                            }
                            tokio::time::sleep(Duration::from_millis(50)).await;
                        }
                        run_blocking(move || {
                            storage::execute_factory_reset(&paths, delete_models).map(|_| ())
                        })
                        .await
                    },
                    Message::FactoryResetCompleted,
                ));
            }
            Message::FactoryResetCompleted(result) => match result {
                Ok(()) => match relaunch_current_executable() {
                    Ok(()) => return ControlFlow::Break(iced::exit()),
                    Err(err_msg) => {
                        self.is_factory_resetting = false;
                        self.show_factory_reset_modal = false;
                        self.report_error_message(
                            "Factory Reset Complete — Restart Manually",
                            err_msg,
                            Some("All local data was wiped. Please close and reopen Kotodama.".to_string()),
                        );
                    }
                },
                Err(err_msg) => {
                    self.is_factory_resetting = false;
                    self.report_error_message(
                        "Factory Reset Failed",
                        err_msg,
                        Some("Close any tools inspecting Kotodama files and retry.".to_string()),
                    );
                }
            },
            Message::DismissToast(id) => {
                self.toasts.retain(|toast| toast.id != id);
            }
            Message::ClearAllToasts => {
                self.toasts.clear();
            }
            other => return ControlFlow::Continue(other),
        }
        ControlFlow::Break(Task::none())
    }

    pub(crate) fn start_phoneme_model_download(&mut self) -> Task<Message> {
        if self.phoneme_model_status.is_downloading() {
            return Task::none();
        }
        let Some(cache_dir) = self.resolve_phoneme_cache_dir() else {
            let msg =
                "Could not locate a writable local data directory for phoneme models.".to_string();
            self.phoneme_model_status = PhonemeModelStatus::Error {
                message: msg.clone(),
                is_offline: false,
            };
            self.report_error_message("Model Cache Unavailable", msg, None);
            return Task::none();
        };

        let handle = Arc::new(ModelDownloadHandle::new());
        self.phoneme_model_status = PhonemeModelStatus::Downloading(handle.snapshot());
        self.phoneme_download_handle = Some(handle.clone());

        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    model_manager::download_default_model(&cache_dir, Some(&handle))
                })
                .await
                .map_err(|err| (format!("Background download worker panicked: {err}"), false))
                .and_then(|res| res.map_err(|err| (err.message, err.is_offline)))
            },
            Message::PhonemeModelDownloadFinished,
        )
    }

    pub(crate) fn launch_load_phoneme_session(&mut self, cache_dir: PathBuf) -> Task<Message> {
        if self.is_loading_phoneme_session || self.phoneme_scorer.is_some() {
            return Task::none();
        }
        self.is_loading_phoneme_session = true;
        Task::perform(
            run_blocking(move || {
                let backend = OrtPhonemeCtcBackend::load_from_dir(&cache_dir)?;
                Ok(Arc::new(PhonemeCtcMoraScorer::new(backend)))
            }),
            Message::PhonemeModelSessionLoaded,
        )
    }
}

fn relaunch_current_executable() -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|err| format!("Could not locate Kotodama executable path: {err}"))?;
    std::process::Command::new(exe)
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("Could not relaunch Kotodama automatically: {err}"))
}
