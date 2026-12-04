// SPDX-License-Identifier: MPL-2.0

/// Analytics dashboard views for streaks, per-kana clarity, and exports.
pub mod dashboard;
mod messages;
mod modals;
/// Pronunciation practice views for mora, pitch accent, and shadowing.
pub mod practice;
mod settings;
/// Deck setup, field mapping, and audio quality pre-flight views.
pub mod setup;
mod state;
/// Warm, playful Light and Dark palettes and Iced widget style helpers.
pub mod theme;

#[cfg(test)]
mod tests;

pub(crate) use messages::{DeckSyncOutcome, Message, PreparedPracticeDeck};
pub(crate) use settings::MicMeterProgram;
pub use state::KotodamaApp;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{Local, Utc};
use iced::widget::{button, column, container, opaque, row, scrollable, space, stack, text};
use iced::{Alignment, Element, Length, Subscription, Task, Theme};

use crate::anki::{reader, validator};
use crate::audio::capture::{self, MicMonitorHandle, RecordingSession};
use crate::audio::{dsp, playback};
use crate::models::{
    AnkiCard, DEFAULT_MIC_INPUT_GAIN, DailyGoal, DashboardSnapshot, DecodedAudio, DeckAudioReport,
    DeckConfig, DeckSource, DeckSyncReport, FsrsCardState, FsrsRating, MAX_MIC_INPUT_GAIN,
    MIN_MIC_INPUT_GAIN, MicLevelSnapshot, MoraTargetResolution, NavTab, PhonemeModelStatus,
    PitchExtractionConfig, PracticeDeckStatus, PracticeEvaluationResult, PracticeMicViewState,
    PracticeMode, PracticeShortcutAction, PracticeTargetClip, ReferenceContourPreview,
    ResolvedTheme, ScoreThresholds, ThemePreference, VadConfig,
};
use crate::scoring::fsrs_bridge::FsrsScheduler;
use crate::scoring::model_manager::{self, ModelDownloadHandle, OrtPhonemeCtcBackend};
use crate::scoring::mora::{self, MoraScorer, PhonemeCtcMoraScorer};
use crate::scoring::pitch;
use crate::storage::{self, db::KotodamaDb, export};
use crate::ui::practice::PracticePhase;
use crate::ui::setup::NONE_FIELD_OPTION;
use crate::ui::state::{
    GITHUB_RELEASES_URL, RESET_CONFIRMATION_PHRASE, SAMPLE_PREVIEW_LIMIT,
    SYSTEM_DEFAULT_MIC_OPTION, run_blocking,
};
use crate::ui::theme::ThemeTokens;

impl KotodamaApp {
    /// Returns the desktop window title.
    pub fn title(&self) -> String {
        format!("Kotodama — {}", self.active_tab.label())
    }

    /// Resolves the concrete Light or Dark appearance from preference and OS state.
    pub fn resolved_theme(&self) -> ResolvedTheme {
        self.settings.theme_preference.resolve(self.system_is_dark)
    }

    /// Returns Kotodama's custom warm Light or Dark theme.
    pub fn theme(&self) -> Theme {
        theme::kotodama_theme(self.resolved_theme())
    }

    /// Subscribes to live OS light/dark theme change notifications, active mic telemetry, calendar rollover, session timers, and Practice shortcuts.
    pub fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![
            iced::system::theme_changes().map(Message::SystemThemeChanged),
            iced::time::every(Duration::from_secs(60)).map(|_| Message::CalendarDateCheckTick),
        ];

        if self.mic_monitor.is_some()
            || self.mic_recording.is_some()
            || self.practice_recording.is_some()
            || self.practice_state.countdown.is_some()
        {
            subs.push(
                iced::time::every(Duration::from_millis(50)).map(|_| Message::MicMonitorTick),
            );
        }

        if self.practice_state.phase == PracticePhase::ActiveCard {
            subs.push(
                iced::time::every(Duration::from_secs(1)).map(|_| Message::PracticeSessionTick),
            );
        }

        if self.phoneme_model_status.is_downloading() {
            subs.push(
                iced::time::every(Duration::from_millis(100))
                    .map(|_| Message::PhonemeModelDownloadTick),
            );
        }

        if self.active_tab == NavTab::Practice
            && !self.show_setup_modal
            && !self.show_about_modal
            && !self.show_reset_progress_modal
        {
            subs.push(iced::event::listen_with(practice_keyboard_event));
        }

        Subscription::batch(subs)
    }

    /// Processes UI messages and updates application state without crashing on recoverable errors.
    pub fn update(&mut self, message: Message) -> Task<Message> {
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
                    return self.launch_dashboard_refresh();
                }
            }
            Message::SelectPracticeMode(mode) => {
                self.active_mode = mode;
                if self.practice_state.phase == PracticePhase::ActiveCard {
                    self.stop_practice_audio_and_countdown();
                    self.practice_state
                        .prepare_current_card(self.active_mode, self.settings.blind_mode);
                    return self.launch_active_card_background_tasks();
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
            Message::ExportCsvRequested => {
                let db_path = match self
                    .db_path
                    .clone()
                    .ok_or_else(|| anyhow::anyhow!("Local database path is unavailable."))
                    .or_else(|_| storage::default_database_path())
                {
                    Ok(path) => path,
                    Err(err) => {
                        self.report_error(
                            "CSV Export Unavailable",
                            &err,
                            Some("Ensure your system data directory is accessible.".to_string()),
                        );
                        return Task::none();
                    }
                };

                return Task::perform(
                    async move {
                        let picked = rfd::AsyncFileDialog::new()
                            .set_title("Choose Folder for Kotodama CSV Exports")
                            .pick_folder()
                            .await;
                        let Some(folder) = picked else {
                            return Ok(None);
                        };
                        let output_dir = folder.path().to_path_buf();
                        run_blocking(move || {
                            let db = KotodamaDb::open(&db_path)?;
                            export::export_db_to_csv_directory(&db, &output_dir)
                        })
                        .await
                        .map(Some)
                    },
                    Message::CsvExportCompleted,
                );
            }
            Message::CsvExportCompleted(result) => match result {
                Ok(Some(report)) => {
                    let dir_display = report
                        .reviews_path
                        .parent()
                        .map_or_else(|| report.reviews_path.display().to_string(), |p| p.display().to_string());
                    self.last_export_status = Some(format!(
                        "Exported CSV files to {dir_display} ({} reviews, {} kana rows, {} pitch rows).",
                        report.review_rows, report.kana_rows, report.pitch_rows
                    ));
                }
                Ok(None) => {}
                Err(err_msg) => {
                    let err = anyhow::anyhow!(err_msg);
                    self.report_error(
                        "CSV Export Failed",
                        &err,
                        Some("Choose a writable folder and retry exporting.".to_string()),
                    );
                }
            },
            Message::ExportJsonRequested => {
                let db_path = match self
                    .db_path
                    .clone()
                    .ok_or_else(|| anyhow::anyhow!("Local database path is unavailable."))
                    .or_else(|_| storage::default_database_path())
                {
                    Ok(path) => path,
                    Err(err) => {
                        self.report_error(
                            "JSON Export Unavailable",
                            &err,
                            Some("Ensure your system data directory is accessible.".to_string()),
                        );
                        return Task::none();
                    }
                };

                return Task::perform(
                    async move {
                        let picked = rfd::AsyncFileDialog::new()
                            .set_title("Export Kotodama Database as JSON")
                            .set_file_name("kotodama_export.json")
                            .add_filter("JSON", &["json"])
                            .save_file()
                            .await;
                        let Some(file) = picked else {
                            return Ok(None);
                        };
                        let out_path = file.path().to_path_buf();
                        run_blocking(move || {
                            let db = KotodamaDb::open(&db_path)?;
                            export::export_db_to_json(&db, &out_path)?;
                            Ok(out_path)
                        })
                        .await
                        .map(Some)
                    },
                    Message::JsonExportCompleted,
                );
            }
            Message::JsonExportCompleted(result) => match result {
                Ok(Some(path)) => {
                    self.last_export_status =
                        Some(format!("Exported full JSON snapshot to {}.", path.display()));
                }
                Ok(None) => {}
                Err(err_msg) => {
                    let err = anyhow::anyhow!(err_msg);
                    self.report_error(
                        "JSON Export Failed",
                        &err,
                        Some("Choose a writable destination file and retry exporting.".to_string()),
                    );
                }
            },
            Message::RefreshInputDevices => {
                return Task::perform(
                    run_blocking(capture::list_input_devices),
                    Message::InputDevicesLoaded,
                );
            }
            Message::InputDevicesLoaded(result) => match result {
                Ok(devices) => {
                    self.input_devices = devices;
                }
                Err(err_msg) => {
                    let err = anyhow::anyhow!(err_msg);
                    self.report_error(
                        "Microphone Detection Failed",
                        &err,
                        Some("Connect a microphone and click Refresh Mics.".to_string()),
                    );
                }
            },
            Message::SelectInputDevice(choice) => {
                let preferred = if choice == SYSTEM_DEFAULT_MIC_OPTION {
                    None
                } else {
                    Some(choice)
                };
                self.settings.preferred_input_device = preferred;
                self.persist_settings();

                if self.mic_monitor.is_some() {
                    self.mic_monitor = None;
                    self.mic_level = MicLevelSnapshot::default();
                    match MicMonitorHandle::start(
                        self.settings.preferred_input_device.as_deref(),
                        self.settings.vad_rms_threshold,
                        self.settings.mic_input_gain,
                    ) {
                        Ok(handle) => {
                            self.mic_monitor = Some(handle);
                        }
                        Err(err) => {
                            self.report_error(
                                "Microphone Unavailable",
                                &err,
                                Some("Pick System Default or click Refresh Mics.".to_string()),
                            );
                        }
                    }
                }
            }
            Message::SetVadRmsThreshold(value) => {
                let clamped = value.clamp(0.005, 0.15);
                self.settings.vad_rms_threshold = clamped;
                if let Some(monitor) = &self.mic_monitor {
                    monitor.set_vad_threshold(clamped);
                }
                self.persist_settings();
            }
            Message::SetMicInputGain(gain) => {
                let clamped = if gain.is_finite() {
                    gain.clamp(MIN_MIC_INPUT_GAIN, MAX_MIC_INPUT_GAIN)
                } else {
                    DEFAULT_MIC_INPUT_GAIN
                };
                self.settings.mic_input_gain = clamped;
                if let Some(monitor) = &self.mic_monitor {
                    monitor.set_input_gain(clamped);
                }
                self.persist_settings();
            }
            Message::ResetMicInputGain => {
                return self.update(Message::SetMicInputGain(DEFAULT_MIC_INPUT_GAIN));
            }
            Message::SetVadSilenceMs(ms) => {
                self.settings.vad_silence_ms = ms;
                self.persist_settings();
            }
            Message::ToggleMicCalibration => {
                if let Some(session) = self.mic_recording.take() {
                    drop(session);
                }
                if let Some(mut monitor) = self.mic_monitor.take() {
                    monitor.stop();
                    self.mic_level = MicLevelSnapshot::default();
                } else {
                    match MicMonitorHandle::start(
                        self.settings.preferred_input_device.as_deref(),
                        self.settings.vad_rms_threshold,
                        self.settings.mic_input_gain,
                    ) {
                        Ok(handle) => {
                            self.mic_level = handle.snapshot();
                            self.mic_monitor = Some(handle);
                        }
                        Err(err) => {
                            self.report_error(
                                "Could Not Start Mic Calibration",
                                &err,
                                Some("Verify your microphone is plugged in and permissions allow audio capture.".to_string()),
                            );
                        }
                    }
                }
            }
            Message::MicMonitorTick => {
                if let Some(session) = self.mic_recording.as_ref() {
                    self.mic_level = session.snapshot();
                    if let Some(err_msg) = session.take_error() {
                        self.mic_recording = None;
                        self.mic_level = MicLevelSnapshot::default();
                        let err = anyhow::anyhow!(err_msg);
                        self.report_error(
                            "Microphone Stream Interrupted",
                            &err,
                            Some("Check your microphone connection and try again.".to_string()),
                        );
                    } else if session.is_finished()
                        && let Some(finished_session) = self.mic_recording.take()
                    {
                        self.finalize_test_recording(finished_session);
                    }
                } else if let Some(monitor) = self.mic_monitor.as_ref() {
                    self.mic_level = monitor.snapshot();
                    if let Some(err_msg) = monitor.take_error() {
                        self.mic_monitor = None;
                        self.mic_level = MicLevelSnapshot::default();
                        let err = anyhow::anyhow!(err_msg);
                        self.report_error(
                            "Microphone Monitor Interrupted",
                            &err,
                            Some("Reconnect your microphone or switch input devices.".to_string()),
                        );
                    }
                }

                if let Some(session) = self.practice_recording.as_ref() {
                    self.practice_mic_level = session.snapshot();
                    if let Some(err_msg) = session.take_error() {
                        self.practice_recording = None;
                        self.practice_mic_level = MicLevelSnapshot::default();
                        let err = anyhow::anyhow!(err_msg);
                        self.report_error(
                            "Practice Microphone Interrupted",
                            &err,
                            Some("Check your microphone connection and press R to record again.".to_string()),
                        );
                    } else if session.is_finished()
                        && let Some(finished_session) = self.practice_recording.take()
                    {
                        return self.finalize_practice_recording(finished_session);
                    }
                }

                if self.practice_state.advance_countdown(Instant::now())
                    && self.active_tab == NavTab::Practice
                    && self.practice_state.phase == PracticePhase::ActiveCard
                    && self.practice_recording.is_none()
                {
                    self.start_practice_recording();
                }
            }
            Message::ToggleTestRecording => {
                if let Some(mut monitor) = self.mic_monitor.take() {
                    monitor.stop();
                }
                if let Some(session) = self.mic_recording.take() {
                    self.finalize_test_recording(session);
                } else {
                    let vad_config = VadConfig::from_settings(&self.settings);
                    match RecordingSession::start(
                        self.settings.preferred_input_device.as_deref(),
                        vad_config,
                    ) {
                        Ok(session) => {
                            self.mic_level = session.snapshot();
                            self.mic_recording = Some(session);
                        }
                        Err(err) => {
                            self.report_error(
                                "Could Not Start Test Recording",
                                &err,
                                Some("Check your microphone selection in Settings and try again.".to_string()),
                            );
                        }
                    }
                }
            }
            Message::PlayTestTake => {
                let Some(take) = self.last_test_take.as_ref() else {
                    self.report_warning(
                        "No Test Recording Yet",
                        "Record a short test clip first to preview playback.",
                        None,
                    );
                    return Task::none();
                };
                let audio = take.playable_audio().clone();
                if audio.samples.is_empty() {
                    self.report_warning(
                        "Empty Test Recording",
                        "The recorded clip contained zero audio samples.",
                        Some("Speak louder or adjust your VAD threshold and try again.".to_string()),
                    );
                    return Task::none();
                }
                let speed = self.settings.playback_speed;
                self.is_playing_test_take = true;
                return Task::perform(
                    run_blocking(move || playback::play_decoded_audio(audio, speed)),
                    Message::TestTakePlaybackFinished,
                );
            }
            Message::TestTakePlaybackFinished(result) => {
                self.is_playing_test_take = false;
                if let Err(err_msg) = result {
                    let err = anyhow::anyhow!(err_msg);
                    self.report_error(
                        "Test Playback Failed",
                        &err,
                        Some("Verify your output speaker or headphone device is connected.".to_string()),
                    );
                }
            }
            Message::SelectSetupSourceMode(mode) => {
                self.setup_state.source_mode = mode;
            }
            Message::CollectionPathChanged(path) => {
                self.update_collection_path(path);
            }
            Message::MediaDirChanged(path) => {
                self.setup_state.media_dir_input = path;
                self.setup_state.refresh_preview_audio_issues();
            }
            Message::AnkiConnectUrlChanged(url) => {
                self.setup_state.ankiconnect_url_input = url;
            }
            Message::BrowseCollectionFile => {
                return Task::perform(
                    async {
                        let picked = rfd::AsyncFileDialog::new()
                            .set_title("Select Anki collection.anki2")
                            .add_filter("Anki Collection", &["anki2"])
                            .pick_file()
                            .await;
                        Ok(picked.map(|handle| handle.path().to_path_buf()))
                    },
                    Message::CollectionFilePicked,
                );
            }
            Message::CollectionFilePicked(result) => match result {
                Ok(Some(path)) => {
                    self.update_collection_path(path.display().to_string());
                }
                Ok(None) => {}
                Err(err_msg) => {
                    let err = anyhow::anyhow!(err_msg);
                    self.report_error(
                        "File Picker Unavailable",
                        &err,
                        Some("You can paste the path to collection.anki2 directly into the text field.".to_string()),
                    );
                }
            },
            Message::BrowseMediaDir => {
                return Task::perform(
                    async {
                        let picked = rfd::AsyncFileDialog::new()
                            .set_title("Select collection.media Folder")
                            .pick_folder()
                            .await;
                        Ok(picked.map(|handle| handle.path().to_path_buf()))
                    },
                    Message::MediaDirPicked,
                );
            }
            Message::MediaDirPicked(result) => match result {
                Ok(Some(path)) => {
                    self.setup_state.media_dir_input = path.display().to_string();
                    self.setup_state.refresh_preview_audio_issues();
                }
                Ok(None) => {}
                Err(err_msg) => {
                    let err = anyhow::anyhow!(err_msg);
                    self.report_error(
                        "Folder Picker Unavailable",
                        &err,
                        Some("Enter the collection.media directory path directly in the text field.".to_string()),
                    );
                }
            },
            Message::LoadCollection => {
                let source = match self.setup_state.build_deck_source() {
                    Ok(source) => source,
                    Err(err) => {
                        self.report_error(
                            "Invalid Anki Source",
                            &err,
                            Some("Select a valid collection.anki2 file or check your AnkiConnect URL.".to_string()),
                        );
                        return Task::none();
                    }
                };

                self.setup_state.is_busy = true;
                self.setup_state.busy_label = Some("Inspecting Anki collection...".to_string());

                return Task::perform(
                    run_blocking(move || reader::inspect_collection(&source)),
                    Message::CollectionLoaded,
                );
            }
            Message::CollectionLoaded(result) => {
                self.setup_state.is_busy = false;
                self.setup_state.busy_label = None;

                match result {
                    Ok((summary, discovered_media)) => {
                        let empty_decks = summary.decks.is_empty();
                        self.setup_state.set_collection(summary, discovered_media);
                        if empty_decks {
                            self.report_warning(
                                "No Decks Found",
                                "The selected Anki collection did not report any decks.",
                                Some("Verify you opened the right profile's collection.anki2.".to_string()),
                            );
                        } else if let Some(selected_deck) = self.setup_state.selected_deck_name.clone() {
                            return self.dispatch_load_samples(selected_deck);
                        }
                    }
                    Err(err_msg) => {
                        let err = anyhow::anyhow!(err_msg);
                        self.report_error(
                            "Could Not Load Anki Collection",
                            &err,
                            Some("Check the collection.anki2 path or confirm Anki is running with AnkiConnect.".to_string()),
                        );
                    }
                }
            }
            Message::SelectDeck(deck_name) => {
                self.setup_state.selected_deck_name = Some(deck_name.clone());
                self.setup_state.audio_report = None;
                return self.dispatch_load_samples(deck_name);
            }
            Message::DeckSamplesLoaded(result) => {
                self.setup_state.is_busy = false;
                self.setup_state.busy_label = None;

                match result {
                    Ok(notes) => {
                        let no_notes = notes.is_empty();
                        self.setup_state
                            .set_sample_notes(notes, &self.deck_workspace.saved_mappings);
                        if no_notes && let Some(deck) = &self.setup_state.selected_deck_name {
                            self.report_warning(
                                "No Learned Cards Found",
                                format!("Deck '{deck}' currently has no graduated cards (queue = 2)."),
                                Some("Study new cards in Anki until they graduate, or choose another deck.".to_string()),
                            );
                        }
                    }
                    Err(err_msg) => {
                        let err = anyhow::anyhow!(err_msg);
                        self.report_error(
                            "Could Not Load Deck Notes",
                            &err,
                            Some("Choose another deck or reload the Anki collection.".to_string()),
                        );
                    }
                }
            }
            Message::MapWordField(field) => {
                self.setup_state.draft_mapping.word_field = field;
                self.sync_active_mapping_changes();
            }
            Message::MapKanaField(field) => {
                self.setup_state.draft_mapping.kana_field = field;
                self.sync_active_mapping_changes();
            }
            Message::MapSentenceField(field) => {
                self.setup_state.draft_mapping.sentence_field = normalize_optional_field(field);
                self.sync_active_mapping_changes();
            }
            Message::MapSentenceKanaField(field) => {
                self.setup_state.draft_mapping.sentence_kana_field =
                    normalize_optional_field(field);
                self.sync_active_mapping_changes();
            }
            Message::MapWordAudioField(field) => {
                self.setup_state.draft_mapping.word_audio_field = field;
                self.sync_active_mapping_changes();
            }
            Message::MapSentenceAudioField(field) => {
                self.setup_state.draft_mapping.sentence_audio_field =
                    normalize_optional_field(field);
                self.sync_active_mapping_changes();
            }
            Message::PrevPreviewCard => {
                if self.setup_state.sample_index > 0 {
                    self.setup_state.sample_index -= 1;
                    self.setup_state.refresh_preview_audio_issues();
                }
            }
            Message::NextPreviewCard => {
                if self.setup_state.sample_index + 1 < self.setup_state.sample_notes.len() {
                    self.setup_state.sample_index += 1;
                    self.setup_state.refresh_preview_audio_issues();
                }
            }
            Message::PlayPreviewAudio { sentence } => {
                return self.handle_play_preview_audio(sentence);
            }
            Message::AudioPlaybackFinished(result) => {
                self.setup_state.is_playing_audio = false;
                if let Err(err_msg) = result {
                    let err = anyhow::anyhow!(err_msg);
                    self.report_error(
                        "Audio Playback Failed",
                        &err,
                        Some("Verify your audio clip exists in collection.media and your output device is connected.".to_string()),
                    );
                }
            }
            Message::ValidateAndSaveDeck => {
                return self.handle_validate_and_save_deck();
            }
            Message::DeckImportCompleted(result) => {
                self.setup_state.is_busy = false;
                self.setup_state.busy_label = None;

                match result {
                    Ok((config, cards, sync_report)) => {
                        let audio_report = sync_report.audio_report.clone();
                        self.deck_workspace
                            .saved_mappings
                            .insert(config.deck_name.clone(), config.field_mapping.clone());
                        self.deck_workspace.active_deck = Some(config);
                        self.loaded_cards = cards;
                        self.setup_state.audio_report = Some(audio_report.clone());
                        self.last_deck_sync_status = Some(sync_report.summary_line());
                        self.persist_deck_workspace();

                        if audio_report.has_issues() {
                            self.report_warning(
                                "Audio Quality Warnings Detected",
                                audio_report.summary_line(),
                                Some("Use Auto-Exclude Invalid Audio Cards below or click Continue to Practice.".to_string()),
                            );
                        } else {
                            self.show_setup_modal = false;
                        }
                    }
                    Err(err_msg) => {
                        let err = anyhow::anyhow!(err_msg);
                        self.report_error(
                            "Deck Import Failed",
                            &err,
                            Some("Check your field mappings, collection path, and media directory, then retry.".to_string()),
                        );
                    }
                }
            }
            Message::OpenSetupModal => {
                self.stop_mic_activity();
                self.stop_practice_audio_and_countdown();
                self.show_setup_modal = true;
            }
            Message::CloseSetupModal => {
                self.show_setup_modal = false;
            }
            Message::SyncActiveDeckFromAnki => {
                return self.launch_sync_active_deck();
            }
            Message::DeckSyncCompleted(result) => {
                self.is_syncing_deck = false;
                match result {
                    Ok(DeckSyncOutcome {
                        deck_config: mut config,
                        cards,
                        sync_report,
                        discovered_media,
                    }) => {
                        let audio_report = sync_report.audio_report.clone();
                        if let Some(dir) = discovered_media {
                            config.source.set_media_dir(dir.clone());
                            self.setup_state.media_dir_input = dir.display().to_string();
                        }
                        self.deck_workspace
                            .saved_mappings
                            .insert(config.deck_name.clone(), config.field_mapping.clone());
                        self.deck_workspace.active_deck = Some(config);
                        self.loaded_cards = cards;
                        self.setup_state.audio_report = Some(audio_report.clone());
                        self.last_deck_sync_status = Some(sync_report.summary_line());
                        self.persist_deck_workspace();

                        if audio_report.has_issues() {
                            self.report_warning(
                                "Audio Quality Warnings Detected During Sync",
                                audio_report.summary_line(),
                                Some("Open Manage / Re-import Deck or Excluded Cards below to auto-exclude flagged clips.".to_string()),
                            );
                        }
                    }
                    Err(err_msg) => {
                        let err = anyhow::anyhow!(err_msg);
                        self.report_error(
                            "Deck Sync Failed",
                            &err,
                            Some("Your previously persisted cards and FSRS progress remain intact. Verify Anki is accessible and retry.".to_string()),
                        );
                    }
                }
            }
            Message::ToggleAutoSyncOnLaunch(enabled) => {
                self.settings.auto_sync_deck_on_launch = enabled;
                self.persist_settings();
            }
            Message::ExcludePreviewCard => {
                let Some(deck_name) = self.active_or_selected_deck_name().map(str::to_string) else {
                    return Task::none();
                };
                let Some(card) = self.setup_state.current_preview_card() else {
                    return Task::none();
                };
                if self.deck_workspace.exclude_card(
                    &deck_name,
                    card.card_id,
                    Some(card.display_label()),
                ) {
                    self.persist_deck_workspace();
                }
            }
            Message::RestoreCard { deck_name, card_id } => {
                if self.deck_workspace.restore_card(&deck_name, card_id) {
                    if self.deck_workspace.excluded_count_for_deck(&deck_name) == 0 {
                        self.setup_state.show_excluded_list = false;
                    }
                    self.persist_deck_workspace();
                }
            }
            Message::AutoExcludeInvalidAudioCards => {
                let Some(deck_name) = self.active_or_selected_deck_name().map(str::to_string) else {
                    return Task::none();
                };
                let added = self
                    .deck_workspace
                    .exclude_invalid_audio_cards(&deck_name, &self.loaded_cards);
                if added > 0 {
                    self.persist_deck_workspace();
                } else {
                    self.report_warning(
                        "No New Invalid Cards",
                        "All flagged cards for this deck are already excluded or no invalid clips were found.",
                        None,
                    );
                }
            }
            Message::RestoreAllExcludedCards(deck_name) => {
                if self.deck_workspace.restore_all_for_deck(&deck_name) > 0 {
                    self.setup_state.show_excluded_list = false;
                    self.persist_deck_workspace();
                }
            }
            Message::ToggleExcludedCardsList => {
                self.setup_state.show_excluded_list = !self.setup_state.show_excluded_list;
            }
            Message::PracticeStartSession { extra_study } => {
                return self.handle_practice_start_session(extra_study);
            }
            Message::PracticeDeckPrepared(result) => {
                return self.handle_practice_deck_prepared(result);
            }
            Message::PracticeEndSession => {
                self.stop_practice_audio_and_countdown();
                self.practice_state.reset_to_lobby();
            }
            Message::PracticeContinueExtra => {
                self.practice_state.cap_override_active = true;
                if self.practice_state.current_index < self.practice_state.queue.len() {
                    self.practice_state.phase = PracticePhase::ActiveCard;
                    self.practice_state
                        .prepare_current_card(self.active_mode, self.settings.blind_mode);
                    return self.launch_active_card_background_tasks();
                }
                return self.handle_practice_start_session(true);
            }
            Message::PracticeSelectTargetClip(clip) => {
                if self.practice_state.phase == PracticePhase::ActiveCard
                    && self.practice_state.target_clip != clip
                {
                    self.stop_practice_audio_and_countdown();
                    self.practice_state.switch_target_clip(clip);
                    return self.launch_reference_decode_task();
                }
            }
            Message::PracticeSelectMora(index) => {
                self.practice_state.selected_mora_index = Some(index);
            }
            Message::PracticeRevealText => {
                self.practice_state.text_revealed = true;
            }
            Message::PracticeToggleShadowAutoRecord(enabled) => {
                self.practice_state.shadow_auto_record = enabled;
                if !enabled {
                    self.practice_state.cancel_countdown();
                }
            }
            Message::PracticeStartShadowFlow => {
                if self.practice_state.phase == PracticePhase::ActiveCard
                    && self.practice_recording.is_none()
                    && !self.practice_state.is_playing_reference
                {
                    self.practice_state.cancel_countdown();
                    self.practice_state.awaiting_shadow_countdown = true;
                    return self.handle_practice_play_reference();
                }
            }
            Message::PracticePlayReference => {
                if self.practice_state.phase == PracticePhase::ActiveCard
                    && self.practice_recording.is_none()
                    && !self.practice_state.is_playing_reference
                {
                    if self.active_mode == PracticeMode::CombinedShadowing
                        && self.practice_state.shadow_auto_record
                    {
                        self.practice_state.awaiting_shadow_countdown = true;
                    }
                    return self.handle_practice_play_reference();
                }
            }
            Message::PracticeReferenceDecoded { generation, result } => {
                if generation != self.practice_state.card_generation {
                    return Task::none();
                }
                self.practice_state.is_decoding_reference = false;
                match result {
                    Ok((decoded, contour)) => {
                        self.practice_state.reference_audio = Some(decoded);
                        self.practice_state.reference_contour = contour;
                        self.practice_state.reference_audio_error = None;
                    }
                    Err(err_msg) => {
                        self.practice_state.reference_audio_error = Some(err_msg);
                    }
                }
            }
            Message::PracticeReferencePlaybackFinished { generation, result } => {
                self.practice_state.is_playing_reference = false;
                if generation != self.practice_state.card_generation {
                    return Task::none();
                }
                if let Err(err_msg) = result {
                    self.practice_state.awaiting_shadow_countdown = false;
                    let err = anyhow::anyhow!(err_msg);
                    self.report_error(
                        "Reference Playback Failed",
                        &err,
                        Some("Verify your media directory and audio output device are connected.".to_string()),
                    );
                } else if self.practice_state.awaiting_shadow_countdown
                    && self.active_tab == NavTab::Practice
                    && self.practice_state.phase == PracticePhase::ActiveCard
                {
                    self.practice_state.start_countdown(Instant::now());
                }
            }
            Message::PracticeToggleRecording => {
                if self.practice_state.phase != PracticePhase::ActiveCard {
                    return Task::none();
                }
                if let Some(session) = self.practice_recording.take() {
                    return self.finalize_practice_recording(session);
                }
                self.practice_state.cancel_countdown();
                self.start_practice_recording();
            }
            Message::PracticeTakeEvaluated {
                take_generation,
                result,
            } => {
                if take_generation != self.practice_state.take_generation {
                    return Task::none();
                }
                self.practice_state.is_scoring = false;
                match result {
                    Ok(evaluation) => {
                        self.practice_state.last_evaluation = Some(evaluation);
                    }
                    Err(err_msg) => {
                        let err = anyhow::anyhow!(err_msg);
                        self.report_error(
                            "Pronunciation Scoring Failed",
                            &err,
                            Some("Speak clearly into the microphone or re-record your take.".to_string()),
                        );
                    }
                }
            }
            Message::PracticePlayUserTake => {
                if self.practice_state.phase != PracticePhase::ActiveCard
                    || self.practice_recording.is_some()
                    || self.practice_state.is_playing_user_take
                {
                    return Task::none();
                }
                let Some(take) = self.practice_state.last_take.as_ref() else {
                    self.report_warning(
                        "No Recorded Take Yet",
                        "Press R to record your pronunciation first, then press T to play it back.",
                        None,
                    );
                    return Task::none();
                };
                let audio = take.playable_audio().clone();
                if audio.samples.is_empty() {
                    self.report_warning(
                        "Empty Recording",
                        "The recorded take contained zero playable samples.",
                        Some("Check your microphone input level in Settings and try again.".to_string()),
                    );
                    return Task::none();
                }
                self.practice_state.is_playing_user_take = true;
                let speed = self.settings.playback_speed;
                return Task::perform(
                    run_blocking(move || playback::play_decoded_audio(audio, speed)),
                    Message::PracticeUserTakePlaybackFinished,
                );
            }
            Message::PracticeUserTakePlaybackFinished(result) => {
                self.practice_state.is_playing_user_take = false;
                if let Err(err_msg) = result {
                    let err = anyhow::anyhow!(err_msg);
                    self.report_error(
                        "Take Playback Failed",
                        &err,
                        Some("Verify your audio output device is connected.".to_string()),
                    );
                }
            }
            Message::PracticeSubmitRating { rating, is_manual } => {
                return self.handle_practice_submit_rating(rating, is_manual);
            }
            Message::PracticeReviewCommitted {
                card_generation,
                was_manual_override,
                result,
            } => {
                if card_generation != self.practice_state.card_generation {
                    return Task::none();
                }
                self.practice_state.is_committing = false;
                match result {
                    Ok((outcome, streak, latest_pitch)) => {
                        self.streak = streak;
                        self.dashboard_state.snapshot.streak = self.streak.clone();
                        if let Some(pitch_err) = latest_pitch
                            && let Some(card) = self.practice_state.current_card()
                        {
                            let card_id = card.card_id;
                            for loaded in &mut self.loaded_cards {
                                if loaded.card_id == card_id {
                                    loaded.last_pitch_error_percent = Some(pitch_err);
                                }
                            }
                            for queued in &mut self.practice_state.queue {
                                if queued.card_id == card_id {
                                    queued.last_pitch_error_percent = Some(pitch_err);
                                }
                            }
                        }

                        let eval_snapshot = self.practice_state.last_evaluation.clone();
                        self.practice_state.record_committed_card(
                            eval_snapshot.as_ref(),
                            was_manual_override,
                            outcome.applied_rating,
                        );
                        self.practice_state.current_index =
                            self.practice_state.current_index.saturating_add(1);

                        if !self.practice_state.cap_override_active
                            && self.streak.is_daily_goal_met()
                        {
                            self.practice_state.summary.daily_cap_reached = true;
                            self.practice_state.phase = PracticePhase::SessionComplete {
                                cap_reached: true,
                            };
                            self.practice_state.card_started_at = None;
                            return Task::none();
                        }

                        if self.practice_state.current_index >= self.practice_state.queue.len() {
                            self.practice_state.phase = PracticePhase::SessionComplete {
                                cap_reached: false,
                            };
                            self.practice_state.card_started_at = None;
                            return Task::none();
                        }

                        self.practice_state
                            .prepare_current_card(self.active_mode, self.settings.blind_mode);
                        return self.launch_active_card_background_tasks();
                    }
                    Err(err_msg) => {
                        let err = anyhow::anyhow!(err_msg);
                        self.report_error(
                            "Could Not Save Review",
                            &err,
                            Some("Ensure your local Kotodama database is writable and retry rating.".to_string()),
                        );
                    }
                }
            }
            Message::PracticeCardContextLoaded {
                card_generation,
                result,
            } => {
                if card_generation != self.practice_state.card_generation {
                    return Task::none();
                }
                if let Ok((state, previews)) = result {
                    self.practice_state.current_fsrs_state = state;
                    self.practice_state.preview_intervals_days = Some(previews);
                }
            }
            Message::PracticeSkipCard => {
                if self.practice_state.phase != PracticePhase::ActiveCard
                    || self.practice_state.is_committing
                {
                    return Task::none();
                }
                self.stop_practice_audio_and_countdown();
                self.practice_state.current_index =
                    self.practice_state.current_index.saturating_add(1);
                if self.practice_state.current_index >= self.practice_state.queue.len() {
                    self.practice_state.phase = PracticePhase::SessionComplete {
                        cap_reached: false,
                    };
                    self.practice_state.card_started_at = None;
                    return Task::none();
                }
                self.practice_state
                    .prepare_current_card(self.active_mode, self.settings.blind_mode);
                return self.launch_active_card_background_tasks();
            }
            Message::PracticeKeyShortcut(action) => {
                return self.handle_practice_shortcut(action);
            }
            Message::PracticeSessionTick => {
                let today = Local::now().date_naive();
                self.reconcile_local_date_rollover(today);
                if self.practice_state.phase == PracticePhase::ActiveCard {
                    self.practice_state.session_elapsed_ms =
                        self.practice_state.session_elapsed_ms.saturating_add(1000);
                    if !self.practice_state.cap_override_active
                        && matches!(self.streak.daily_goal, DailyGoal::Minutes(_))
                    {
                        let effective_minutes = self
                            .practice_state
                            .effective_today_minutes(self.streak.minutes_practiced_today);
                        if let DailyGoal::Minutes(goal) = self.streak.daily_goal
                            && effective_minutes >= goal
                        {
                            let added = self.practice_state.take_newly_elapsed_minutes();
                            if added > 0 {
                                self.streak.minutes_practiced_today =
                                    self.streak.minutes_practiced_today.saturating_add(added);
                                self.streak.last_practice_date = Some(today);
                                if self.streak.current_streak_days == 0 {
                                    self.streak.current_streak_days = 1;
                                    if self.streak.longest_streak_days == 0 {
                                        self.streak.longest_streak_days = 1;
                                    }
                                }
                                self.dashboard_state.snapshot.streak = self.streak.clone();
                                if let Some(db_path) = self.db_path.as_deref()
                                    && let Ok(db) = KotodamaDb::open(db_path)
                                {
                                    let _ = db.save_daily_streak(&self.streak);
                                }
                            }
                            self.stop_practice_audio_and_countdown();
                            self.practice_state.summary.session_duration_ms =
                                self.practice_state.session_elapsed_ms;
                            self.practice_state.summary.daily_cap_reached = true;
                            self.practice_state.phase = PracticePhase::SessionComplete {
                                cap_reached: true,
                            };
                            self.practice_state.card_started_at = None;
                        }
                    }
                }
            }
            Message::CalendarDateCheckTick => {
                self.reconcile_local_date_rollover(Local::now().date_naive());
            }
            Message::DashboardRefreshRequested => {
                return self.launch_dashboard_refresh();
            }
            Message::DashboardLoaded(result) => {
                self.dashboard_state.is_loading = false;
                match result {
                    Ok(mut snapshot) => {
                        snapshot.streak.daily_goal = self.settings.daily_goal;
                        self.streak = snapshot.streak.clone();

                        if let Some(selected_kana) = &self.dashboard_state.selected_kana
                            && !snapshot
                                .kana_stats
                                .iter()
                                .any(|stats| &stats.kana == selected_kana)
                        {
                            self.dashboard_state.selected_kana = None;
                        }
                        if let Some(selected_card_id) = self.dashboard_state.selected_pitch_card_id
                            && !snapshot
                                .card_pitch_summaries
                                .iter()
                                .any(|summary| summary.card_id == selected_card_id)
                        {
                            self.dashboard_state.selected_pitch_card_id = None;
                        }

                        self.dashboard_state.snapshot = snapshot;
                        self.dashboard_state.has_loaded = true;
                    }
                    Err(err_msg) => {
                        let err = anyhow::anyhow!(err_msg);
                        self.report_error(
                            "Dashboard Refresh Failed",
                            &err,
                            Some("Ensure your local Kotodama database is accessible and click Refresh.".to_string()),
                        );
                    }
                }
            }
            Message::DashboardSelectTimeRange(range) => {
                self.dashboard_state.time_range = range;
            }
            Message::DashboardSelectKanaSort(order) => {
                self.dashboard_state.kana_sort = order;
            }
            Message::DashboardKanaFilterChanged(query) => {
                self.dashboard_state.kana_filter = query;
            }
            Message::DashboardSelectKana(kana) => {
                self.dashboard_state.selected_kana = kana;
            }
            Message::DashboardPitchCardFilterChanged(query) => {
                self.dashboard_state.pitch_card_filter = query;
            }
            Message::DashboardSelectPitchCard(card_id) => {
                self.dashboard_state.selected_pitch_card_id = card_id;
            }
            Message::DownloadPhonemeModel => {
                return self.start_phoneme_model_download();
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
                return self.start_phoneme_model_download();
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
                        self.phoneme_model_status = status.clone();
                        if let PhonemeModelStatus::Ready { cache_dir, .. } = status {
                            return self.launch_load_phoneme_session(cache_dir);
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
                            return Task::none();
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
                            let err = anyhow::anyhow!(msg);
                            self.report_error(
                                "Phoneme Model Download Failed",
                                &err,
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
                    }
                    Err(err_msg) => {
                        self.phoneme_scorer = None;
                        self.phoneme_model_status = PhonemeModelStatus::Error {
                            message: err_msg.clone(),
                            is_offline: false,
                        };
                        let err = anyhow::anyhow!(err_msg);
                        self.report_error(
                            "Could Not Load Phoneme Model",
                            &err,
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
                return iced::clipboard::write(GITHUB_RELEASES_URL.to_string());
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
                    return Task::none();
                }
                let db_path = match self
                    .db_path
                    .clone()
                    .ok_or_else(|| anyhow::anyhow!("Local database path is unavailable."))
                    .or_else(|_| storage::default_database_path())
                {
                    Ok(path) => path,
                    Err(err) => {
                        self.report_error(
                            "Database Unavailable",
                            &err,
                            Some("Ensure your system data directory is writable.".to_string()),
                        );
                        return Task::none();
                    }
                };
                let daily_goal = self.settings.daily_goal;
                self.is_resetting_progress = true;
                return Task::perform(
                    run_blocking(move || {
                        let mut db = KotodamaDb::open(&db_path)?;
                        db.reset_all_progress(daily_goal)
                    }),
                    Message::ResetProgressCompleted,
                );
            }
            Message::ResetProgressCompleted(result) => {
                self.is_resetting_progress = false;
                match result {
                    Ok(fresh_streak) => {
                        self.streak = fresh_streak.clone();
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
                        let err = anyhow::anyhow!(err_msg);
                        self.report_error(
                            "Could Not Reset Progress",
                            &err,
                            Some(
                                "Ensure your local Kotodama database is writable and try again."
                                    .to_string(),
                            ),
                        );
                    }
                }
            }
            Message::DismissToast(id) => {
                self.toasts.retain(|toast| toast.id != id);
            }
            Message::ClearAllToasts => {
                self.toasts.clear();
            }
        }
        Task::none()
    }

    /// Builds the root Iced widget tree including navigation sidebar, top bar, active view, onboarding modal, and toast overlay.
    pub fn view(&self) -> Element<'_, Message> {
        let resolved_theme = self.resolved_theme();
        let colors = theme::tokens(resolved_theme);

        let sidebar = self.render_sidebar(colors);
        let top_bar = self.render_top_bar(resolved_theme, colors);

        let active_content = match self.active_tab {
            NavTab::Practice => practice::view(
                &self.practice_state,
                self.active_mode,
                &self.settings,
                &self.streak,
                PracticeDeckStatus {
                    has_deck: self.deck_workspace.active_deck.is_some(),
                    active_card_count: self.active_practice_cards().len(),
                    excluded_card_count: self.excluded_count_for_active_deck(),
                },
                PracticeMicViewState {
                    is_recording: self.practice_recording.is_some(),
                    mic_level: self.practice_mic_level,
                    elapsed_ms: self
                        .practice_recording
                        .as_ref()
                        .map_or(0, RecordingSession::elapsed_ms),
                },
                &self.phoneme_model_status,
                resolved_theme,
            ),
            NavTab::Dashboard => dashboard::view(
                &self.dashboard_state,
                &self.streak,
                self.last_export_status.as_deref(),
                resolved_theme,
            ),
            NavTab::Settings => self.render_settings(resolved_theme, colors),
        };

        let content_area = scrollable(
            column![active_content]
                .spacing(20)
                .padding(28)
                .width(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill);

        let main_pane = container(
            column![top_bar, content_area]
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .style(theme::app_shell_style);

        let shell = row![sidebar, main_pane]
            .width(Length::Fill)
            .height(Length::Fill);

        let mut layers: Vec<Element<'_, Message>> = vec![shell.into()];
        if self.show_setup_modal {
            layers.push(opaque(self.render_setup_modal(resolved_theme, colors)));
        }
        if self.show_about_modal {
            layers.push(opaque(self.render_about_modal(colors)));
        }
        if self.show_reset_progress_modal {
            layers.push(opaque(self.render_reset_progress_modal(colors)));
        }
        if !self.toasts.is_empty() {
            layers.push(self.render_toast_overlay(colors));
        }

        if layers.len() == 1 {
            layers
                .pop()
                .unwrap_or_else(|| container(text("")).into())
        } else {
            stack(layers)
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        }
    }

    fn update_collection_path(&mut self, new_path: String) {
        let old_inferred = (!self.setup_state.collection_path_input.trim().is_empty())
            .then(|| reader::infer_media_dir(&PathBuf::from(self.setup_state.collection_path_input.trim())))
            .map(|path| path.display().to_string());

        let should_update_media = self.setup_state.media_dir_input.trim().is_empty()
            || old_inferred.as_deref() == Some(self.setup_state.media_dir_input.trim());

        self.setup_state.collection_path_input = new_path.clone();
        if should_update_media {
            let trimmed = new_path.trim();
            self.setup_state.media_dir_input = if trimmed.is_empty() {
                String::new()
            } else {
                reader::infer_media_dir(&PathBuf::from(trimmed))
                    .display()
                    .to_string()
            };
        }
        self.setup_state.refresh_preview_audio_issues();
    }

    fn sync_active_mapping_changes(&mut self) {
        if let Some(deck_name) = &self.setup_state.selected_deck_name {
            self.deck_workspace
                .saved_mappings
                .insert(deck_name.clone(), self.setup_state.draft_mapping.clone());
        }
        self.setup_state.refresh_preview_audio_issues();
    }

    fn dispatch_load_samples(&mut self, deck_name: String) -> Task<Message> {
        let source = match self.setup_state.build_deck_source() {
            Ok(source) => source,
            Err(err) => {
                self.report_error(
                    "Invalid Anki Source",
                    &err,
                    Some("Verify your Anki collection path or AnkiConnect URL.".to_string()),
                );
                return Task::none();
            }
        };

        self.setup_state.is_busy = true;
        self.setup_state.busy_label = Some(format!("Loading learned cards from {deck_name}..."));

        Task::perform(
            run_blocking(move || {
                reader::load_learned_notes(&source, &deck_name, Some(SAMPLE_PREVIEW_LIMIT))
            }),
            Message::DeckSamplesLoaded,
        )
    }

    fn handle_play_preview_audio(&mut self, sentence: bool) -> Task<Message> {
        let Some(card) = self.setup_state.current_preview_card() else {
            self.report_warning(
                "No Sample Card Selected",
                "Select a deck with learned cards before playing test audio.",
                None,
            );
            return Task::none();
        };

        let filename = if sentence {
            card.sentence_audio.unwrap_or_default()
        } else {
            card.word_audio
        };

        let Some(media_dir) = self.setup_state.effective_media_dir() else {
            let err = anyhow::anyhow!("Media directory path is not configured.");
            self.report_error(
                "Media Directory Missing",
                &err,
                Some("Select your collection.media folder in Setup Step 1.".to_string()),
            );
            return Task::none();
        };

        let Some(audio_path) = validator::resolve_media_path(&media_dir, &filename) else {
            let err = anyhow::anyhow!("No valid audio filename was extracted for this card.");
            self.report_error(
                "No Audio Clip Found",
                &err,
                Some("Check that your Word Audio or Sentence Audio field contains a [sound:...] tag.".to_string()),
            );
            return Task::none();
        };

        self.setup_state.is_playing_audio = true;
        let speed = self.settings.playback_speed;
        Task::perform(
            run_blocking(move || playback::play_audio_file_at_speed(&audio_path, speed)),
            Message::AudioPlaybackFinished,
        )
    }

    fn stop_mic_activity(&mut self) {
        if let Some(mut monitor) = self.mic_monitor.take() {
            monitor.stop();
        }
        if let Some(session) = self.mic_recording.take() {
            drop(session);
        }
        self.mic_level = MicLevelSnapshot::default();
    }

    fn finalize_test_recording(&mut self, session: RecordingSession) {
        self.mic_level = MicLevelSnapshot::default();
        match session.finish() {
            Ok(take) => {
                if !take.speech_detected {
                    self.report_warning(
                        "No Speech Above VAD Threshold",
                        "No frames crossed the active VAD sensitivity threshold during that take.",
                        Some("Speak closer to the mic or lower the VAD sensitivity slider.".to_string()),
                    );
                }
                self.last_test_take = Some(take);
            }
            Err(err) => {
                self.report_error(
                    "Test Recording Failed",
                    &err,
                    Some("Check your microphone connection and try recording again.".to_string()),
                );
            }
        }
    }

    fn stop_practice_audio_and_countdown(&mut self) {
        if let Some(session) = self.practice_recording.take() {
            drop(session);
        }
        self.practice_mic_level = MicLevelSnapshot::default();
        self.practice_state.cancel_countdown();
        self.practice_state.is_playing_reference = false;
        self.practice_state.is_playing_user_take = false;
    }

    pub(super) fn resolve_practice_card_audio_path(
        &self,
        card: &AnkiCard,
        clip: PracticeTargetClip,
    ) -> anyhow::Result<PathBuf> {
        let media_dir = self
            .resolve_active_media_dir()
            .ok_or_else(|| anyhow::anyhow!("Media directory path is not configured."))?;
        let filename = match clip {
            PracticeTargetClip::Sentence => card
                .sentence_audio
                .as_deref()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or(&card.word_audio),
            PracticeTargetClip::Word => card.word_audio.as_str(),
        };
        validator::resolve_media_path(&media_dir, filename)
            .ok_or_else(|| anyhow::anyhow!("Card '{}' has no valid audio filename for {}.", card.display_label(), clip.label()))
    }

    fn handle_practice_start_session(&mut self, extra_study: bool) -> Task<Message> {
        self.reconcile_local_date_rollover(Local::now().date_naive());
        if self.deck_workspace.active_deck.is_none() && self.loaded_cards.is_empty() {
            self.report_warning(
                "No Anki Deck Connected",
                "Connect and validate an Anki deck before starting practice.",
                Some("Click Open Deck Setup or Manage / Re-import Deck in Settings.".to_string()),
            );
            return Task::none();
        }

        self.stop_mic_activity();
        self.stop_practice_audio_and_countdown();

        let active_deck = self.deck_workspace.active_deck.clone();
        let existing_cards = self.loaded_cards.clone();
        let deck_name = self
            .active_or_selected_deck_name()
            .map(str::to_string)
            .unwrap_or_default();
        let workspace = self.deck_workspace.clone();
        let fallback_media_dir = self.setup_state.effective_media_dir();
        let db_path = self
            .db_path
            .clone()
            .or_else(|| storage::default_database_path().ok());

        self.practice_state.extra_study_mode = extra_study;
        self.practice_state.phase = PracticePhase::Loading {
            label: if extra_study {
                "Preparing extra study cards...".to_string()
            } else {
                "Loading due FSRS pronunciation queue...".to_string()
            },
        };

        Task::perform(
            run_blocking(move || {
                let mut cards = existing_cards;
                let mut discovered_media: Option<PathBuf> = None;
                let mut imported_fresh = false;
                let mut fresh_audio_report = DeckAudioReport::default();

                if cards.is_empty()
                    && let Some(deck) = active_deck.as_ref()
                {
                    cards = reader::import_learned_cards(
                        &deck.source,
                        &deck.deck_name,
                        &deck.field_mapping,
                    )?;
                    let media_dir = deck
                        .resolved_media_dir()
                        .filter(|dir| dir.is_dir())
                        .or_else(|| fallback_media_dir.clone().filter(|dir| dir.is_dir()))
                        .or_else(|| match &deck.source {
                            DeckSource::LocalCollection { collection_path, .. } => {
                                let inferred = reader::infer_media_dir(collection_path);
                                inferred.is_dir().then_some(inferred)
                            }
                            DeckSource::AnkiConnect { endpoint_url, .. } => {
                                reader::fetch_ankiconnect_media_dir(endpoint_url)
                                    .ok()
                                    .flatten()
                            }
                        });
                    if let Some(ref dir) = media_dir {
                        fresh_audio_report = validator::validate_deck_cards(&mut cards, dir);
                    }
                    discovered_media = media_dir;
                    imported_fresh = true;
                } else {
                    let current_media = active_deck
                        .as_ref()
                        .and_then(DeckConfig::resolved_media_dir)
                        .or(fallback_media_dir);
                    if !current_media.as_ref().is_some_and(|dir| dir.is_dir())
                        && let Some(deck) = active_deck.as_ref()
                    {
                        discovered_media = match &deck.source {
                            DeckSource::LocalCollection { collection_path, .. } => {
                                let inferred = reader::infer_media_dir(collection_path);
                                inferred.is_dir().then_some(inferred)
                            }
                            DeckSource::AnkiConnect { endpoint_url, .. } => {
                                reader::fetch_ankiconnect_media_dir(endpoint_url)
                                    .ok()
                                    .flatten()
                            }
                        };
                    }
                }

                let active_ids: Vec<i64> = workspace
                    .filter_active_cards(&deck_name, &cards)
                    .into_iter()
                    .map(|card| card.card_id)
                    .collect();

                if let Some(db_path) = db_path {
                    let mut db = KotodamaDb::open(&db_path)?;
                    if imported_fresh && let Some(deck) = active_deck.as_ref() {
                        let mut deck_to_sync = deck.clone();
                        if let Some(ref dir) = discovered_media {
                            deck_to_sync.source.set_media_dir(dir.clone());
                        }
                        let _ = db.sync_imported_deck(&deck_to_sync, &cards, &fresh_audio_report);
                    }
                    let latest_pitch = db.latest_pitch_errors_by_card()?;
                    let ordered_ids = if extra_study {
                        active_ids
                    } else {
                        db.list_due_card_ids(&active_ids, Utc::now())?
                    };
                    let (first_fsrs, first_previews) = if let Some(&first_id) = ordered_ids.first() {
                        load_card_fsrs_context(&db_path, first_id)?
                    } else {
                        (None, [1, 1, 2, 4])
                    };
                    Ok(PreparedPracticeDeck {
                        cards,
                        ordered_ids,
                        latest_pitch,
                        discovered_media,
                        first_fsrs,
                        first_previews,
                    })
                } else {
                    Ok(PreparedPracticeDeck {
                        cards,
                        ordered_ids: active_ids,
                        latest_pitch: BTreeMap::new(),
                        discovered_media,
                        first_fsrs: None,
                        first_previews: [1, 1, 2, 4],
                    })
                }
            }),
            Message::PracticeDeckPrepared,
        )
    }

    fn handle_practice_deck_prepared(
        &mut self,
        result: Result<PreparedPracticeDeck, String>,
    ) -> Task<Message> {
        if !matches!(self.practice_state.phase, PracticePhase::Loading { .. }) {
            return Task::none();
        }

        match result {
            Ok(PreparedPracticeDeck {
                cards: mut loaded_cards,
                ordered_ids,
                latest_pitch,
                discovered_media,
                first_fsrs,
                first_previews,
            }) => {
                for card in &mut loaded_cards {
                    if let Some(&pitch_err) = latest_pitch.get(&card.card_id) {
                        card.last_pitch_error_percent = Some(pitch_err);
                    }
                }
                self.loaded_cards = loaded_cards;

                if let Some(dir) = discovered_media {
                    self.setup_state.media_dir_input = dir.display().to_string();
                    if let Some(active) = self.deck_workspace.active_deck.as_mut() {
                        active.source.set_media_dir(dir);
                        self.persist_deck_workspace();
                    }
                }

                let active_cards = self.active_practice_cards();
                if active_cards.is_empty() {
                    self.practice_state.reset_to_lobby();
                    self.report_warning(
                        "No Active Cards Available",
                        "All learned cards in this deck are excluded or none were found.",
                        Some("Restore excluded cards or validate another deck in Setup.".to_string()),
                    );
                    return Task::none();
                }

                let by_id: BTreeMap<i64, AnkiCard> = active_cards
                    .into_iter()
                    .map(|card| (card.card_id, card.clone()))
                    .collect();
                let queue: Vec<AnkiCard> = ordered_ids
                    .into_iter()
                    .filter_map(|id| by_id.get(&id).cloned())
                    .collect();

                if queue.is_empty() {
                    self.practice_state.begin_session(
                        Vec::new(),
                        self.active_mode,
                        self.settings.blind_mode,
                        false,
                        Some(0),
                    );
                    return Task::none();
                }

                let extra_study = self.practice_state.extra_study_mode;
                let due_hint = Some(queue.len());
                self.practice_state.begin_session(
                    queue,
                    self.active_mode,
                    self.settings.blind_mode,
                    extra_study,
                    due_hint,
                );
                self.practice_state.current_fsrs_state = first_fsrs;
                self.practice_state.preview_intervals_days = Some(first_previews);
                self.launch_reference_decode_task()
            }
            Err(err_msg) => {
                self.practice_state.reset_to_lobby();
                let err = anyhow::anyhow!(err_msg);
                self.report_error(
                    "Could Not Start Practice Session",
                    &err,
                    Some("Check your Anki source and database settings in Setup.".to_string()),
                );
                Task::none()
            }
        }
    }

    fn launch_active_card_background_tasks(&mut self) -> Task<Message> {
        let decode_task = self.launch_reference_decode_task();
        let Some(card) = self.practice_state.current_card() else {
            return decode_task;
        };
        let card_id = card.card_id;
        let card_generation = self.practice_state.card_generation;
        let Some(db_path) = self
            .db_path
            .clone()
            .or_else(|| storage::default_database_path().ok())
        else {
            return decode_task;
        };

        let fsrs_task = Task::perform(
            run_blocking(move || load_card_fsrs_context(&db_path, card_id)),
            move |result| Message::PracticeCardContextLoaded {
                card_generation,
                result,
            },
        );
        Task::batch([decode_task, fsrs_task])
    }

    fn launch_reference_decode_task(&mut self) -> Task<Message> {
        let Some(card) = self.practice_state.current_card().cloned() else {
            return Task::none();
        };
        let generation = self.practice_state.card_generation;
        let clip = self.practice_state.target_clip;

        match self.resolve_practice_card_audio_path(&card, clip) {
            Ok(audio_path) => {
                self.practice_state.is_decoding_reference = true;
                self.practice_state.reference_audio_error = None;
                Task::perform(
                    run_blocking(move || decode_reference_with_contour(&audio_path)),
                    move |result| Message::PracticeReferenceDecoded { generation, result },
                )
            }
            Err(err) => {
                self.practice_state.is_decoding_reference = false;
                self.practice_state.reference_audio_error = Some(format!("{err:#}"));
                Task::none()
            }
        }
    }

    fn handle_practice_play_reference(&mut self) -> Task<Message> {
        let Some(card) = self.practice_state.current_card().cloned() else {
            return Task::none();
        };
        let generation = self.practice_state.card_generation;
        let speed = self.settings.playback_speed;

        if let Some(decoded) = self.practice_state.reference_audio.clone() {
            self.practice_state.is_playing_reference = true;
            return Task::perform(
                run_blocking(move || playback::play_decoded_audio(decoded, speed)),
                move |result| Message::PracticeReferencePlaybackFinished { generation, result },
            );
        }

        match self.resolve_practice_card_audio_path(&card, self.practice_state.target_clip) {
            Ok(audio_path) => {
                self.practice_state.is_playing_reference = true;
                Task::perform(
                    run_blocking(move || playback::play_audio_file_at_speed(&audio_path, speed)),
                    move |result| Message::PracticeReferencePlaybackFinished { generation, result },
                )
            }
            Err(err) => {
                self.practice_state.awaiting_shadow_countdown = false;
                self.report_error(
                    "Reference Audio Unavailable",
                    &err,
                    Some("Verify your collection.media path in Settings → Manage / Re-import Deck or skip this card.".to_string()),
                );
                Task::none()
            }
        }
    }

    fn start_practice_recording(&mut self) {
        if self.practice_recording.is_some() {
            return;
        }
        let vad_config = VadConfig::from_settings(&self.settings);
        match RecordingSession::start(
            self.settings.preferred_input_device.as_deref(),
            vad_config,
        ) {
            Ok(session) => {
                self.practice_mic_level = session.snapshot();
                self.practice_recording = Some(session);
            }
            Err(err) => {
                self.report_error(
                    "Could Not Start Recording",
                    &err,
                    Some("Check your microphone connection and Settings calibration, then press R again.".to_string()),
                );
            }
        }
    }

    fn finalize_practice_recording(&mut self, session: RecordingSession) -> Task<Message> {
        self.practice_mic_level = MicLevelSnapshot::default();
        match session.finish() {
            Ok(take) => {
                self.practice_state.text_revealed = true;
                self.practice_state.take_generation =
                    self.practice_state.take_generation.saturating_add(1);
                let take_generation = self.practice_state.take_generation;

                let scored_audio = take.playable_audio().clone();
                self.practice_state.last_take = Some(take.clone());

                if !take.speech_detected || scored_audio.samples.is_empty() {
                    self.report_warning(
                        "No Speech Above VAD Threshold",
                        "No frames crossed the VAD speech threshold during your recording.",
                        Some("Speak a little louder or lower the VAD sensitivity slider in Settings.".to_string()),
                    );
                    return Task::none();
                }

                let Some(card) = self.practice_state.current_card().cloned() else {
                    return Task::none();
                };
                let mode = self.active_mode;
                let target_clip = self.practice_state.target_clip;
                let needs_mora_scorer = mode != PracticeMode::PitchAccent;
                if needs_mora_scorer
                    && matches!(
                        mora::resolve_card_mora_target(&card, target_clip),
                        MoraTargetResolution::MissingSentenceKana { .. }
                    )
                {
                    self.report_warning(
                        "Sentence Kana Required for Mora Scoring",
                        "This card's sentence contains kanji without furigana or a mapped Sentence Kana field.",
                        Some("Map a Sentence Kana / Furigana field in Settings → Manage / Re-import Deck, or switch to Word Audio or Pitch Accent mode.".to_string()),
                    );
                    return Task::none();
                }
                let ready_cache_dir = match &self.phoneme_model_status {
                    PhonemeModelStatus::Ready { cache_dir, .. } => Some(cache_dir.clone()),
                    _ => None,
                };
                if needs_mora_scorer && self.phoneme_scorer.is_none() && ready_cache_dir.is_none()
                {
                    let (msg, hint) = match &self.phoneme_model_status {
                        PhonemeModelStatus::Downloading(_) => (
                            "The Japanese phoneme model is still downloading. Wait for it to finish or switch to Pitch Accent mode.",
                            "Watch the progress bar in Practice or Settings.",
                        ),
                        PhonemeModelStatus::Error {
                            is_offline: true, ..
                        } => (
                            "The Japanese phoneme model could not be downloaded while offline.",
                            "Pitch Accent mode works offline, or connect to the internet and click Retry Download.",
                        ),
                        _ => (
                            "The local Japanese phoneme model (~63 MB) has not been downloaded yet.",
                            "Click Download Model in Practice or Settings to enable Mora Purity and Combined Shadowing.",
                        ),
                    };
                    self.report_warning(
                        "Japanese Phoneme Model Not Ready",
                        msg,
                        Some(hint.to_string()),
                    );
                    return Task::none();
                }

                let thresholds = self.settings.score_thresholds.clone();
                let ref_audio = self.practice_state.reference_audio.clone();
                let ref_path = self
                    .resolve_practice_card_audio_path(&card, self.practice_state.target_clip)
                    .ok();
                let duration_ms = self
                    .practice_state
                    .card_started_at
                    .map_or(scored_audio.duration_ms(), |started| {
                        started.elapsed().as_millis().max(1) as u64
                    });
                let scorer_arc = self.phoneme_scorer.clone();

                self.practice_state.is_scoring = true;
                Task::perform(
                    run_blocking(move || {
                        let fallback_scorer = if needs_mora_scorer && scorer_arc.is_none() {
                            match ready_cache_dir {
                                Some(dir) => Some(PhonemeCtcMoraScorer::new(
                                    OrtPhonemeCtcBackend::load_from_dir(&dir)?,
                                )),
                                None => None,
                            }
                        } else {
                            None
                        };
                        let scorer_ref: Option<&dyn MoraScorer> = scorer_arc
                            .as_deref()
                            .map(|s| s as &dyn MoraScorer)
                            .or_else(|| fallback_scorer.as_ref().map(|s| s as &dyn MoraScorer));
                        evaluate_practice_take(
                            &card,
                            mode,
                            target_clip,
                            scored_audio,
                            ref_audio,
                            ref_path,
                            &thresholds,
                            duration_ms,
                            scorer_ref,
                        )
                    }),
                    move |result| Message::PracticeTakeEvaluated {
                        take_generation,
                        result,
                    },
                )
            }
            Err(err) => {
                self.report_error(
                    "Recording Failed",
                    &err,
                    Some("Check your microphone connection and press R to try again.".to_string()),
                );
                Task::none()
            }
        }
    }

    fn handle_practice_submit_rating(
        &mut self,
        rating: FsrsRating,
        is_manual: bool,
    ) -> Task<Message> {
        if self.practice_state.phase != PracticePhase::ActiveCard
            || self.practice_state.is_committing
        {
            return Task::none();
        }
        self.stop_practice_audio_and_countdown();

        let Some(card) = self.practice_state.current_card().cloned() else {
            return Task::none();
        };
        let card_generation = self.practice_state.card_generation;
        let thresholds = self.settings.score_thresholds.clone();
        let daily_goal = self.settings.daily_goal;

        let (breakdown, mora_attempts, dtw_distance, duration_ms, latest_pitch) =
            if let Some(eval) = &self.practice_state.last_evaluation {
                (
                    eval.breakdown.clone(),
                    eval.mora_evaluation
                        .as_ref()
                        .map(|m| m.attempts.clone())
                        .unwrap_or_default(),
                    eval.pitch_analysis.as_ref().map(|p| p.dtw_distance),
                    eval.duration_ms,
                    eval.pitch_analysis.as_ref().map(|p| p.pitch_error_percent),
                )
            } else {
                let score_percent = manual_rating_score_percent(rating, &thresholds);
                let mode = self.active_mode;
                let fallback_breakdown = crate::models::CombinedScoreBreakdown {
                    mode,
                    mora_accuracy_percent: None,
                    pitch_accuracy_percent: None,
                    pitch_error_percent: None,
                    combined_score_percent: score_percent,
                    recommended_rating: rating,
                };
                let elapsed = self
                    .practice_state
                    .card_started_at
                    .map_or(1000, |t| t.elapsed().as_millis().max(1) as u64);
                (fallback_breakdown, Vec::new(), None, elapsed, None)
            };

        let was_manual_override = is_manual && rating != breakdown.recommended_rating;
        let streak_minutes_to_add = self.practice_state.take_newly_elapsed_minutes();

        let db_path = match self
            .db_path
            .clone()
            .ok_or_else(|| anyhow::anyhow!("Local database path is unavailable."))
            .or_else(|_| storage::default_database_path())
        {
            Ok(path) => path,
            Err(err) => {
                self.report_error(
                    "Database Unavailable",
                    &err,
                    Some("Ensure your system data directory is writable.".to_string()),
                );
                return Task::none();
            }
        };

        let local_streak_date = Local::now().date_naive();
        self.practice_state.is_committing = true;
        Task::perform(
            run_blocking(move || {
                let mut db = KotodamaDb::open(&db_path)?;
                let scheduler = FsrsScheduler::default_scheduler()?;
                let (_review_id, outcome, streak) = scheduler.record_review_with_streak_minutes_on_date(
                    &mut db,
                    &card,
                    &breakdown,
                    &mora_attempts,
                    &thresholds,
                    Some(rating),
                    dtw_distance,
                    duration_ms,
                    streak_minutes_to_add,
                    daily_goal,
                    Utc::now(),
                    local_streak_date,
                )?;
                Ok((outcome, streak, latest_pitch))
            }),
            move |result| Message::PracticeReviewCommitted {
                card_generation,
                was_manual_override,
                result,
            },
        )
    }

    fn handle_practice_shortcut(&mut self, action: PracticeShortcutAction) -> Task<Message> {
        match action {
            PracticeShortcutAction::ToggleBlindMode => {
                return self.update(Message::ToggleBlindMode(!self.settings.blind_mode));
            }
            PracticeShortcutAction::TogglePlaybackSpeed => {
                return self.update(Message::SelectPlaybackSpeed(
                    self.settings.playback_speed.toggled(),
                ));
            }
            _ => {}
        }

        if self.practice_state.phase != PracticePhase::ActiveCard {
            return Task::none();
        }

        match action {
            PracticeShortcutAction::PlayReference => self.update(Message::PracticePlayReference),
            PracticeShortcutAction::ToggleRecord => self.update(Message::PracticeToggleRecording),
            PracticeShortcutAction::PlayUserTake => self.update(Message::PracticePlayUserTake),
            PracticeShortcutAction::RateCard(rating) => self.update(Message::PracticeSubmitRating {
                rating,
                is_manual: true,
            }),
            PracticeShortcutAction::AcceptRecommended => {
                if let Some(rating) = self
                    .practice_state
                    .last_evaluation
                    .as_ref()
                    .map(|eval| eval.breakdown.recommended_rating)
                {
                    return self.update(Message::PracticeSubmitRating {
                        rating,
                        is_manual: false,
                    });
                }
                Task::none()
            }
            PracticeShortcutAction::CancelActive => {
                if let Some(session) = self.practice_recording.take() {
                    drop(session);
                    self.practice_mic_level = MicLevelSnapshot::default();
                }
                self.practice_state.cancel_countdown();
                Task::none()
            }
            PracticeShortcutAction::ToggleBlindMode | PracticeShortcutAction::TogglePlaybackSpeed => {
                Task::none()
            }
        }
    }

    fn handle_validate_and_save_deck(&mut self) -> Task<Message> {
        let Some(deck_name) = self.setup_state.selected_deck_name.clone() else {
            let err = anyhow::anyhow!("Please choose a deck before saving.");
            self.report_error("No Deck Selected", &err, None);
            return Task::none();
        };

        let mut source = match self.setup_state.build_deck_source() {
            Ok(source) => source,
            Err(err) => {
                self.report_error(
                    "Invalid Anki Source",
                    &err,
                    Some("Check your collection.anki2 path or AnkiConnect URL.".to_string()),
                );
                return Task::none();
            }
        };

        let mapping = self.setup_state.draft_mapping.clone();
        if let Err(err) = mapping.validate() {
            self.report_error(
                "Incomplete Field Mapping",
                &err,
                Some("Map Word / Expression, Kana Reading, and Word Audio before saving.".to_string()),
            );
            return Task::none();
        }

        let Some(media_dir) = self.setup_state.effective_media_dir() else {
            let err = anyhow::anyhow!("A collection.media folder is required to validate reference audio.");
            self.report_error(
                "Media Directory Missing",
                &err,
                Some("Select your collection.media directory in Setup Step 1.".to_string()),
            );
            return Task::none();
        };
        source.set_media_dir(media_dir.clone());

        self.setup_state.is_busy = true;
        self.setup_state.busy_label = Some(format!(
            "Importing learned cards and checking audio quality for {deck_name}..."
        ));
        let db_path = self
            .db_path
            .clone()
            .or_else(|| storage::default_database_path().ok());

        Task::perform(
            run_blocking(move || {
                let mut cards = reader::import_learned_cards(&source, &deck_name, &mapping)?;
                let report = validator::validate_deck_cards(&mut cards, &media_dir);
                let config = DeckConfig {
                    deck_name,
                    source,
                    field_mapping: mapping,
                    last_synced_at: Some(Utc::now()),
                    flagged_audio_count: report.flagged_cards,
                };
                config.validate()?;

                let sync_report = if let Some(db_path) = db_path {
                    let mut db = KotodamaDb::open(&db_path)?;
                    let sync_report = db.sync_imported_deck(&config, &cards, &report)?;
                    cards = db.load_imported_cards(&config.deck_name)?;
                    sync_report
                } else {
                    DeckSyncReport {
                        deck_name: config.deck_name.clone(),
                        added_cards: cards.len(),
                        updated_cards: 0,
                        removed_cards: 0,
                        total_cards: cards.len(),
                        preserved_exclusions: 0,
                        preserved_fsrs_states: 0,
                        audio_report: report,
                    }
                };
                Ok((config, cards, sync_report))
            }),
            Message::DeckImportCompleted,
        )
    }

    pub(super) fn launch_sync_active_deck(&mut self) -> Task<Message> {
        if self.is_syncing_deck {
            return Task::none();
        }
        let Some(active) = self.deck_workspace.active_deck.clone() else {
            self.report_warning(
                "No Active Deck to Sync",
                "Connect an Anki deck before running incremental sync.",
                Some("Click Manage / Re-import Deck to choose your Anki deck.".to_string()),
            );
            return Task::none();
        };

        let db_path = self
            .db_path
            .clone()
            .or_else(|| storage::default_database_path().ok());
        let fallback_media_dir = self.setup_state.effective_media_dir();

        self.is_syncing_deck = true;
        Task::perform(
            run_blocking(move || {
                let mut cards = reader::import_learned_cards(
                    &active.source,
                    &active.deck_name,
                    &active.field_mapping,
                )?;
                let discovered_media = active
                    .resolved_media_dir()
                    .filter(|dir| dir.is_dir())
                    .or_else(|| match &active.source {
                        DeckSource::LocalCollection { collection_path, .. } => {
                            let inferred = reader::infer_media_dir(collection_path);
                            inferred.is_dir().then_some(inferred)
                        }
                        DeckSource::AnkiConnect { endpoint_url, .. } => {
                            reader::fetch_ankiconnect_media_dir(endpoint_url)
                                .ok()
                                .flatten()
                        }
                    })
                    .or(fallback_media_dir);
                let report = if let Some(ref media_dir) = discovered_media {
                    validator::validate_deck_cards(&mut cards, media_dir)
                } else {
                    DeckAudioReport {
                        total_cards: cards.len(),
                        ..DeckAudioReport::default()
                    }
                };

                let mut updated_source = active.source.clone();
                if let Some(ref dir) = discovered_media {
                    updated_source.set_media_dir(dir.clone());
                }
                let updated_config = DeckConfig {
                    deck_name: active.deck_name.clone(),
                    source: updated_source,
                    field_mapping: active.field_mapping.clone(),
                    last_synced_at: Some(Utc::now()),
                    flagged_audio_count: report.flagged_cards,
                };
                updated_config.validate()?;

                let sync_report = if let Some(db_path) = db_path {
                    let mut db = KotodamaDb::open(&db_path)?;
                    let sync_report = db.sync_imported_deck(&updated_config, &cards, &report)?;
                    cards = db.load_imported_cards(&updated_config.deck_name)?;
                    sync_report
                } else {
                    DeckSyncReport {
                        deck_name: updated_config.deck_name.clone(),
                        added_cards: cards.len(),
                        updated_cards: 0,
                        removed_cards: 0,
                        total_cards: cards.len(),
                        preserved_exclusions: 0,
                        preserved_fsrs_states: 0,
                        audio_report: report,
                    }
                };

                Ok(DeckSyncOutcome {
                    deck_config: updated_config,
                    cards,
                    sync_report,
                    discovered_media,
                })
            }),
            Message::DeckSyncCompleted,
        )
    }

    fn launch_dashboard_refresh(&mut self) -> Task<Message> {
        let db_path = match self
            .db_path
            .clone()
            .ok_or_else(|| anyhow::anyhow!("Local database path is unavailable."))
            .or_else(|_| storage::default_database_path())
        {
            Ok(path) => path,
            Err(err) => {
                self.report_warning(
                    "Dashboard Refresh Unavailable",
                    format!("{err:#}"),
                    Some("Ensure your system data directory is writable.".to_string()),
                );
                return Task::none();
            }
        };

        let today = Local::now().date_naive();
        self.dashboard_state.is_loading = true;
        Task::perform(
            run_blocking(move || KotodamaDb::open(&db_path)?.load_dashboard_snapshot_for_date(today)),
            Message::DashboardLoaded,
        )
    }

    fn render_top_bar(
        &self,
        resolved_theme: ResolvedTheme,
        colors: &'static ThemeTokens,
    ) -> Element<'_, Message> {
        let toggle_label = match self.settings.theme_preference {
            ThemePreference::System => format!("Theme: System ({})", resolved_theme.label()),
            ThemePreference::Light => "Theme: Light".to_string(),
            ThemePreference::Dark => "Theme: Dark".to_string(),
        };

        container(
            row![
                column![
                    text(self.active_tab.label())
                        .size(22)
                        .color(colors.text_primary),
                    text(self.active_tab.subtitle())
                        .size(13)
                        .color(colors.text_muted),
                ]
                .spacing(2)
                .width(Length::Fill),
                button(text(toggle_label).size(13))
                    .padding([8, 14])
                    .style(theme::secondary_button_style)
                    .on_press(Message::CycleThemePreference),
            ]
            .spacing(16)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([16, 28])
        .style(theme::top_bar_style)
        .into()
    }

    fn render_sidebar(&self, colors: &'static ThemeTokens) -> Element<'_, Message> {
        let nav_buttons = NavTab::ALL.iter().fold(column![].spacing(8), |col, &tab| {
            let is_active = tab == self.active_tab;
            col.push(
                button(text(tab.label()).size(15))
                    .width(Length::Fill)
                    .padding([12, 14])
                    .style(theme::nav_button_style(is_active))
                    .on_press(Message::SelectTab(tab)),
            )
        });

        let streak_pill = container(
            column![
                text(format!("{} day streak", self.streak.current_streak_days))
                    .size(14)
                    .color(colors.sage),
                text(self.settings.daily_goal.label())
                    .size(12)
                    .color(colors.text_muted),
            ]
            .spacing(2),
        )
        .width(Length::Fill)
        .padding(12)
        .style(theme::muted_card_style);

        container(
            column![
                column![
                    text("言霊 Kotodama").size(22).color(colors.coral_text),
                    text("Japanese Pronunciation")
                        .size(12)
                        .color(colors.text_muted),
                ]
                .spacing(2),
                nav_buttons,
                space().height(Length::Fill),
                streak_pill,
                button(text(format!("v{} · About", env!("CARGO_PKG_VERSION"))).size(12))
                    .padding([6, 8])
                    .style(theme::subtle_link_button_style)
                    .on_press(Message::OpenAboutModal),
            ]
            .spacing(20)
            .height(Length::Fill),
        )
        .width(220)
        .height(Length::Fill)
        .padding(18)
        .style(theme::sidebar_style)
        .into()
    }

    pub(super) fn start_phoneme_model_download(&mut self) -> Task<Message> {
        if self.phoneme_model_status.is_downloading() {
            return Task::none();
        }
        let Some(cache_dir) = self.resolve_phoneme_cache_dir() else {
            let msg = "Could not locate a writable local data directory for phoneme models.".to_string();
            self.phoneme_model_status = PhonemeModelStatus::Error {
                message: msg.clone(),
                is_offline: false,
            };
            let err = anyhow::anyhow!(msg);
            self.report_error("Model Cache Unavailable", &err, None);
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

    pub(super) fn launch_load_phoneme_session(&mut self, cache_dir: PathBuf) -> Task<Message> {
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

fn open_external_url(url: &str) -> anyhow::Result<()> {
    if !url.starts_with("https://") {
        anyhow::bail!("Refusing to open non-HTTPS URL: {url}");
    }

    #[cfg(target_os = "linux")]
    let mut cmd = {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(url);
        command
    };

    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut command = std::process::Command::new("open");
        command.arg(url);
        command
    };

    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut command = std::process::Command::new("cmd");
        command.args(["/C", "start", "", url]);
        command
    };

    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|err| anyhow::anyhow!("Could not launch system browser for {url}: {err}"))
}

fn practice_keyboard_event(
    event: iced::Event,
    status: iced::event::Status,
    _window: iced::window::Id,
) -> Option<Message> {
    if status == iced::event::Status::Captured {
        return None;
    }
    let iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
        key,
        physical_key,
        modifiers,
        repeat: false,
        ..
    }) = event
    else {
        return None;
    };
    practice::map_key_to_shortcut(&key, physical_key, modifiers).map(Message::PracticeKeyShortcut)
}

fn decode_reference_with_contour(
    audio_path: &std::path::Path,
) -> anyhow::Result<(DecodedAudio, Option<ReferenceContourPreview>)> {
    let decoded = playback::decode_audio_file(audio_path)?;
    let contour = dsp::extract_f0_contour(&decoded, &PitchExtractionConfig::default())
        .ok()
        .and_then(|f0| dsp::normalize_to_semitones(&f0).ok())
        .map(|(semitones, median_hz)| ReferenceContourPreview {
            semitones,
            median_hz,
        });
    Ok((decoded, contour))
}

fn load_card_fsrs_context(
    db_path: &std::path::Path,
    card_id: i64,
) -> anyhow::Result<(Option<FsrsCardState>, [u32; 4])> {
    let db = KotodamaDb::open(db_path)?;
    let existing = db.get_fsrs_state(card_id)?;
    let scheduler = FsrsScheduler::default_scheduler()?;
    let previews = scheduler.preview_next_intervals(existing.as_ref(), Utc::now())?;
    Ok((existing, previews))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn evaluate_practice_take(
    card: &AnkiCard,
    mode: PracticeMode,
    target_clip: PracticeTargetClip,
    scored_audio: DecodedAudio,
    reference_audio: Option<DecodedAudio>,
    reference_path: Option<PathBuf>,
    thresholds: &ScoreThresholds,
    duration_ms: u64,
    mora_scorer: Option<&dyn MoraScorer>,
) -> anyhow::Result<PracticeEvaluationResult> {
    let now = Utc::now();
    let reference = match reference_audio {
        Some(audio) => Some(audio),
        None => match reference_path {
            Some(path) if path.is_file() => Some(playback::decode_audio_file(&path)?),
            _ => None,
        },
    };

    let mora_evaluation = match mode {
        PracticeMode::MoraPurity | PracticeMode::CombinedShadowing => {
            let scorer = mora_scorer.ok_or_else(|| {
                anyhow::anyhow!(
                    "Japanese phoneme model is not ready yet. Download it in Settings or wait for the first-run download to finish."
                )
            })?;
            let target_kana = match mora::resolve_card_mora_target(card, target_clip) {
                MoraTargetResolution::Ready { kana, .. } => kana,
                MoraTargetResolution::MissingSentenceKana { .. } => {
                    anyhow::bail!(
                        "No kana reading is available for this sentence. Map a Sentence Kana / Furigana field in Settings → Manage / Re-import Deck, or switch back to Word Audio."
                    );
                }
            };
            Some(scorer.score_morae(&crate::models::MoraScoreRequest {
                card_id: card.card_id,
                target_kana_sequence: target_kana,
                user_audio: scored_audio.clone(),
                recorded_at: now,
            })?)
        }
        PracticeMode::PitchAccent => None,
    };

    let pitch_analysis = match mode {
        PracticeMode::PitchAccent | PracticeMode::CombinedShadowing => {
            let ref_buf = reference.as_ref().ok_or_else(|| {
                anyhow::anyhow!(
                    "Reference audio is unavailable for '{}'; check collection.media.",
                    card.display_label()
                )
            })?;
            Some(pitch::score_pitch(
                ref_buf,
                &scored_audio,
                &PitchExtractionConfig::default(),
            )?)
        }
        PracticeMode::MoraPurity => None,
    };

    let breakdown = pitch::combine_practice_score(
        mode,
        mora_evaluation
            .as_ref()
            .map(|m| m.mora_accuracy_percent),
        pitch_analysis.as_ref().map(|p| p.pitch_error_percent),
        thresholds,
    )?;

    Ok(PracticeEvaluationResult {
        card_id: card.card_id,
        mode,
        mora_evaluation,
        pitch_analysis,
        breakdown,
        duration_ms,
        evaluated_at: now,
    })
}

fn manual_rating_score_percent(rating: FsrsRating, thresholds: &ScoreThresholds) -> f32 {
    match rating {
        FsrsRating::Again => (thresholds.hard_min * 0.5).clamp(0.0, 100.0),
        FsrsRating::Hard => ((thresholds.hard_min + thresholds.good_min) * 0.5).clamp(0.0, 100.0),
        FsrsRating::Good => ((thresholds.good_min + thresholds.easy_min) * 0.5).clamp(0.0, 100.0),
        FsrsRating::Easy => ((thresholds.easy_min + 100.0) * 0.5).clamp(0.0, 100.0),
    }
}

fn normalize_optional_field(value: String) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed == NONE_FIELD_OPTION {
        None
    } else {
        Some(trimmed.to_string())
    }
}
