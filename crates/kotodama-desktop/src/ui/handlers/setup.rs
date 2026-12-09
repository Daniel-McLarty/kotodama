// SPDX-License-Identifier: MPL-2.0

use std::collections::{HashMap, HashSet};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use chrono::Utc;
use iced::Task;

use kotodama_core::anki::{reader, validator};
use crate::audio::playback;
use kotodama_core::models::{AnkiCard, DeckAudioReport, DeckConfig, DeckSyncReport};
use kotodama_core::scoring::model_manager::{self, OrtPhonemeCtcBackend};
use kotodama_core::scoring::mora::PhonemeCtcMoraScorer;
use kotodama_core::scoring::verifier;
use kotodama_core::storage::db::KotodamaDb;
use crate::ui::handlers::{
    normalize_optional_field, persist_or_fallback_deck_sync, resolve_media_dir_for_source,
};
use crate::ui::messages::{DeckSyncOutcome, Message};
use crate::ui::state::{KotodamaApp, SAMPLE_PREVIEW_LIMIT, run_blocking};

impl KotodamaApp {
    pub(crate) fn handle_setup_message(
        &mut self,
        message: Message,
    ) -> ControlFlow<Task<Message>, Message> {
        match message {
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
                return ControlFlow::Break(Task::perform(
                    async {
                        let picked = rfd::AsyncFileDialog::new()
                            .set_title("Select Anki collection.anki2")
                            .add_filter("Anki Collection", &["anki2"])
                            .pick_file()
                            .await;
                        Ok(picked.map(|handle| handle.path().to_path_buf()))
                    },
                    Message::CollectionFilePicked,
                ));
            }
            Message::CollectionFilePicked(result) => match result {
                Ok(Some(path)) => {
                    self.update_collection_path(path.display().to_string());
                }
                Ok(None) => {}
                Err(err_msg) => {
                    self.report_error_message(
                        "File Picker Unavailable",
                        err_msg,
                        Some("You can paste the path to collection.anki2 directly into the text field.".to_string()),
                    );
                }
            },
            Message::BrowseMediaDir => {
                return ControlFlow::Break(Task::perform(
                    async {
                        let picked = rfd::AsyncFileDialog::new()
                            .set_title("Select collection.media Folder")
                            .pick_folder()
                            .await;
                        Ok(picked.map(|handle| handle.path().to_path_buf()))
                    },
                    Message::MediaDirPicked,
                ));
            }
            Message::MediaDirPicked(result) => match result {
                Ok(Some(path)) => {
                    self.setup_state.media_dir_input = path.display().to_string();
                    self.setup_state.refresh_preview_audio_issues();
                }
                Ok(None) => {}
                Err(err_msg) => {
                    self.report_error_message(
                        "Folder Picker Unavailable",
                        err_msg,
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
                        return ControlFlow::Break(Task::none());
                    }
                };

                self.setup_state.is_busy = true;
                self.setup_state.busy_label = Some("Inspecting Anki collection...".to_string());

                return ControlFlow::Break(Task::perform(
                    run_blocking(move || reader::inspect_collection(&source)),
                    Message::CollectionLoaded,
                ));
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
                            return ControlFlow::Break(self.dispatch_load_samples(selected_deck));
                        }
                    }
                    Err(err_msg) => {
                        self.report_error_message(
                            "Could Not Load Anki Collection",
                            err_msg,
                            Some("Check the collection.anki2 path or confirm Anki is running with AnkiConnect.".to_string()),
                        );
                    }
                }
            }
            Message::SelectDeck(deck_name) => {
                self.setup_state.selected_deck_name = Some(deck_name.clone());
                self.setup_state.audio_report = None;
                return ControlFlow::Break(self.dispatch_load_samples(deck_name));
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
                        self.report_error_message(
                            "Could Not Load Deck Notes",
                            err_msg,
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
                return ControlFlow::Break(self.handle_play_preview_audio(sentence));
            }
            Message::AudioPlaybackFinished(result) => {
                self.setup_state.is_playing_audio = false;
                if let Err(err_msg) = result {
                    self.report_error_message(
                        "Audio Playback Failed",
                        err_msg,
                        Some("Verify your audio clip exists in collection.media and your output device is connected.".to_string()),
                    );
                }
            }
            Message::ValidateAndSaveDeck => {
                return ControlFlow::Break(self.handle_validate_and_save_deck());
            }
            Message::DeckImportCompleted(result) => {
                self.setup_state.is_busy = false;
                self.setup_state.busy_label = None;

                match result {
                    Ok((config, cards, sync_report)) => {
                        let has_issues = self.apply_deck_import_or_sync_outcome(
                            config,
                            cards,
                            sync_report,
                            "Audio Quality Warnings Detected",
                            "Use Auto-Exclude Invalid Audio Cards below or click Continue to Practice.",
                        );
                        if !has_issues {
                            self.show_setup_modal = false;
                        }
                    }
                    Err(err_msg) => {
                        self.report_error_message(
                            "Deck Import Failed",
                            err_msg,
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
                return ControlFlow::Break(self.launch_sync_active_deck());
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
                        if let Some(dir) = discovered_media {
                            config.source.set_media_dir(dir.clone());
                            self.setup_state.media_dir_input = dir.display().to_string();
                        }
                        self.apply_deck_import_or_sync_outcome(
                            config,
                            cards,
                            sync_report,
                            "Audio Quality Warnings Detected During Sync",
                            "Open Manage / Re-import Deck or Excluded Cards below to auto-exclude flagged clips.",
                        );
                    }
                    Err(err_msg) => {
                        self.report_error_message(
                            "Deck Sync Failed",
                            err_msg,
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
                    return ControlFlow::Break(Task::none());
                };
                let Some(card) = self.setup_state.current_preview_card() else {
                    return ControlFlow::Break(Task::none());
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
                    return ControlFlow::Break(Task::none());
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
            other => return ControlFlow::Continue(other),
        }
        ControlFlow::Break(Task::none())
    }

    fn apply_deck_import_or_sync_outcome(
        &mut self,
        config: DeckConfig,
        cards: Vec<AnkiCard>,
        sync_report: DeckSyncReport,
        warning_title: &str,
        warning_hint: &str,
    ) -> bool {
        let sync_summary = sync_report.summary_line();
        let audio_report = sync_report.audio_report;
        let has_issues = audio_report.has_issues();
        let warning_summary = has_issues.then(|| audio_report.summary_line());

        if let Some(db_path) = self.resolve_db_path_opt()
            && let Ok(db) = KotodamaDb::open(&db_path)
            && let Ok(meta) = db.load_deck_workspace_metadata()
        {
            let deck_names: Vec<String> = meta.excluded_card_ids.keys().cloned().collect();
            for deck in deck_names {
                for (id, label, reason) in meta.excluded_entries_with_reasons_for_deck(&deck) {
                    self.deck_workspace
                        .exclude_card_with_reason(&deck, id, Some(label), reason);
                }
            }
        }

        self.deck_workspace
            .saved_mappings
            .insert(config.deck_name.clone(), config.field_mapping.clone());
        self.deck_workspace.active_deck = Some(config);
        self.loaded_cards = cards;
        self.setup_state.audio_report = Some(audio_report);
        self.last_deck_sync_status = Some(sync_summary);
        self.persist_deck_workspace();
        self.sync_lan_server_media_dir();

        if let Some(summary) = warning_summary {
            self.report_warning(warning_title, summary, Some(warning_hint.to_string()));
        }
        has_issues
    }

    fn update_collection_path(&mut self, new_path: String) {
        let old_inferred = (!self.setup_state.collection_path_input.trim().is_empty())
            .then(|| {
                reader::infer_media_dir(&PathBuf::from(
                    self.setup_state.collection_path_input.trim(),
                ))
            })
            .map(|path| path.display().to_string());

        let should_update_media = self.setup_state.media_dir_input.trim().is_empty()
            || old_inferred.as_deref() == Some(self.setup_state.media_dir_input.trim());

        let media_from_path = {
            let trimmed = new_path.trim();
            if trimmed.is_empty() {
                String::new()
            } else {
                reader::infer_media_dir(&PathBuf::from(trimmed))
                    .display()
                    .to_string()
            }
        };
        self.setup_state.collection_path_input = new_path;
        if should_update_media {
            self.setup_state.media_dir_input = media_from_path;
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
            self.report_error_message(
                "Media Directory Missing",
                "Media directory path is not configured.",
                Some("Select your collection.media folder in Setup Step 1.".to_string()),
            );
            return Task::none();
        };

        let Some(audio_path) = validator::resolve_media_path(&media_dir, &filename) else {
            self.report_error_message(
                "No Audio Clip Found",
                "No valid audio filename was extracted for this card.",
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

    fn handle_validate_and_save_deck(&mut self) -> Task<Message> {
        let Some(deck_name) = self.setup_state.selected_deck_name.clone() else {
            self.report_error_message(
                "No Deck Selected",
                "Please choose a deck before saving.",
                None,
            );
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
            self.report_error_message(
                "Media Directory Missing",
                "A collection.media folder is required to validate reference audio.",
                Some("Select your collection.media directory in Setup Step 1.".to_string()),
            );
            return Task::none();
        };
        source.set_media_dir(media_dir.clone());

        self.setup_state.is_busy = true;
        self.setup_state.busy_label = Some(format!(
            "Importing learned cards and verifying audio for {deck_name}..."
        ));
        let db_path = self.resolve_db_path_opt();
        let scorer = self.phoneme_scorer.clone();
        let ready_cache_dir = self
            .resolve_phoneme_cache_dir()
            .filter(|dir| model_manager::inspect_cached_model(dir).is_ready());

        Task::perform(
            run_blocking(move || {
                let mut cards = reader::import_learned_cards(&source, &deck_name, &mapping)?;
                let mut config = DeckConfig {
                    deck_name,
                    source,
                    field_mapping: mapping,
                    last_synced_at: Some(Utc::now()),
                    flagged_audio_count: 0,
                };
                let sync_report = validate_verify_and_sync_deck(
                    db_path.as_deref(),
                    &mut config,
                    &mut cards,
                    Some(media_dir.as_path()),
                    scorer,
                    ready_cache_dir,
                )?;
                Ok((config, cards, sync_report))
            }),
            Message::DeckImportCompleted,
        )
    }

    pub(crate) fn launch_sync_active_deck(&mut self) -> Task<Message> {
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

        let db_path = self.resolve_db_path_opt();
        let fallback_media_dir = self.setup_state.effective_media_dir();
        let scorer = self.phoneme_scorer.clone();
        let ready_cache_dir = self
            .resolve_phoneme_cache_dir()
            .filter(|dir| model_manager::inspect_cached_model(dir).is_ready());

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
                    .or_else(|| resolve_media_dir_for_source(&active.source))
                    .or(fallback_media_dir);

                let mut updated_source = active.source;
                if let Some(ref dir) = discovered_media {
                    updated_source.set_media_dir(dir.clone());
                }
                let mut updated_config = DeckConfig {
                    deck_name: active.deck_name,
                    source: updated_source,
                    field_mapping: active.field_mapping,
                    last_synced_at: Some(Utc::now()),
                    flagged_audio_count: 0,
                };
                let sync_report = validate_verify_and_sync_deck(
                    db_path.as_deref(),
                    &mut updated_config,
                    &mut cards,
                    discovered_media.as_deref(),
                    scorer,
                    ready_cache_dir,
                )?;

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
}

fn validate_verify_and_sync_deck(
    db_path: Option<&Path>,
    config: &mut DeckConfig,
    cards: &mut Vec<AnkiCard>,
    media_dir: Option<&Path>,
    scorer: Option<Arc<PhonemeCtcMoraScorer<OrtPhonemeCtcBackend>>>,
    ready_cache_dir: Option<PathBuf>,
) -> Result<DeckSyncReport> {
    let mut db = db_path.and_then(|path| KotodamaDb::open(path).ok());
    let existing_by_id: HashMap<i64, AnkiCard> = db
        .as_ref()
        .and_then(|conn| conn.load_imported_cards(&config.deck_name).ok())
        .map(|list| list.into_iter().map(|c| (c.card_id, c)).collect())
        .unwrap_or_default();

    let mut report = match media_dir {
        Some(dir) => validator::validate_deck_cards(cards, dir),
        None => DeckAudioReport {
            total_cards: cards.len(),
            ..DeckAudioReport::default()
        },
    };

    let force_recheck_card_ids: HashSet<i64> = cards
        .iter()
        .filter_map(|card| {
            let prev = existing_by_id.get(&card.card_id)?;
            let changed = prev.word != card.word
                || prev.kana != card.kana
                || prev.sentence != card.sentence
                || prev.sentence_kana != card.sentence_kana
                || prev.word_audio != card.word_audio
                || prev.sentence_audio != card.sentence_audio
                || prev.word_audio_sha256 != card.word_audio_sha256
                || prev.sentence_audio_sha256 != card.sentence_audio_sha256;
            changed.then_some(card.card_id)
        })
        .collect();

    if let Some(dir) = media_dir {
        let active_scorer = scorer.or_else(|| {
            ready_cache_dir
                .as_deref()
                .and_then(|cache_dir| OrtPhonemeCtcBackend::load_from_dir(cache_dir).ok())
                .map(|backend| Arc::new(PhonemeCtcMoraScorer::new(backend)))
        });
        if let Some(active_scorer) = active_scorer {
            let failures = verifier::verify_deck_reference_audio(
                cards,
                dir,
                active_scorer.as_ref(),
                db.as_ref(),
                &mut report,
            );
            if !failures.is_empty()
                && let Some(ref mut conn) = db
            {
                report.auto_excluded_cards = conn.apply_canonical_auto_exclusions(
                    &config.deck_name,
                    &failures,
                    &force_recheck_card_ids,
                )?;
            }
        }
    }

    config.flagged_audio_count = report.flagged_cards;
    config.validate()?;
    persist_or_fallback_deck_sync(db_path, config, cards, report)
}
