// SPDX-License-Identifier: MPL-2.0

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use chrono::{NaiveDate, Utc};

use crate::ui::handlers::practice::{PracticeEvaluationInput, evaluate_practice_take};
use kotodama_core::models::{
    AnkiCard, AnkiCollectionSummary, AnkiDeckSummary, AnkiNoteType, AnkiRawNote, AudioQualityIssue,
    CtcLogitsMatrix, CsvExportReport, DEFAULT_MIC_INPUT_GAIN, DailyGoal, DailyLessonPlan,
    DailyStreak, DashboardSnapshot, DashboardTimeRange, DecodedAudio, DeckAudioReport, DeckConfig,
    DeckSource, DeckSyncReport, ErrorSeverity, FieldMapping, FocusedPracticeKind, FsrsRating,
    InputDeviceInfo, KanaSortOrder, KanaStats, LessonBlock, LessonBlockKind, LessonGradingState,
    LessonItem, MAX_MIC_INPUT_GAIN, MIN_MIC_INPUT_GAIN, NavTab, PhonemeModelStatus,
    PitchPatternKind, PlaybackSpeed, PracticeMode, PracticeShortcutAction, PracticeTargetClip,
    ResolvedTheme, ScoreThresholds, SkillKey, TeachingPromptInfo, ThemePreference,
};
use kotodama_core::scoring::fsrs_bridge::FsrsScheduler;
use kotodama_core::scoring::model_manager::ModelDownloadHandle;
use kotodama_core::scoring::mora::{PhonemeCtcBackend, PhonemeCtcMoraScorer};
use kotodama_core::storage::{self, db::KotodamaDb};
use crate::ui::messages::{DeckSyncOutcome, Message};
use crate::ui::practice::{LessonStep, PracticePhase};
use crate::ui::setup::{NONE_FIELD_OPTION, SetupSourceMode};
use crate::ui::state::{KotodamaApp, SYSTEM_DEFAULT_MIC_OPTION};
use crate::ui::theme;

static UI_TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

fn temp_config_paths(label: &str) -> (PathBuf, PathBuf, PathBuf) {
    let id = UI_TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "kotodama_ui_test_{label}_{}_{}",
        std::process::id(),
        id
    ));
    let settings = dir.join("settings.json");
    let deck = dir.join("deck_config.json");
    (dir, settings, deck)
}

fn make_tone(freq_hz: f32) -> DecodedAudio {
    let rate = 16_000_u32;
    let len = (rate / 2) as usize;
    DecodedAudio {
        samples: (0..len)
            .map(|i| (std::f32::consts::TAU * freq_hz * i as f32 / rate as f32).sin() * 0.4)
            .collect(),
        sample_rate: rate,
        channels: 1,
    }
}

fn sample_practice_card(card_id: i64, word: &str, kana: &str) -> AnkiCard {
    AnkiCard {
        card_id,
        note_id: card_id * 10,
        deck_name: "Core 2k".to_string(),
        word: word.to_string(),
        kana: kana.to_string(),
        sentence: Some(format!("{word}の例文")),
        sentence_kana: Some(format!("{kana}のれいぶん")),
        word_audio: format!("word_{card_id}.mp3"),
        word_audio_sha256: None,
        sentence_audio: Some(format!("sent_{card_id}.mp3")),
        sentence_audio_sha256: None,
        anki_queue: AnkiCard::LEARNED_QUEUE,
        audio_issues: Vec::new(),
        last_pitch_error_percent: None,
        phonetic_profile: None,
    }
}

#[test]
fn update_switches_tabs_modes_and_settings() {
    let mut app = KotodamaApp::default();
    assert_eq!(app.active_tab, NavTab::Dashboard);
    assert_eq!(app.title(), "Kotodama — Dashboard");
    assert!(app.show_setup_modal);

    let _ = app.update(Message::CloseSetupModal);
    assert!(!app.show_setup_modal);

    let _ = app.update(Message::SelectTab(NavTab::Practice));
    assert_eq!(app.active_tab, NavTab::Practice);
    assert_eq!(app.title(), "Kotodama — Practice");

    let _ = app.update(Message::SelectTab(NavTab::Settings));
    assert_eq!(app.active_tab, NavTab::Settings);
    assert_eq!(app.title(), "Kotodama — Settings");

    let _ = app.update(Message::ToggleAutoStopVad(false));
    let _ = app.update(Message::ToggleBlindMode(true));
    let _ = app.update(Message::SelectPlaybackSpeed(PlaybackSpeed::Slow));
    let _ = app.update(Message::SetDailyGoalLessons(2));

    assert!(!app.settings.auto_stop_vad);
    assert!(app.settings.blind_mode);
    assert_eq!(app.settings.playback_speed, PlaybackSpeed::Slow);
    assert_eq!(app.settings.daily_goal, DailyGoal::Lessons(2));
    assert_eq!(app.streak.daily_goal, DailyGoal::Lessons(2));
}

#[test]
fn system_theme_updates_follow_os_only_when_preference_is_system() {
    let mut app = KotodamaApp::default();
    assert_eq!(app.resolved_theme(), ResolvedTheme::Light);

    let _ = app.update(Message::SystemThemeChanged(iced::theme::Mode::Dark));
    assert_eq!(app.resolved_theme(), ResolvedTheme::Dark);
    assert_eq!(
        app.theme().palette().background,
        theme::DARK_TOKENS.canvas_bg
    );

    let _ = app.update(Message::SetThemePreference(ThemePreference::Light));
    assert_eq!(app.resolved_theme(), ResolvedTheme::Light);

    let _ = app.update(Message::SystemThemeChanged(iced::theme::Mode::Dark));
    assert_eq!(app.resolved_theme(), ResolvedTheme::Light);

    let _ = app.update(Message::CycleThemePreference);
    assert_eq!(app.settings.theme_preference, ThemePreference::Dark);
    assert_eq!(app.resolved_theme(), ResolvedTheme::Dark);

    let _ = app.update(Message::CycleThemePreference);
    assert_eq!(app.settings.theme_preference, ThemePreference::System);
    assert_eq!(app.resolved_theme(), ResolvedTheme::Dark);
}

#[test]
fn theme_preference_changes_persist_to_settings_file() -> anyhow::Result<()> {
    let (dir, settings_path, deck_path) = temp_config_paths("theme");

    let mut app = KotodamaApp::with_config_paths(settings_path.clone(), deck_path);
    let _ = app.update(Message::SetThemePreference(ThemePreference::Dark));
    assert!(app.toasts.is_empty());

    let loaded = storage::load_settings(&settings_path)?;
    assert_eq!(loaded.theme_preference, ThemePreference::Dark);

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn setup_source_mode_infers_media_dir_and_updates_live_preview() {
    let mut app = KotodamaApp::default();

    let _ = app.update(Message::SelectSetupSourceMode(SetupSourceMode::AnkiConnect));
    assert_eq!(app.setup_state.source_mode, SetupSourceMode::AnkiConnect);
    let _ = app.update(Message::SelectSetupSourceMode(
        SetupSourceMode::LocalCollection,
    ));

    let profile_dir = PathBuf::from("/home/user/.local/share/Anki2/User 1");
    let collection_path = profile_dir.join("collection.anki2");
    let expected_media_dir = profile_dir.join("collection.media");

    let _ = app.update(Message::CollectionFilePicked(Ok(Some(
        collection_path.clone(),
    ))));
    assert_eq!(
        PathBuf::from(&app.setup_state.media_dir_input),
        expected_media_dir
    );

    let summary = AnkiCollectionSummary {
        source: DeckSource::LocalCollection {
            collection_path,
            media_dir: expected_media_dir,
        },
        decks: vec![AnkiDeckSummary {
            deck_id: 10,
            name: "Core 2k".to_string(),
            learned_card_count: 2,
            total_card_count: 5,
        }],
        note_types: vec![AnkiNoteType {
            id: 20,
            name: "Core".to_string(),
            field_names: vec![
                "Expression".to_string(),
                "Reading".to_string(),
                "AltReading".to_string(),
                "WordAudio".to_string(),
                "Sentence".to_string(),
            ],
        }],
    };

    let _ = app.update(Message::CollectionLoaded(Ok((summary, None))));
    assert!(app.setup_state.collection.is_some());

    app.setup_state.selected_deck_name = Some("Core 2k".to_string());
    let notes = vec![
        AnkiRawNote {
            card_id: 1,
            note_id: 100,
            deck_name: "Core 2k".to_string(),
            note_type_id: 20,
            anki_queue: AnkiCard::LEARNED_QUEUE,
            fields: BTreeMap::from([
                ("Expression".to_string(), "靴".to_string()),
                ("Reading".to_string(), "くつ".to_string()),
                ("AltReading".to_string(), "クツ".to_string()),
                ("WordAudio".to_string(), "[sound:kutsu.mp3]".to_string()),
                ("Sentence".to_string(), "新しい靴".to_string()),
            ]),
        },
        AnkiRawNote {
            card_id: 2,
            note_id: 101,
            deck_name: "Core 2k".to_string(),
            note_type_id: 20,
            anki_queue: AnkiCard::LEARNED_QUEUE,
            fields: BTreeMap::from([
                ("Expression".to_string(), "水".to_string()),
                ("Reading".to_string(), "みず".to_string()),
                ("AltReading".to_string(), "ミズ".to_string()),
                ("WordAudio".to_string(), "[sound:mizu.mp3]".to_string()),
                ("Sentence".to_string(), "冷たい水".to_string()),
            ]),
        },
    ];

    let _ = app.update(Message::DeckSamplesLoaded(Ok(notes)));
    let first_preview = app
        .setup_state
        .current_preview_card()
        .expect("preview card should exist");
    assert_eq!(first_preview.word, "靴");
    assert_eq!(first_preview.kana, "くつ");
    assert_eq!(first_preview.word_audio, "kutsu.mp3");

    let _ = app.update(Message::MapKanaField("AltReading".to_string()));
    let _ = app.update(Message::MapSentenceField(NONE_FIELD_OPTION.to_string()));
    let updated_preview = app
        .setup_state
        .current_preview_card()
        .expect("preview card should exist");
    assert_eq!(updated_preview.kana, "クツ");
    assert_eq!(updated_preview.sentence, None);

    let _ = app.update(Message::NextPreviewCard);
    assert_eq!(app.setup_state.sample_index, 1);
    let second_preview = app
        .setup_state
        .current_preview_card()
        .expect("second preview card should exist");
    assert_eq!(second_preview.word, "水");
    assert_eq!(second_preview.kana, "ミズ");

    let _ = app.update(Message::PrevPreviewCard);
    assert_eq!(app.setup_state.sample_index, 0);
}

#[test]
fn deck_import_persists_workspace_and_surfaces_gigo_warning_toast() -> anyhow::Result<()> {
    let (dir, settings_path, deck_path) = temp_config_paths("deck_import");
    let mut app = KotodamaApp::with_config_paths(settings_path, deck_path.clone());

    let mapping = FieldMapping {
        word_field: "Expression".to_string(),
        kana_field: "Reading".to_string(),
        sentence_field: None,
        sentence_kana_field: None,
        word_audio_field: "WordAudio".to_string(),
        sentence_audio_field: None,
    };
    let config = DeckConfig {
        deck_name: "Core 2k".to_string(),
        source: DeckSource::AnkiConnect {
            endpoint_url: "http://127.0.0.1:8765".to_string(),
            media_dir: None,
        },
        field_mapping: mapping.clone(),
        last_synced_at: Some(Utc::now()),
        flagged_audio_count: 1,
    };
    let card = AnkiCard {
        card_id: 11,
        note_id: 22,
        deck_name: "Core 2k".to_string(),
        word: "橋".to_string(),
        kana: "はし".to_string(),
        sentence: None,
        sentence_kana: None,
        word_audio: "hashi.mp3".to_string(),
        word_audio_sha256: None,
        sentence_audio: None,
        sentence_audio_sha256: None,
        anki_queue: AnkiCard::LEARNED_QUEUE,
        audio_issues: vec![AudioQualityIssue::MissingFile],
        last_pitch_error_percent: None,
        phonetic_profile: None,
    };
    let report = DeckAudioReport {
        total_cards: 1,
        total_clips_checked: 1,
        flagged_cards: 1,
        missing_files: 1,
        too_short_clips: 0,
        clipped_clips: 0,
        decode_failures: 0,
        ..DeckAudioReport::default()
    };

    let sync_report = DeckSyncReport {
        deck_name: "Core 2k".to_string(),
        added_cards: 1,
        updated_cards: 0,
        removed_cards: 0,
        total_cards: 1,
        preserved_exclusions: 0,
        preserved_fsrs_states: 0,
        audio_report: report,
    };

    let _ = app.update(Message::DeckImportCompleted(Ok((
        config.clone(),
        vec![card],
        sync_report,
    ))));

    assert_eq!(app.deck_workspace.active_deck.as_ref(), Some(&config));
    assert_eq!(app.loaded_cards.len(), 1);
    assert_eq!(app.active_practice_cards().len(), 1);
    assert!(app.show_setup_modal);
    assert_eq!(app.toasts.len(), 1);
    assert_eq!(app.toasts[0].severity, ErrorSeverity::Warning);

    let persisted = storage::load_deck_workspace(&deck_path)?;
    assert_eq!(persisted.active_deck, Some(config));
    assert_eq!(persisted.saved_mappings.get("Core 2k"), Some(&mapping));

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn card_exclusions_filter_practice_queue_and_persist_across_reloads() -> anyhow::Result<()> {
    let (dir, settings_path, deck_path) = temp_config_paths("card_exclusions");
    let mut app = KotodamaApp::with_config_paths(settings_path, deck_path.clone());

    let mapping = FieldMapping {
        word_field: "Expression".to_string(),
        kana_field: "Reading".to_string(),
        sentence_field: None,
        sentence_kana_field: None,
        word_audio_field: "WordAudio".to_string(),
        sentence_audio_field: None,
    };
    let config = DeckConfig {
        deck_name: "Core 2k".to_string(),
        source: DeckSource::AnkiConnect {
            endpoint_url: "http://127.0.0.1:8765".to_string(),
            media_dir: None,
        },
        field_mapping: mapping,
        last_synced_at: Some(Utc::now()),
        flagged_audio_count: 1,
    };
    let clean_card = AnkiCard {
        card_id: 10,
        note_id: 100,
        deck_name: "Core 2k".to_string(),
        word: "水".to_string(),
        kana: "みず".to_string(),
        sentence: None,
        sentence_kana: None,
        word_audio: "mizu.mp3".to_string(),
        word_audio_sha256: None,
        sentence_audio: None,
        sentence_audio_sha256: None,
        anki_queue: AnkiCard::LEARNED_QUEUE,
        audio_issues: Vec::new(),
        last_pitch_error_percent: None,
        phonetic_profile: None,
    };
    let bad_card = AnkiCard {
        card_id: 11,
        note_id: 101,
        deck_name: "Core 2k".to_string(),
        word: "橋".to_string(),
        kana: "はし".to_string(),
        sentence: None,
        sentence_kana: None,
        word_audio: "missing.mp3".to_string(),
        word_audio_sha256: None,
        sentence_audio: None,
        sentence_audio_sha256: None,
        anki_queue: AnkiCard::LEARNED_QUEUE,
        audio_issues: vec![AudioQualityIssue::MissingFile],
        last_pitch_error_percent: None,
        phonetic_profile: None,
    };
    let report = DeckAudioReport {
        total_cards: 2,
        total_clips_checked: 2,
        flagged_cards: 1,
        missing_files: 1,
        too_short_clips: 0,
        clipped_clips: 0,
        decode_failures: 0,
        ..DeckAudioReport::default()
    };

    let sync_report = DeckSyncReport {
        deck_name: "Core 2k".to_string(),
        added_cards: 2,
        updated_cards: 0,
        removed_cards: 0,
        total_cards: 2,
        preserved_exclusions: 0,
        preserved_fsrs_states: 0,
        audio_report: report,
    };

    let _ = app.update(Message::DeckImportCompleted(Ok((
        config,
        vec![clean_card.clone(), bad_card],
        sync_report,
    ))));
    assert_eq!(app.active_practice_cards().len(), 2);

    let _ = app.update(Message::AutoExcludeInvalidAudioCards);
    assert_eq!(app.excluded_count_for_active_deck(), 1);
    assert_eq!(app.active_practice_cards(), vec![&clean_card]);

    let reloaded = storage::load_deck_workspace(&deck_path)?;
    assert!(reloaded.is_card_excluded("Core 2k", 11));
    assert_eq!(reloaded.filter_active_cards("Core 2k", &app.loaded_cards).len(), 1);

    app.setup_state.selected_deck_name = Some("Core 2k".to_string());
    app.setup_state.sample_notes = vec![AnkiRawNote {
        card_id: 10,
        note_id: 100,
        deck_name: "Core 2k".to_string(),
        note_type_id: 1,
        anki_queue: AnkiCard::LEARNED_QUEUE,
        fields: BTreeMap::from([
            ("Expression".to_string(), "水".to_string()),
            ("Reading".to_string(), "みず".to_string()),
            ("WordAudio".to_string(), "[sound:mizu.mp3]".to_string()),
        ]),
    }];
    app.setup_state.draft_mapping = reloaded
        .active_deck
        .as_ref()
        .expect("active deck should exist")
        .field_mapping
        .clone();

    let _ = app.update(Message::ExcludePreviewCard);
    assert_eq!(app.excluded_count_for_active_deck(), 2);
    assert!(app.active_practice_cards().is_empty());

    let _ = app.update(Message::RestoreCard {
        deck_name: "Core 2k".to_string(),
        card_id: 10,
    });
    assert_eq!(app.excluded_count_for_active_deck(), 1);
    assert_eq!(app.active_practice_cards(), vec![&clean_card]);

    let _ = app.update(Message::RestoreAllExcludedCards("Core 2k".to_string()));
    assert_eq!(app.excluded_count_for_active_deck(), 0);
    assert_eq!(app.active_practice_cards().len(), 2);

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn recoverable_errors_create_render_and_dismiss_toasts_without_panicking() {
    let mut app = KotodamaApp::default();
    assert!(app.toasts.is_empty());

    let err = anyhow::anyhow!("Missing audio file test.mp3");
    app.report_error("Audio Missing", &err, Some("Pick another deck".to_string()));
    let _ = app.update(Message::CollectionFilePicked(Err("Portal closed".to_string())));
    let _ = app.update(Message::CollectionLoaded(Err("Bad SQLite".to_string())));
    let _ = app.update(Message::AudioPlaybackFinished(Err("No device".to_string())));
    let _ = app.update(Message::DeckSyncCompleted(Err("AnkiConnect offline".to_string())));
    assert_eq!(app.toasts.len(), 5);
    assert_eq!(app.toasts[0].severity, ErrorSeverity::Error);

    {
        let _rendered_with_toasts = app.view();
    }

    let first_id = app.toasts[0].id;
    let _ = app.update(Message::DismissToast(first_id));
    assert_eq!(app.toasts.len(), 4);
    assert_ne!(app.toasts[0].id, first_id);

    let _ = app.update(Message::ClearAllToasts);
    assert!(app.toasts.is_empty());
}

#[test]
fn mic_calibration_settings_update_and_persist() -> anyhow::Result<()> {
    let (dir, settings_path, deck_path) = temp_config_paths("mic_calibration");
    let mut app = KotodamaApp::with_config_paths(settings_path.clone(), deck_path);

    let _ = app.update(Message::SetVadRmsThreshold(0.045));
    assert!((app.settings.vad_rms_threshold - 0.045).abs() < 1e-6);

    let _ = app.update(Message::SetVadRmsThreshold(0.99));
    assert!((app.settings.vad_rms_threshold - 0.15).abs() < 1e-6);

    let _ = app.update(Message::SetVadSilenceMs(600));
    assert_eq!(app.settings.vad_silence_ms, 600);

    let _ = app.update(Message::SelectInputDevice("USB Podcast Mic".to_string()));
    assert_eq!(
        app.settings.preferred_input_device.as_deref(),
        Some("USB Podcast Mic")
    );

    let _ = app.update(Message::SelectInputDevice(
        SYSTEM_DEFAULT_MIC_OPTION.to_string(),
    ));
    assert_eq!(app.settings.preferred_input_device, None);

    let _ = app.update(Message::InputDevicesLoaded(Ok(vec![InputDeviceInfo {
        name: "Built-in Mic".to_string(),
        is_default: true,
    }])));
    assert_eq!(app.input_devices.len(), 1);

    let _ = app.update(Message::InputDevicesLoaded(Err(
        "Audio daemon unavailable".to_string(),
    )));
    assert_eq!(app.toasts.len(), 1);

    let persisted = storage::load_settings(&settings_path)?;
    assert!((persisted.vad_rms_threshold - 0.15).abs() < 1e-6);
    assert_eq!(persisted.vad_silence_ms, 600);
    assert_eq!(persisted.preferred_input_device, None);

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn export_completion_and_error_handlers_update_status_and_toasts() {
    let mut app = KotodamaApp::default();

    let _ = app.update(Message::CsvExportCompleted(Ok(None)));
    assert!(app.last_export_status.is_none());
    assert!(app.toasts.is_empty());

    let report = CsvExportReport {
        reviews_path: PathBuf::from("/tmp/exports/kotodama_review_history.csv"),
        kana_confusion_path: PathBuf::from("/tmp/exports/kotodama_kana_confusion.csv"),
        pitch_errors_path: PathBuf::from("/tmp/exports/kotodama_pitch_errors.csv"),
        review_rows: 3,
        kana_rows: 5,
        pitch_rows: 2,
    };
    let _ = app.update(Message::CsvExportCompleted(Ok(Some(report))));
    assert!(
        app.last_export_status
            .as_deref()
            .is_some_and(|s| s.contains("3 reviews, 5 kana rows, 2 pitch rows"))
    );

    let _ = app.update(Message::JsonExportCompleted(Ok(Some(PathBuf::from(
        "/tmp/exports/kotodama_export.json",
    )))));
    assert!(
        app.last_export_status
            .as_deref()
            .is_some_and(|s| s.contains("kotodama_export.json"))
    );

    let _ = app.update(Message::CsvExportCompleted(Err("Permission denied".to_string())));
    let _ = app.update(Message::JsonExportCompleted(Err("Disk full".to_string())));
    assert_eq!(app.toasts.len(), 2);
    assert!(app.toasts.iter().all(|t| t.severity == ErrorSeverity::Error));
}

#[test]
fn practice_shortcuts_toggle_blind_speed_and_cancel_countdown() {
    let mut app = KotodamaApp::default();
    assert!(!app.settings.blind_mode);
    assert_eq!(app.settings.playback_speed, PlaybackSpeed::Normal);

    let _ = app.update(Message::PracticeKeyShortcut(
        PracticeShortcutAction::ToggleBlindMode,
    ));
    let _ = app.update(Message::PracticeKeyShortcut(
        PracticeShortcutAction::TogglePlaybackSpeed,
    ));
    assert!(app.settings.blind_mode);
    assert_eq!(app.settings.playback_speed, PlaybackSpeed::Slow);

    let plan = DailyLessonPlan {
        date: NaiveDate::from_ymd_opt(2026, 12, 9).expect("valid date"),
        focus_skill: SkillKey::RhythmDurationAccuracy,
        focus_label: "Sentence Shadowing".to_string(),
        perception_unlocked: true,
        sentence_length_ceiling: 8,
        blocks: vec![LessonBlock {
            kind: LessonBlockKind::SentenceShadowing,
            title: "Sentence Shadowing".to_string(),
            subtitle: "Shadow sentences".to_string(),
            grading_state: LessonGradingState::Graded,
            micro_lesson_id: None,
            items: vec![LessonItem {
                card: sample_practice_card(1, "水", "みず"),
                target_clip: PracticeTargetClip::Sentence,
                target_skill: SkillKey::RhythmDurationAccuracy,
                perception: None,
                teaching: None,
                audio_slice_ms: None,
                phrase_slice: None,
            }],
        }],
    };
    app.practice_state.begin_daily_lesson(&plan, true);
    assert!(
        !app.practice_state
            .active_step()
            .and_then(LessonStep::speaking)
            .expect("speaking step active")
            .text_revealed
    );

    if let Some(speaking) = app
        .practice_state
        .active_step_mut()
        .and_then(LessonStep::speaking_mut)
    {
        speaking.start_countdown(Instant::now());
    }
    assert!(app.practice_state.has_active_countdown());

    let _ = app.update(Message::PracticeKeyShortcut(
        PracticeShortcutAction::CancelActive,
    ));
    assert!(!app.practice_state.has_active_countdown());

    let _ = app.update(Message::PracticeRevealText);
    assert!(
        app.practice_state
            .active_step()
            .and_then(LessonStep::speaking)
            .expect("speaking step active")
            .text_revealed
    );

    let _ = app.update(Message::PracticeKeyShortcut(
        PracticeShortcutAction::ToggleBlindMode,
    ));
    assert!(!app.settings.blind_mode);
}

#[test]
fn practice_daily_goal_minutes_and_lesson_tick_track_time_cleanly() -> anyhow::Result<()> {
    let (dir, settings_path, deck_path) = temp_config_paths("practice_cap");
    let mut app = KotodamaApp::with_config_paths(settings_path.clone(), deck_path);

    let _ = app.update(Message::SetDailyGoalMinutes(5));
    assert_eq!(app.settings.daily_goal, DailyGoal::Minutes(5));
    assert_eq!(app.streak.daily_goal, DailyGoal::Minutes(5));
    assert_eq!(storage::load_settings(&settings_path)?.daily_goal, DailyGoal::Minutes(5));

    let plan = DailyLessonPlan {
        date: NaiveDate::from_ymd_opt(2026, 12, 9).expect("valid date"),
        focus_skill: SkillKey::ProductionAtamadaka,
        focus_label: "Atamadaka".to_string(),
        perception_unlocked: true,
        sentence_length_ceiling: 8,
        blocks: vec![LessonBlock {
            kind: LessonBlockKind::BlockedProduction,
            title: "Word Pronunciation".to_string(),
            subtitle: "Words".to_string(),
            grading_state: LessonGradingState::Graded,
            micro_lesson_id: None,
            items: vec![LessonItem {
                card: sample_practice_card(1, "橋", "はし"),
                target_clip: PracticeTargetClip::Word,
                target_skill: SkillKey::ProductionAtamadaka,
                perception: None,
                teaching: None,
                audio_slice_ms: None,
                phrase_slice: None,
            }],
        }],
    };
    app.practice_state.begin_daily_lesson(&plan, false);
    app.practice_state.session_elapsed_ms = 120_000;
    let _ = app.update(Message::PracticeSessionTick);
    assert_eq!(app.practice_state.session_elapsed_ms, 121_000);
    assert!(app.practice_state.is_speaking_step());

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn practice_error_paths_handle_missing_deck_and_failed_takes_gracefully() {
    let mut app = KotodamaApp::default();

    let _ = app.update(Message::StartFocusedPractice(FocusedPracticeKind::PitchListening));
    assert!(matches!(app.practice_state.phase, PracticePhase::Lobby));
    assert_eq!(app.toasts.len(), 1);
    assert_eq!(app.toasts[0].severity, ErrorSeverity::Warning);

    let _ = app.update(Message::ClearAllToasts);
    let plan = DailyLessonPlan {
        date: NaiveDate::from_ymd_opt(2026, 12, 9).expect("valid date"),
        focus_skill: SkillKey::ProductionHeiban,
        focus_label: "Heiban".to_string(),
        perception_unlocked: true,
        sentence_length_ceiling: 8,
        blocks: vec![LessonBlock {
            kind: LessonBlockKind::BlockedProduction,
            title: "Word Pronunciation".to_string(),
            subtitle: "Words".to_string(),
            grading_state: LessonGradingState::Graded,
            micro_lesson_id: None,
            items: vec![LessonItem {
                card: sample_practice_card(10, "靴", "くつ"),
                target_clip: PracticeTargetClip::Word,
                target_skill: SkillKey::ProductionHeiban,
                perception: None,
                teaching: None,
                audio_slice_ms: None,
                phrase_slice: None,
            }],
        }],
    };
    app.practice_state.begin_daily_lesson(&plan, false);
    assert!(app.practice_state.is_speaking_step());

    let _ = app.update(Message::PracticePlayUserTake);
    assert_eq!(app.toasts.len(), 1);

    let take_gen = app.practice_state.take_generation;
    let _ = app.update(Message::PracticeTakeEvaluated {
        take_generation: take_gen,
        result: Err("No voiced pitch frames detected".to_string()),
    });
    assert_eq!(app.toasts.len(), 2);
    assert_eq!(app.toasts[1].severity, ErrorSeverity::Error);
}

#[test]
fn practice_take_scoring_evaluates_synthetic_audio_across_all_modes() -> anyhow::Result<()> {
    struct TestUiCtcBackend;
    impl PhonemeCtcBackend for TestUiCtcBackend {
        fn name(&self) -> &'static str {
            "test-ui-ctc-backend"
        }

        fn infer_logits(&self, _mono_16khz: &[f32]) -> anyhow::Result<CtcLogitsMatrix> {
            let vocab = vec![
                "PAD".to_string(),
                "i".to_string(),
                "u".to_string(),
                "m".to_string(),
                "z".to_string(),
            ];
            let seq = [0_usize, 3, 3, 0, 1, 1, 0, 4, 4, 0, 2, 2, 0];
            let mut logits = vec![-6.0_f32; seq.len() * vocab.len()];
            for (t, &tok) in seq.iter().enumerate() {
                logits[t * vocab.len() + tok] = 6.0;
            }
            CtcLogitsMatrix::new(seq.len(), vocab.len(), logits, vocab, 0)
        }
    }

    let ref_audio = make_tone(180.0);
    let user_audio = make_tone(210.0);
    let card = sample_practice_card(3, "水", "みず");
    let thresholds = ScoreThresholds::default();
    let scorer = PhonemeCtcMoraScorer::new(TestUiCtcBackend);

    for mode in PracticeMode::ALL {
        let eval = evaluate_practice_take(PracticeEvaluationInput {
            card: &card,
            mode,
            target_clip: PracticeTargetClip::Word,
            scored_audio: user_audio.clone(),
            reference_audio: Some(ref_audio.clone()),
            reference_path: None,
            thresholds: &thresholds,
            duration_ms: 500,
            mora_scorer: Some(&scorer),
            reference_realization: None,
        })?;
        assert_eq!(eval.card_id, 3);
        assert_eq!(eval.mode, mode);
        assert!(eval.breakdown.combined_score_percent.is_finite());
        if mode != PracticeMode::MoraPurity {
            let pitch = eval
                .pitch_analysis
                .as_ref()
                .expect("pitch_analysis should exist in PitchAccent and CombinedShadowing");
            let mora_pitch = pitch
                .mora_pitch
                .as_ref()
                .expect("mora_pitch should be populated when a MoraScorer is present");
            assert_eq!(mora_pitch.morae.len(), 2);
            assert_eq!(mora_pitch.morae[0].kana, "み");
            assert_eq!(mora_pitch.morae[1].kana, "ず");
        }
    }
    Ok(())
}

#[test]
fn dashboard_messages_update_snapshot_filters_and_handle_errors_safely() {
    let mut app = KotodamaApp::default();
    app.settings.daily_goal = DailyGoal::Minutes(15);
    app.dashboard_state.is_loading = true;
    app.dashboard_state.selected_kana = Some("ぬ".to_string());

    let snapshot = DashboardSnapshot {
        streak: DailyStreak {
            current_streak_days: 4,
            longest_streak_days: 7,
            total_sessions: 12,
            cards_practiced_today: 5,
            minutes_practiced_today: 8,
            lessons_completed_today: 1,
            last_practice_date: Some(
                NaiveDate::from_ymd_opt(2026, 11, 27).unwrap_or(NaiveDate::MIN),
            ),
            daily_goal: DailyGoal::Cards(10),
        },
        total_reviews: 12,
        overall_mora_accuracy_percent: Some(88.5),
        overall_pitch_error_percent: Some(14.0),
        tracked_kana_count: 1,
        daily_series: Vec::new(),
        kana_stats: vec![KanaStats::new("つ")],
        card_pitch_summaries: Vec::new(),
        pitch_error_logs: Vec::new(),
        skill_profile: Default::default(),
    };

    let _ = app.update(Message::DashboardLoaded(Ok(snapshot)));
    assert!(!app.dashboard_state.is_loading);
    assert!(app.dashboard_state.has_loaded);
    assert_eq!(app.streak.current_streak_days, 4);
    assert_eq!(app.streak.daily_goal, DailyGoal::Minutes(15));
    assert_eq!(
        app.dashboard_state.snapshot.streak.daily_goal,
        DailyGoal::Minutes(15)
    );
    assert_eq!(app.dashboard_state.selected_kana, None);

    let _ = app.update(Message::DashboardSelectTimeRange(DashboardTimeRange::Last7Days));
    let _ = app.update(Message::DashboardSelectKanaSort(KanaSortOrder::MostPracticed));
    let _ = app.update(Message::DashboardKanaFilterChanged("つ".to_string()));
    let _ = app.update(Message::DashboardSelectKana(Some("つ".to_string())));

    assert_eq!(app.dashboard_state.time_range, DashboardTimeRange::Last7Days);
    assert_eq!(app.dashboard_state.kana_sort, KanaSortOrder::MostPracticed);
    assert_eq!(app.dashboard_state.kana_filter, "つ");
    assert_eq!(app.dashboard_state.selected_kana.as_deref(), Some("つ"));

    app.dashboard_state.is_loading = true;
    let _ = app.update(Message::DashboardLoaded(Err("Database locked".to_string())));
    assert!(!app.dashboard_state.is_loading);
    assert_eq!(app.toasts.len(), 1);
    assert_eq!(app.toasts[0].severity, ErrorSeverity::Error);
}

#[test]
fn first_run_opens_setup_modal_and_clean_import_closes_it_while_persisting_sqlite() -> anyhow::Result<()> {
    let (dir, settings_path, deck_path) = temp_config_paths("sqlite_restart");
    let db_path = dir.join("kotodama.db");

    {
        let mut app = KotodamaApp::with_storage_paths(
            settings_path.clone(),
            deck_path.clone(),
            db_path.clone(),
        );
        assert!(app.show_setup_modal);
        assert_eq!(app.active_tab, NavTab::Dashboard);

        let mapping = FieldMapping {
            word_field: "Expression".to_string(),
            kana_field: "Reading".to_string(),
            sentence_field: Some("Sentence".to_string()),
            sentence_kana_field: None,
            word_audio_field: "WordAudio".to_string(),
            sentence_audio_field: None,
        };
        let config = DeckConfig {
            deck_name: "Core 2k".to_string(),
            source: DeckSource::LocalCollection {
                collection_path: PathBuf::from("/tmp/collection.anki2"),
                media_dir: PathBuf::from("/tmp/collection.media"),
            },
            field_mapping: mapping,
            last_synced_at: Some(Utc::now()),
            flagged_audio_count: 0,
        };
        let cards = vec![
            sample_practice_card(101, "水", "みず"),
            sample_practice_card(102, "靴", "くつ"),
        ];
        let report = DeckAudioReport {
            total_cards: 2,
            total_clips_checked: 2,
            ..DeckAudioReport::default()
        };

        let mut db = KotodamaDb::open(&db_path)?;
        let sync_report = db.sync_imported_deck(&config, &cards, &report)?;
        let _ = app.update(Message::DeckImportCompleted(Ok((config, cards, sync_report))));
        assert!(!app.show_setup_modal);
        assert_eq!(app.loaded_cards.len(), 2);
        assert!(app.last_deck_sync_status.is_some());
    }

    let restarted = KotodamaApp::with_storage_paths(settings_path, deck_path, db_path);
    assert!(!restarted.show_setup_modal);
    assert_eq!(restarted.active_tab, NavTab::Dashboard);
    assert_eq!(
        restarted
            .deck_workspace
            .active_deck
            .as_ref()
            .map(|d| d.deck_name.as_str()),
        Some("Core 2k")
    );
    assert_eq!(restarted.loaded_cards.len(), 2);
    assert_eq!(restarted.active_practice_cards().len(), 2);

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn deck_sync_completion_updates_cards_and_preserves_exclusions() -> anyhow::Result<()> {
    let (dir, settings_path, deck_path) = temp_config_paths("deck_sync_ui");
    let db_path = dir.join("kotodama.db");
    let mut app = KotodamaApp::with_storage_paths(settings_path, deck_path, db_path);

    let config = DeckConfig {
        deck_name: "Core 2k".to_string(),
        source: DeckSource::AnkiConnect {
            endpoint_url: "http://127.0.0.1:8765".to_string(),
            media_dir: None,
        },
        field_mapping: FieldMapping {
            word_field: "Expression".to_string(),
            kana_field: "Reading".to_string(),
            sentence_field: None,
            sentence_kana_field: None,
            word_audio_field: "WordAudio".to_string(),
            sentence_audio_field: None,
        },
        last_synced_at: Some(Utc::now()),
        flagged_audio_count: 0,
    };
    let c1 = sample_practice_card(1, "水", "みず");
    let c2 = sample_practice_card(2, "靴", "くつ");
    app.deck_workspace.active_deck = Some(config.clone());
    app.deck_workspace
        .exclude_card("Core 2k", 2, Some(c2.display_label()));
    app.loaded_cards = vec![c1.clone(), c2.clone()];

    let c3 = sample_practice_card(3, "橋", "はし");
    let sync_report = DeckSyncReport {
        deck_name: "Core 2k".to_string(),
        added_cards: 1,
        updated_cards: 0,
        removed_cards: 0,
        total_cards: 3,
        preserved_exclusions: 1,
        preserved_fsrs_states: 1,
        audio_report: DeckAudioReport {
            total_cards: 3,
            total_clips_checked: 3,
            ..DeckAudioReport::default()
        },
    };

    app.is_syncing_deck = true;
    let _ = app.update(Message::DeckSyncCompleted(Ok(DeckSyncOutcome {
        deck_config: config,
        cards: vec![c1, c2, c3],
        sync_report,
        discovered_media: Some(PathBuf::from("/tmp/collection.media")),
    })));
    assert!(!app.is_syncing_deck);
    assert_eq!(app.loaded_cards.len(), 3);
    assert!(app.deck_workspace.is_card_excluded("Core 2k", 2));
    assert_eq!(app.active_practice_cards().len(), 2);
    assert!(
        app.last_deck_sync_status
            .as_deref()
            .is_some_and(|s| s.contains("+1 new") && s.contains("1 exclusions preserved"))
    );

    app.is_syncing_deck = true;
    let _ = app.update(Message::DeckSyncCompleted(Err("Connection refused".to_string())));
    assert!(!app.is_syncing_deck);
    assert_eq!(app.loaded_cards.len(), 3);
    assert_eq!(app.toasts.len(), 1);
    assert_eq!(app.toasts[0].severity, ErrorSeverity::Error);

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn mic_gain_slider_clamps_resets_and_persists_to_settings() -> anyhow::Result<()> {
    let (dir, settings_path, deck_path) = temp_config_paths("mic_gain_ui");
    let mut app = KotodamaApp::with_config_paths(settings_path.clone(), deck_path);

    let _ = app.update(Message::SetMicInputGain(2.25));
    assert!((app.settings.mic_input_gain - 2.25).abs() < 1e-6);
    assert!((storage::load_settings(&settings_path)?.mic_input_gain - 2.25).abs() < 1e-6);

    let _ = app.update(Message::SetMicInputGain(9.0));
    assert!((app.settings.mic_input_gain - MAX_MIC_INPUT_GAIN).abs() < 1e-6);

    let _ = app.update(Message::SetMicInputGain(0.05));
    assert!((app.settings.mic_input_gain - MIN_MIC_INPUT_GAIN).abs() < 1e-6);

    let _ = app.update(Message::ResetMicInputGain);
    assert!((app.settings.mic_input_gain - DEFAULT_MIC_INPUT_GAIN).abs() < 1e-6);

    let _ = app.update(Message::ToggleAutoSyncOnLaunch(true));
    assert!(storage::load_settings(&settings_path)?.auto_sync_deck_on_launch);

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn local_date_rollover_resets_daily_goal_and_breaks_missed_streak_in_app_and_db() -> anyhow::Result<()> {
    let (dir, settings_path, deck_path) = temp_config_paths("rollover_ui");
    let db_path = dir.join("kotodama.db");
    let day1 = NaiveDate::from_ymd_opt(2026, 11, 24).unwrap_or(NaiveDate::MIN);
    let day2 = NaiveDate::from_ymd_opt(2026, 11, 25).unwrap_or(NaiveDate::MIN);
    let day4 = NaiveDate::from_ymd_opt(2026, 11, 27).unwrap_or(NaiveDate::MIN);

    {
        let db = KotodamaDb::open(&db_path)?;
        db.record_practice_activity(day1, 7, 4, DailyGoal::Cards(10))?;
    }

    let mut app = KotodamaApp::with_storage_paths(settings_path, deck_path, db_path.clone());
    app.streak = DailyStreak {
        current_streak_days: 3,
        longest_streak_days: 5,
        total_sessions: 10,
        cards_practiced_today: 7,
        minutes_practiced_today: 4,
        lessons_completed_today: 0,
        last_practice_date: Some(day1),
        daily_goal: DailyGoal::Cards(10),
    };
    KotodamaDb::open(&db_path)?.save_daily_streak(&app.streak)?;

    app.reconcile_local_date_rollover(day2);
    assert_eq!(app.streak.cards_practiced_today, 0);
    assert_eq!(app.streak.minutes_practiced_today, 0);
    assert_eq!(app.streak.current_streak_days, 3);
    assert_eq!(
        KotodamaDb::open(&db_path)?.load_daily_streak()?.cards_practiced_today,
        0
    );

    app.reconcile_local_date_rollover(day4);
    assert_eq!(app.streak.current_streak_days, 0);
    assert_eq!(app.streak.longest_streak_days, 5);
    assert_eq!(
        KotodamaDb::open(&db_path)?.load_daily_streak()?.current_streak_days,
        0
    );

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn phoneme_model_download_lifecycle_handles_progress_cancel_offline_and_pitch_only_mode()
-> anyhow::Result<()> {
    let (dir, settings_path, deck_path) = temp_config_paths("phoneme_ui");
    let db_path = dir.join("kotodama.db");
    let models_dir = dir.join("models");
    let mut app = KotodamaApp::boot_from_paths_with_models(
        Some(settings_path),
        Some(deck_path),
        Some(db_path),
        Some(models_dir),
    );
    assert_eq!(app.phoneme_model_status, PhonemeModelStatus::NotDownloaded);

    let handle = Arc::new(ModelDownloadHandle::new());
    app.phoneme_download_handle = Some(handle.clone());
    app.phoneme_model_status = PhonemeModelStatus::Downloading(handle.snapshot());

    let _ = app.update(Message::PhonemeModelDownloadTick);
    assert!(app.phoneme_model_status.is_downloading());

    let _ = app.update(Message::CancelPhonemeModelDownload);
    assert!(handle.is_cancelled());
    assert_eq!(app.phoneme_model_status, PhonemeModelStatus::NotDownloaded);
    assert!(app.toasts.is_empty());

    let _ = app.update(Message::PhonemeModelDownloadFinished(Err((
        "Hugging Face unreachable".to_string(),
        true,
    ))));
    assert!(matches!(
        app.phoneme_model_status,
        PhonemeModelStatus::Error {
            is_offline: true,
            ..
        }
    ));
    assert_eq!(app.toasts.len(), 1);
    assert_eq!(app.toasts[0].severity, ErrorSeverity::Warning);

    let card = sample_practice_card(3, "水", "みず");
    let thresholds = ScoreThresholds::default();

    // PitchAccent remains functional offline without the phoneme model.
    let pitch_only = evaluate_practice_take(PracticeEvaluationInput {
        card: &card,
        mode: PracticeMode::PitchAccent,
        target_clip: PracticeTargetClip::Word,
        scored_audio: make_tone(200.0),
        reference_audio: Some(make_tone(180.0)),
        reference_path: None,
        thresholds: &thresholds,
        duration_ms: 500,
        mora_scorer: None,
        reference_realization: None,
    })?;
    assert!(
        pitch_only
            .pitch_analysis
            .as_ref()
            .is_some_and(|p| p.mora_pitch.is_none())
    );

    // MoraPurity surfaces an actionable error when the phoneme model is unavailable.
    assert!(
        evaluate_practice_take(PracticeEvaluationInput {
            card: &card,
            mode: PracticeMode::MoraPurity,
            target_clip: PracticeTargetClip::Word,
            scored_audio: make_tone(200.0),
            reference_audio: None,
            reference_path: None,
            thresholds: &thresholds,
            duration_ms: 500,
            mora_scorer: None,
            reference_realization: None,
        })
        .is_err()
    );

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn ankiconnect_media_dir_persists_across_restart_and_resolves_audio() -> anyhow::Result<()> {
    let (dir, settings_path, deck_path) = temp_config_paths("ankiconnect_media_persist");
    let db_path = dir.join("kotodama.db");
    let media_dir = dir.join("collection.media");
    fs::create_dir_all(&media_dir)?;
    fs::write(media_dir.join("word_1.mp3"), b"stub-audio")?;

    {
        let mut db = KotodamaDb::open(&db_path)?;
        let config = DeckConfig {
            deck_name: "Core 2k".to_string(),
            source: DeckSource::AnkiConnect {
                endpoint_url: "http://127.0.0.1:8765".to_string(),
                media_dir: Some(media_dir.clone()),
            },
            field_mapping: FieldMapping {
                word_field: "Expression".to_string(),
                kana_field: "Reading".to_string(),
                sentence_field: Some("Sentence".to_string()),
                sentence_kana_field: None,
                word_audio_field: "WordAudio".to_string(),
                sentence_audio_field: Some("SentenceAudio".to_string()),
            },
            last_synced_at: Some(Utc::now()),
            flagged_audio_count: 0,
        };
        let cards = vec![sample_practice_card(1, "水", "みず")];
        let report = DeckAudioReport {
            total_cards: 1,
            total_clips_checked: 1,
            ..DeckAudioReport::default()
        };
        let _ = db.sync_imported_deck(&config, &cards, &report)?;
    }

    let restarted = KotodamaApp::with_storage_paths(settings_path, deck_path, db_path);
    assert_eq!(restarted.resolve_active_media_dir(), Some(media_dir.clone()));
    assert_eq!(
        restarted.setup_state.effective_media_dir(),
        Some(media_dir.clone())
    );

    let card = sample_practice_card(1, "水", "みず");
    let resolved = restarted.resolve_practice_card_audio_path(&card, PracticeTargetClip::Word)?;
    assert_eq!(resolved, media_dir.join("word_1.mp3"));

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn evaluate_practice_take_scores_sentence_kana_when_sentence_clip_selected() -> anyhow::Result<()> {
    struct SentenceCtcBackend;
    impl PhonemeCtcBackend for SentenceCtcBackend {
        fn name(&self) -> &'static str {
            "sentence-ctc-backend"
        }

        fn infer_logits(&self, _mono_16khz: &[f32]) -> anyhow::Result<CtcLogitsMatrix> {
            let vocab = vec![
                "PAD".to_string(),
                "m".to_string(),
                "i".to_string(),
                "z".to_string(),
                "u".to_string(),
                "o".to_string(),
                "n".to_string(),
            ];
            // Target sentence kana: みずをのむ -> m i z u o n o m u
            let seq = [0_usize, 1, 2, 0, 3, 4, 0, 5, 0, 6, 5, 0, 1, 4, 0];
            let mut logits = vec![-6.0_f32; seq.len() * vocab.len()];
            for (t, &tok) in seq.iter().enumerate() {
                logits[t * vocab.len() + tok] = 6.0;
            }
            CtcLogitsMatrix::new(seq.len(), vocab.len(), logits, vocab, 0)
        }
    }

    let mut card = sample_practice_card(5, "水", "みず");
    card.sentence = Some("水を飲む".to_string());
    card.sentence_kana = Some("みずをのむ".to_string());

    let scorer = PhonemeCtcMoraScorer::new(SentenceCtcBackend);
    let thresholds = ScoreThresholds::default();

    for mode in [PracticeMode::MoraPurity, PracticeMode::CombinedShadowing] {
        let eval = evaluate_practice_take(PracticeEvaluationInput {
            card: &card,
            mode,
            target_clip: PracticeTargetClip::Sentence,
            scored_audio: make_tone(205.0),
            reference_audio: Some(make_tone(185.0)),
            reference_path: None,
            thresholds: &thresholds,
            duration_ms: 600,
            mora_scorer: Some(&scorer),
            reference_realization: None,
        })?;
        let mora_eval = eval
            .mora_evaluation
            .expect("mora evaluation should exist for sentence clip");
        let scored_morae: String = mora_eval
            .attempts
            .iter()
            .map(|a| a.expected_kana.as_str())
            .collect();
        assert_eq!(scored_morae, "みずおのむ");
        assert_eq!(mora_eval.attempts.len(), 5);
    }

    // When sentence_kana is missing and sentence has unannotated kanji, HuBERT CTC derives the full
    // sentence morae from reference audio instead of falling back to word_kana or blocking.
    card.sentence_kana = None;
    let derived_mora = evaluate_practice_take(PracticeEvaluationInput {
        card: &card,
        mode: PracticeMode::MoraPurity,
        target_clip: PracticeTargetClip::Sentence,
        scored_audio: make_tone(205.0),
        reference_audio: Some(make_tone(185.0)),
        reference_path: None,
        thresholds: &thresholds,
        duration_ms: 600,
        mora_scorer: Some(&scorer),
        reference_realization: None,
    })?;
    let derived_mora_eval = derived_mora
        .mora_evaluation
        .expect("CTC-derived sentence mora evaluation should succeed");
    assert_eq!(derived_mora_eval.attempts.len(), 5);
    let derived_morae: String = derived_mora_eval
        .attempts
        .iter()
        .map(|a| a.expected_kana.as_str())
        .collect();
    assert_eq!(derived_morae, "みずおのむ");

    let pitch_only = evaluate_practice_take(PracticeEvaluationInput {
        card: &card,
        mode: PracticeMode::PitchAccent,
        target_clip: PracticeTargetClip::Sentence,
        scored_audio: make_tone(205.0),
        reference_audio: Some(make_tone(185.0)),
        reference_path: None,
        thresholds: &thresholds,
        duration_ms: 600,
        mora_scorer: Some(&scorer),
        reference_realization: None,
    })?;
    assert!(pitch_only.pitch_analysis.is_some());

    // When neither canonical sentence text/kana nor reference sentence audio is available in
    // MoraPurity, an actionable error is returned instead of silently grading against word_kana.
    card.sentence = None;
    let missing_ref = evaluate_practice_take(PracticeEvaluationInput {
        card: &card,
        mode: PracticeMode::MoraPurity,
        target_clip: PracticeTargetClip::Sentence,
        scored_audio: make_tone(205.0),
        reference_audio: None,
        reference_path: None,
        thresholds: &thresholds,
        duration_ms: 600,
        mora_scorer: Some(&scorer),
        reference_realization: None,
    });
    assert!(missing_ref.is_err());

    Ok(())
}

#[test]
fn sentence_audio_with_unannotated_kanji_derives_full_sentence_morae_and_pitch_transitions()
-> anyhow::Result<()> {
    struct DualClipCtcBackend;
    impl PhonemeCtcBackend for DualClipCtcBackend {
        fn name(&self) -> &'static str {
            "dual-clip-ctc-backend"
        }

        fn infer_logits(&self, mono_16khz: &[f32]) -> anyhow::Result<CtcLogitsMatrix> {
            let vocab = vec![
                "PAD", "a", "i", "u", "e", "o", "w", "t", "sh", "n", "h", "N", "g", "b", "ky",
                "m", "s", "U",
            ]
            .into_iter()
            .map(str::to_string)
            .collect::<Vec<_>>();
            let idx = |tok: &str| {
                vocab
                    .iter()
                    .position(|v| v == tok)
                    .expect("token should exist")
            };

            // Sentence audio (> 1.2s at 16kHz with padding) vs Word audio (0.5s + padding).
            let seq: Vec<&str> = if mono_16khz.len() > 20_000 {
                // 私は日本語を勉強しています -> w a t a sh i w a n i h o N g o o b e N ky o o sh i t e i m a s U
                vec![
                    "PAD", "w", "a", "PAD", "t", "a", "PAD", "sh", "i", "PAD", "w", "a", "PAD",
                    "n", "i", "PAD", "h", "o", "PAD", "N", "PAD", "g", "o", "PAD", "o", "PAD",
                    "b", "e", "PAD", "N", "PAD", "ky", "o", "PAD", "o", "PAD", "sh", "i", "PAD",
                    "t", "e", "PAD", "i", "PAD", "m", "a", "PAD", "s", "U", "PAD",
                ]
            } else {
                // 日本語 -> n i h o N g o
                vec![
                    "PAD", "n", "i", "PAD", "h", "o", "PAD", "N", "PAD", "g", "o", "PAD",
                ]
            };

            let mut logits = vec![-6.0_f32; seq.len() * vocab.len()];
            for (t, tok) in seq.iter().enumerate() {
                logits[t * vocab.len() + idx(tok)] = 6.0;
            }
            CtcLogitsMatrix::new(seq.len(), vocab.len(), logits, vocab, 0)
        }
    }

    fn make_contour_audio(duration_ms: usize, f_start: f32, f_mid: f32, f_end: f32) -> DecodedAudio {
        let rate = 16_000_u32;
        let len = (rate as usize * duration_ms) / 1000;
        let mut samples = Vec::with_capacity(len);
        let mut phase = 0.0_f32;
        for i in 0..len {
            let ratio = i as f32 / len.max(1) as f32;
            let freq = if ratio < 0.4 {
                f_start
            } else if ratio < 0.75 {
                f_mid
            } else {
                f_end
            };
            phase += std::f32::consts::TAU * freq / rate as f32;
            samples.push(phase.sin() * 0.4);
        }
        DecodedAudio {
            samples,
            sample_rate: rate,
            channels: 1,
        }
    }

    let mut card = sample_practice_card(42, "日本語", "にほんご");
    card.sentence = Some("私は日本語を勉強しています。".to_string());
    card.sentence_kana = None;

    let ref_sentence = make_contour_audio(1600, 155.0, 220.0, 135.0);
    let user_sentence = make_contour_audio(1600, 150.0, 215.0, 130.0);
    let ref_word = make_contour_audio(600, 160.0, 210.0, 150.0);
    let user_word = make_contour_audio(600, 155.0, 205.0, 145.0);

    let scorer = PhonemeCtcMoraScorer::new(DualClipCtcBackend);
    let thresholds = ScoreThresholds::default();

    for mode in [
        PracticeMode::MoraPurity,
        PracticeMode::PitchAccent,
        PracticeMode::CombinedShadowing,
    ] {
        let eval = evaluate_practice_take(PracticeEvaluationInput {
            card: &card,
            mode,
            target_clip: PracticeTargetClip::Sentence,
            scored_audio: user_sentence.clone(),
            reference_audio: Some(ref_sentence.clone()),
            reference_path: None,
            thresholds: &thresholds,
            duration_ms: 1600,
            mora_scorer: Some(&scorer),
            reference_realization: None,
        })?;

        if mode != PracticeMode::PitchAccent {
            let mora_eval = eval
                .mora_evaluation
                .as_ref()
                .expect("mora evaluation should exist");
            let expected_seq: String = mora_eval
                .attempts
                .iter()
                .map(|a| a.expected_kana.as_str())
                .collect();
            assert_eq!(expected_seq, "わたしわにほんごおべんきょおしています");
            assert_eq!(mora_eval.attempts.len(), 18);
            assert!((mora_eval.mora_accuracy_percent - 100.0).abs() < 1e-4);
        }

        if mode != PracticeMode::MoraPurity {
            let pitch = eval
                .pitch_analysis
                .as_ref()
                .expect("pitch analysis should exist");
            let mora_pitch = pitch
                .mora_pitch
                .as_ref()
                .expect("sentence mode should restore mora-aligned pitch transitions");
            assert_eq!(mora_pitch.morae.len(), 18);
            assert_eq!(mora_pitch.morae[0].kana, "わ");
            assert_eq!(mora_pitch.morae[17].kana, "す");
        }
    }

    // Word Audio continues to populate mora-aligned pitch transitions for word morae in both modes.
    for mode in [PracticeMode::PitchAccent, PracticeMode::CombinedShadowing] {
        let word_eval = evaluate_practice_take(PracticeEvaluationInput {
            card: &card,
            mode,
            target_clip: PracticeTargetClip::Word,
            scored_audio: user_word.clone(),
            reference_audio: Some(ref_word.clone()),
            reference_path: None,
            thresholds: &thresholds,
            duration_ms: 600,
            mora_scorer: Some(&scorer),
            reference_realization: None,
        })?;
        let mora_pitch = word_eval
            .pitch_analysis
            .as_ref()
            .and_then(|p| p.mora_pitch.as_ref())
            .expect("word mode should populate mora-aligned pitch transitions");
        let pitch_morae: String = mora_pitch.morae.iter().map(|m| m.kana.as_str()).collect();
        assert_eq!(pitch_morae, "にほんご");
    }

    // UI panels render cleanly for DeriveFromReferenceAudio both before and after evaluation.
    let shadowing_eval = evaluate_practice_take(PracticeEvaluationInput {
        card: &card,
        mode: PracticeMode::CombinedShadowing,
        target_clip: PracticeTargetClip::Sentence,
        scored_audio: user_sentence,
        reference_audio: Some(ref_sentence),
        reference_path: None,
        thresholds: &thresholds,
        duration_ms: 1600,
        mora_scorer: Some(&scorer),
        reference_realization: None,
    })?;
    let mut app = KotodamaApp::default();
    let _ = app.update(Message::CloseSetupModal);
    let _ = app.update(Message::SelectTab(NavTab::Practice));
    let plan = DailyLessonPlan {
        date: NaiveDate::from_ymd_opt(2026, 12, 9).expect("valid date"),
        focus_skill: SkillKey::RhythmDurationAccuracy,
        focus_label: "Sentence Shadowing".to_string(),
        perception_unlocked: true,
        sentence_length_ceiling: 18,
        blocks: vec![LessonBlock {
            kind: LessonBlockKind::SentenceShadowing,
            title: "Sentence Shadowing".to_string(),
            subtitle: "Shadow sentences".to_string(),
            grading_state: LessonGradingState::Graded,
            micro_lesson_id: None,
            items: vec![LessonItem {
                card: card.clone(),
                target_clip: PracticeTargetClip::Sentence,
                target_skill: SkillKey::RhythmDurationAccuracy,
                perception: None,
                teaching: None,
                audio_slice_ms: None,
                phrase_slice: None,
            }],
        }],
    };
    app.practice_state.begin_daily_lesson(&plan, false);
    for pref in [
        kotodama_core::models::ThemePreference::Light,
        kotodama_core::models::ThemePreference::Dark,
    ] {
        app.settings.theme_preference = pref;
        let _before = app.view();
    }
    let _ = app.update(Message::PracticeTakeEvaluated {
        take_generation: app.practice_state.take_generation,
        result: Ok(shadowing_eval),
    });
    assert_eq!(
        app.practice_state
            .active_step()
            .and_then(LessonStep::speaking)
            .and_then(|s| s.selected_mora_index),
        Some(0)
    );
    let _after = app.view();

    Ok(())
}

#[test]
fn about_modal_opens_copies_link_and_closes() {
    let mut app = KotodamaApp::default();
    let _ = app.update(Message::CloseSetupModal);
    assert!(!app.show_about_modal);
    assert!(!app.about_link_copied);

    let _ = app.update(Message::OpenAboutModal);
    assert!(app.show_about_modal);

    let _ = app.update(Message::CopyReleasesUrl);
    assert!(app.about_link_copied);

    {
        let _view_with_about = app.view();
    }

    let joined_credits = crate::ui::modals::ABOUT_ACKNOWLEDGEMENTS.join("\n");
    assert!(joined_credits.contains("Iced"));
    assert!(joined_credits.contains("jpreprocess"));
    assert!(joined_credits.contains("NAIST-JDIC"));
    assert!(joined_credits.contains("ONNX Runtime"));
    assert!(joined_credits.contains("rinna/japanese-hubert-base"));
    assert!(joined_credits.contains("prj-beatrice"));
    assert!(joined_credits.contains("THIRD_PARTY_NOTICES.md"));

    let _ = app.update(Message::CloseAboutModal);
    assert!(!app.show_about_modal);
    assert!(!app.about_link_copied);
}

#[test]
fn progress_reset_requires_verification_and_clears_progress_while_keeping_deck() -> anyhow::Result<()> {
    let (dir, settings_path, deck_path) = temp_config_paths("progress_reset_ui");
    let db_path = dir.join("kotodama.db");

    {
        let mut db = KotodamaDb::open(&db_path)?;
        let config = DeckConfig {
            deck_name: "Core 2k".to_string(),
            source: DeckSource::AnkiConnect {
                endpoint_url: "http://127.0.0.1:8765".to_string(),
                media_dir: Some(dir.join("collection.media")),
            },
            field_mapping: FieldMapping {
                word_field: "Expression".to_string(),
                kana_field: "Reading".to_string(),
                sentence_field: None,
                sentence_kana_field: None,
                word_audio_field: "WordAudio".to_string(),
                sentence_audio_field: None,
            },
            last_synced_at: Some(Utc::now()),
            flagged_audio_count: 0,
        };
        let card = sample_practice_card(7, "水", "みず");
        let report = DeckAudioReport {
            total_cards: 1,
            total_clips_checked: 1,
            ..DeckAudioReport::default()
        };
        let _ = db.sync_imported_deck(&config, std::slice::from_ref(&card), &report)?;

        let scheduler = FsrsScheduler::default_scheduler()?;
        let breakdown = kotodama_core::scoring::practice::combine_practice_score(
            PracticeMode::PitchAccent,
            None,
            Some(12.0),
            &ScoreThresholds::default(),
        )?;
        let _ = scheduler.record_review_with_streak_minutes(
            &mut db,
            &card,
            &breakdown,
            &[],
            &ScoreThresholds::default(),
            Some(FsrsRating::Good),
            Some(0.6),
            1500,
            1,
            DailyGoal::Cards(10),
            Utc::now(),
        )?;
    }

    let mut app = KotodamaApp::with_storage_paths(settings_path, deck_path, db_path.clone());
    assert_eq!(app.streak.total_sessions, 1);

    let _ = app.update(Message::OpenResetProgressModal);
    assert!(app.show_reset_progress_modal);

    // Wrong verification phrase should be ignored.
    let _ = app.update(Message::ResetConfirmInputChanged("clear".to_string()));
    let _ = app.update(Message::ConfirmResetProgress);
    assert!(app.show_reset_progress_modal);
    assert!(!app.is_resetting_progress);
    assert_eq!(KotodamaDb::open(&db_path)?.list_review_logs(None)?.len(), 1);

    // Verified phrase allows reset and clears DB + UI progress while preserving deck.
    let _ = app.update(Message::ResetConfirmInputChanged("RESET".to_string()));
    {
        let _rendered_modal = app.view();
    }
    let fresh_streak = KotodamaDb::open(&db_path)?.reset_all_progress(app.settings.daily_goal)?;
    let _ = app.update(Message::ResetProgressCompleted(Ok(fresh_streak)));

    assert!(!app.show_reset_progress_modal);
    assert!(app.reset_confirm_input.is_empty());
    assert_eq!(app.streak.total_sessions, 0);
    assert_eq!(app.streak.current_streak_days, 0);
    assert_eq!(app.dashboard_state.snapshot.total_reviews, 0);
    assert!(app.last_reset_status.is_some());
    assert!(app.deck_workspace.active_deck.is_some());
    assert_eq!(app.loaded_cards.len(), 1);
    assert!(app.loaded_cards[0].last_pitch_error_percent.is_none());

    let db = KotodamaDb::open(&db_path)?;
    assert!(db.list_review_logs(None)?.is_empty());
    assert!(db.get_fsrs_state(7)?.is_none());
    assert_eq!(db.load_imported_cards("Core 2k")?.len(), 1);

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn lan_sync_settings_card_and_pairing_modal_render_across_light_and_dark_themes() -> anyhow::Result<()> {
    use std::net::{IpAddr, Ipv4Addr};
    use crate::sync::{LanSyncServerConfig, LanSyncServerHandle};

    let (dir, settings_path, deck_path) = temp_config_paths("lan_sync_ui_render");
    let db_path = dir.join("kotodama.db");

    {
        let mut db = KotodamaDb::open(&db_path)?;
        db.upsert_paired_device(
            "android-pixel-8",
            "Pixel 8",
            &kotodama_core::sync::auth::hash_token("tok-1"),
            Utc::now(),
        )?;
    }

    let mut app = KotodamaApp::with_storage_paths(settings_path, deck_path, db_path.clone());
    assert_eq!(app.paired_devices.len(), 1);
    let _ = app.update(Message::CloseSetupModal);
    let _ = app.update(Message::SelectTab(NavTab::Settings));

    let rt = tokio::runtime::Runtime::new()?;
    let handle = rt.block_on(LanSyncServerHandle::start(LanSyncServerConfig {
        db_path,
        media_dir: None,
        bind_ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
        preferred_port: 0,
        host_name: "UI Test Host".to_string(),
        enable_mdns: false,
        pairing_ttl_secs: 120,
    }))?;

    app.settings.lan_sync_enabled = true;
    let _ = app.update(Message::LanSyncServerStarted(Ok(Arc::new(handle))));
    let _ = app.update(Message::OpenPairingModal);
    assert!(app.show_pairing_modal);
    assert!(app.pairing_qr_data.is_some());
    assert!(app.pairing_payload.is_some());

    for pref in [ThemePreference::Light, ThemePreference::Dark] {
        app.settings.theme_preference = pref;
        let _rendered = app.view();
    }

    let _ = app.update(Message::ToggleLanSync(false));
    assert!(!app.settings.lan_sync_enabled);
    assert!(!app.show_pairing_modal);
    assert!(app.lan_sync_handle.is_none());

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn lan_sync_pairing_modal_regeneration_copy_and_device_revocation_update_state() -> anyhow::Result<()> {
    use std::net::{IpAddr, Ipv4Addr};
    use crate::sync::{LanSyncServerConfig, LanSyncServerHandle};

    let (dir, settings_path, deck_path) = temp_config_paths("lan_sync_ui_actions");
    let db_path = dir.join("kotodama.db");
    {
        let mut db = KotodamaDb::open(&db_path)?;
        db.upsert_paired_device(
            "dev-revoke-1",
            "Tablet",
            &kotodama_core::sync::auth::hash_token("tok-r"),
            Utc::now(),
        )?;
    }

    let mut app = KotodamaApp::with_storage_paths(settings_path, deck_path, db_path.clone());
    let rt = tokio::runtime::Runtime::new()?;
    let handle = rt.block_on(LanSyncServerHandle::start(LanSyncServerConfig {
        db_path: db_path.clone(),
        media_dir: None,
        bind_ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
        preferred_port: 0,
        host_name: "Action Host".to_string(),
        enable_mdns: false,
        pairing_ttl_secs: 120,
    }))?;

    app.settings.lan_sync_enabled = true;
    let _ = app.update(Message::LanSyncServerStarted(Ok(Arc::new(handle))));
    let _ = app.update(Message::OpenPairingModal);
    let first_token = app
        .pairing_payload
        .as_ref()
        .map(|p| p.token.clone())
        .expect("pairing payload should exist");

    let _ = app.update(Message::RegeneratePairingToken);
    let second_token = app
        .pairing_payload
        .as_ref()
        .map(|p| p.token.clone())
        .expect("regenerated payload should exist");
    assert_ne!(first_token, second_token);

    let _ = app.update(Message::CopyPairingPayload);
    assert!(app.pairing_code_copied);

    let _ = app.update(Message::ClosePairingModal);
    assert!(!app.show_pairing_modal);
    assert!(app.pairing_payload.is_none());

    {
        let mut db = KotodamaDb::open(&db_path)?;
        assert!(db.revoke_paired_device("dev-revoke-1", Utc::now())?);
        let remaining = db.list_paired_devices()?;
        let _ = app.update(Message::PairedDevicesLoaded(Ok(remaining)));
    }
    assert!(app.paired_devices.is_empty());

    let _ = app.update(Message::ToggleLanSync(false));
    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn canonical_auto_exclusion_survives_sync_outcome_and_restore_clears_reason() -> anyhow::Result<()> {
    let (dir, settings_path, deck_path) = temp_config_paths("canonical_auto_exclusion_ui");
    let db_path = dir.join("kotodama.db");
    let mut app = KotodamaApp::with_storage_paths(settings_path, deck_path, db_path.clone());

    let cfg = DeckConfig {
        deck_name: "Core 2k".to_string(),
        source: DeckSource::LocalCollection {
            collection_path: dir.join("collection.anki2"),
            media_dir: dir.join("collection.media"),
        },
        field_mapping: FieldMapping {
            word_field: "Expression".to_string(),
            kana_field: "Reading".to_string(),
            sentence_field: None,
            sentence_kana_field: None,
            word_audio_field: "WordAudio".to_string(),
            sentence_audio_field: None,
        },
        last_synced_at: Some(Utc::now()),
        flagged_audio_count: 1,
    };
    let card = AnkiCard {
        card_id: 901,
        note_id: 1901,
        deck_name: "Core 2k".to_string(),
        word: "飴".to_string(),
        kana: "あめ".to_string(),
        sentence: None,
        sentence_kana: None,
        word_audio: "ame.wav".to_string(),
        word_audio_sha256: Some("abc".to_string()),
        sentence_audio: None,
        sentence_audio_sha256: None,
        anki_queue: AnkiCard::LEARNED_QUEUE,
        audio_issues: vec![AudioQualityIssue::CanonicalPitchMismatch {
            expected_pattern: "LH".to_string(),
            observed_pattern: "HL".to_string(),
            detail: "Dropped early".to_string(),
        }],
        last_pitch_error_percent: None,
        phonetic_profile: None,
    };

    let audio_report = DeckAudioReport {
        total_cards: 1,
        total_clips_checked: 1,
        flagged_cards: 1,
        canonical_pitch_mismatches: 1,
        verified_clips: 1,
        auto_excluded_cards: 1,
        ..DeckAudioReport::default()
    };
    {
        let mut db = KotodamaDb::open(&db_path)?;
        let _ = db.sync_imported_deck(&cfg, std::slice::from_ref(&card), &audio_report)?;
        let added = db.apply_canonical_auto_exclusions(
            "Core 2k",
            &[(901, "飴 (あめ)".to_string(), "Pitch accent mismatch".to_string())],
            &std::collections::HashSet::new(),
        )?;
        assert_eq!(added, 1);
    }

    let sync_report = DeckSyncReport {
        deck_name: "Core 2k".to_string(),
        added_cards: 1,
        updated_cards: 0,
        removed_cards: 0,
        total_cards: 1,
        preserved_exclusions: 0,
        preserved_fsrs_states: 0,
        audio_report,
    };
    let _ = app.update(Message::DeckImportCompleted(Ok((cfg, vec![card], sync_report))));

    let entries = app.deck_workspace.excluded_entries_with_reasons_for_deck("Core 2k");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].0, 901);
    assert_eq!(entries[0].2.as_deref(), Some("Pitch accent mismatch"));

    let _ = app.update(Message::RestoreCard {
        deck_name: "Core 2k".to_string(),
        card_id: 901,
    });
    assert!(app.deck_workspace.excluded_entries_with_reasons_for_deck("Core 2k").is_empty());

    let _ = fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn staged_import_sync_and_background_verification_progress_render_cleanly() {
    use crate::ui::messages::BackgroundVerificationOutcome;
    use kotodama_core::models::ImportProgress;

    let mut app = KotodamaApp {
        show_setup_modal: true,
        ..KotodamaApp::default()
    };
    app.setup_state.is_busy = true;
    let _ = app.update(Message::DeckImportProgress(ImportProgress {
        stage_label: "Validating audio files".to_string(),
        completed: 12,
        total: 40,
    }));
    assert_eq!(
        app.setup_state
            .import_progress
            .as_ref()
            .map(|p| (p.completed, p.total)),
        Some((12, 40))
    );

    for pref in [ThemePreference::Light, ThemePreference::Dark] {
        app.settings.theme_preference = pref;
        let _rendered = app.view();
    }

    app.show_setup_modal = false;
    app.active_tab = NavTab::Settings;
    app.is_syncing_deck = true;
    let _ = app.update(Message::DeckSyncProgress(ImportProgress {
        stage_label: "Saving deck to database".to_string(),
        completed: 1,
        total: 1,
    }));
    assert_eq!(
        app.sync_progress.as_ref().map(|p| (p.completed, p.total)),
        Some((1, 1))
    );

    let _ = app.update(Message::BackgroundVerificationProgress(ImportProgress {
        stage_label: "Verifying audio".to_string(),
        completed: 5,
        total: 20,
    }));
    assert_eq!(
        app.bg_verification_progress
            .as_ref()
            .map(|p| (p.completed, p.total)),
        Some((5, 20))
    );

    for pref in [ThemePreference::Light, ThemePreference::Dark] {
        app.settings.theme_preference = pref;
        let _rendered = app.view();
    }

    let _ = app.update(Message::BackgroundVerificationCompleted(Ok(
        BackgroundVerificationOutcome {
            deck_name: "Core 2k".to_string(),
            verified_clips: 20,
            auto_excluded_cards: 0,
        },
    )));
    assert!(app.bg_verification_progress.is_none());
}

#[test]
fn factory_reset_modal_toggles_model_deletion_and_keeps_reset_progress_independent() {
    let mut app = KotodamaApp {
        active_tab: NavTab::Settings,
        ..KotodamaApp::default()
    };

    let _ = app.update(Message::OpenResetProgressModal);
    assert!(app.show_reset_progress_modal);
    assert!(!app.show_factory_reset_modal);
    let _ = app.update(Message::CloseResetProgressModal);
    assert!(!app.show_reset_progress_modal);

    let _ = app.update(Message::OpenFactoryResetModal);
    assert!(app.show_factory_reset_modal);
    assert!(!app.show_reset_progress_modal);
    assert!(!app.factory_reset_delete_models);

    let _ = app.update(Message::ToggleFactoryResetDeleteModels(true));
    assert!(app.factory_reset_delete_models);

    for pref in [ThemePreference::Light, ThemePreference::Dark] {
        app.settings.theme_preference = pref;
        let _rendered = app.view();
    }

    let _ = app.update(Message::CloseFactoryResetModal);
    assert!(!app.show_factory_reset_modal);
    assert!(!app.factory_reset_delete_models);
}

#[test]
fn practice_evaluation_dual_target_accepts_reference_alternative_reading() -> anyhow::Result<()> {
    use kotodama_core::models::{DerivedMoraUnit, PitchLevel, ReferenceRealization};

    struct NanPhonemeCtcBackend;
    impl PhonemeCtcBackend for NanPhonemeCtcBackend {
        fn name(&self) -> &'static str {
            "nan-ctc-backend"
        }

        fn infer_logits(&self, _mono_16khz: &[f32]) -> anyhow::Result<CtcLogitsMatrix> {
            let vocab = vec![
                "PAD".to_string(),
                "n".to_string(),
                "a".to_string(),
                "i".to_string(),
                "N".to_string(),
            ];
            let seq = [0_usize, 1, 1, 2, 2, 0, 4, 4, 0];
            let mut logits = vec![-6.0_f32; seq.len() * vocab.len()];
            for (t, &tok) in seq.iter().enumerate() {
                logits[t * vocab.len() + tok] = 6.0;
            }
            CtcLogitsMatrix::new(seq.len(), vocab.len(), logits, vocab, 0)
        }
    }

    fn make_hl_audio(duration_ms: usize) -> DecodedAudio {
        let rate = 16_000_u32;
        let len = (rate as usize * duration_ms) / 1000;
        let mut samples = Vec::with_capacity(len);
        let mut phase = 0.0_f32;
        for i in 0..len {
            let freq = if i < len / 2 { 210.0 } else { 150.0 };
            phase += std::f32::consts::TAU * freq / rate as f32;
            samples.push(phase.sin() * 0.4);
        }
        DecodedAudio {
            samples,
            sample_rate: rate,
            channels: 1,
        }
    }

    let scorer = PhonemeCtcMoraScorer::new(NanPhonemeCtcBackend);
    let card = sample_practice_card(9901, "何", "なに");
    let thresholds = ScoreThresholds::default();
    let user_audio = make_hl_audio(500);
    let ref_audio = make_hl_audio(500);

    let canonical_only = evaluate_practice_take(PracticeEvaluationInput {
        card: &card,
        mode: PracticeMode::CombinedShadowing,
        target_clip: PracticeTargetClip::Word,
        scored_audio: user_audio.clone(),
        reference_audio: Some(ref_audio.clone()),
        reference_path: None,
        thresholds: &thresholds,
        duration_ms: 500,
        mora_scorer: Some(&scorer),
        reference_realization: None,
    })?;

    let realization = ReferenceRealization {
        reference_kana: "なん".to_string(),
        mora_units: vec![
            DerivedMoraUnit {
                label: "な".to_string(),
                phonemes: vec!["n".to_string(), "a".to_string()],
            },
            DerivedMoraUnit {
                label: "ん".to_string(),
                phonemes: vec!["N".to_string()],
            },
        ],
        pitch_levels: vec![Some(PitchLevel::High), Some(PitchLevel::Low)],
    };

    let dual_target = evaluate_practice_take(PracticeEvaluationInput {
        card: &card,
        mode: PracticeMode::CombinedShadowing,
        target_clip: PracticeTargetClip::Word,
        scored_audio: user_audio,
        reference_audio: Some(ref_audio),
        reference_path: None,
        thresholds: &thresholds,
        duration_ms: 500,
        mora_scorer: Some(&scorer),
        reference_realization: Some(realization),
    })?;

    let canonical_mora = canonical_only
        .mora_evaluation
        .as_ref()
        .expect("mora evaluation expected")
        .mora_accuracy_percent;
    let dual_mora = dual_target
        .mora_evaluation
        .as_ref()
        .expect("mora evaluation expected")
        .mora_accuracy_percent;

    assert!(
        dual_mora > canonical_mora,
        "dual-target should score alternative なん reading higher than canonical-only なに ({dual_mora} vs {canonical_mora})",
    );
    assert!(dual_mora >= 85.0);
    assert!(dual_target.breakdown.combined_score_percent >= 85.0);
    Ok(())
}

#[test]
fn daily_lesson_goal_and_perception_flow_update_app_state_cleanly() -> anyhow::Result<()> {
    use chrono::NaiveDate;
    use kotodama_core::models::{
        ByorCorpusEntry, LearnerSkillProfile, LessonBlockKind, PitchPatternKind,
    };

    let dir = tempfile::tempdir()?;
    let settings_path = dir.path().join("settings.json");
    let deck_path = dir.path().join("deck_workspace.json");
    let db_path = dir.path().join("kotodama.db");

    let mut app = KotodamaApp::with_storage_paths(
        settings_path.clone(),
        deck_path.clone(),
        db_path.clone(),
    );
    let _ = app.update(Message::SetDailyGoalLessons(2));
    assert_eq!(app.settings.daily_goal, DailyGoal::Lessons(2));
    assert_eq!(app.streak.daily_goal, DailyGoal::Lessons(2));

    let reloaded = KotodamaApp::with_storage_paths(settings_path, deck_path, db_path);
    assert_eq!(reloaded.settings.daily_goal, DailyGoal::Lessons(2));

    let today = NaiveDate::from_ymd_opt(2026, 12, 9).expect("valid date");
    let mut cards = Vec::new();
    let mut corpus = Vec::new();
    for id in 1..=6 {
        cards.push(AnkiCard {
            card_id: id,
            note_id: id,
            deck_name: "Core 2k".to_string(),
            word: "桜".to_string(),
            kana: "さくら".to_string(),
            sentence: None,
            sentence_kana: None,
            word_audio: format!("w{id}.mp3"),
            word_audio_sha256: None,
            sentence_audio: None,
            sentence_audio_sha256: None,
            anki_queue: AnkiCard::LEARNED_QUEUE,
            audio_issues: Vec::new(),
            last_pitch_error_percent: None,
            phonetic_profile: None,
        });
        corpus.push(ByorCorpusEntry {
            deck_name: "Core 2k".to_string(),
            card_id: id,
            word: "桜".to_string(),
            canonical_kana: "さくら".to_string(),
            pitch_pattern: PitchPatternKind::Heiban,
            mora_count: 3,
            has_particle_context: false,
            is_heavy_initial: false,
            sentence_mora_count: None,
            hazards: Vec::new(),
            last_practiced_at_ms: 0,
            practice_count: 0,
            ..ByorCorpusEntry::default()
        });
    }
    let profile = LearnerSkillProfile::new();
    let plan = kotodama_core::learn::generate_daily_lesson(today, &profile, &corpus, &cards);
    let _ = app.update(Message::DailyLessonLoaded(Ok((profile, Some(plan)))));
    assert!(app.daily_lesson.is_some());

    let _ = app.update(Message::StartDailyLesson);
    assert!(matches!(
        app.practice_state.active_step(),
        Some(LessonStep::Teaching(_))
    ));
    assert!(app.practice_state.is_active_lesson());
    assert_eq!(
        app.practice_state.current_lesson_block().map(|b| b.kind),
        Some(LessonBlockKind::TeachingIntro)
    );
    Ok(())
}

#[test]
fn learn_view_switches_subtabs_selects_mora_and_renders_pitch_widget() {
    use crate::ui::learn::LearnSubTab;
    use crate::ui::widgets::pitch_shape::PitchShapeData;
    use kotodama_core::kotodama_scoring::g2p::analyze_japanese_text;
    use kotodama_core::models::MoraChartCategory;

    let mut app = KotodamaApp::default();
    let _ = app.update(Message::SelectTab(NavTab::Learn));
    assert_eq!(app.active_tab, NavTab::Learn);
    assert_eq!(app.learn_sub_tab, LearnSubTab::MicroLessons);

    for pref in [ThemePreference::Light, ThemePreference::Dark] {
        app.settings.theme_preference = pref;
        let _rendered = app.view();
    }

    let _ = app.update(Message::SelectLearnSubTab(LearnSubTab::MoraChart));
    assert_eq!(app.learn_sub_tab, LearnSubTab::MoraChart);

    let _ = app.update(Message::SelectLearnMoraCategory(
        MoraChartCategory::SpecialMorae,
    ));
    assert_eq!(app.selected_mora_category, MoraChartCategory::SpecialMorae);
    assert_eq!(app.selected_mora_kana, "っ");

    let _ = app.update(Message::SelectLearnMora("ん"));
    assert_eq!(app.selected_mora_kana, "ん");

    {
        let _rendered_chart = app.view();
    }

    let _ = app.update(Message::SelectLearnLesson("vowel-devoicing"));
    assert_eq!(app.learn_sub_tab, LearnSubTab::MicroLessons);
    assert_eq!(app.selected_lesson_id, "vowel-devoicing");

    let utt = analyze_japanese_text("橋が").expect("g2p succeeds");
    let shape = PitchShapeData::from_canonical(&utt);
    assert_eq!(shape.morae.len(), 3);
}

#[test]
fn mic_vad_and_record_shortcut_cannot_trigger_outside_speaking_steps() {
    use kotodama_core::models::{ByorCorpusEntry, LearnerSkillProfile};

    let today = NaiveDate::from_ymd_opt(2026, 12, 9).expect("valid date");
    let cards = vec![
        sample_practice_card(1, "桜", "さくら"),
        sample_practice_card(2, "心", "こころ"),
        sample_practice_card(3, "命", "いのち"),
        sample_practice_card(4, "天気", "てんき"),
        sample_practice_card(5, "卵", "たまご"),
        sample_practice_card(6, "友達", "ともだち"),
    ];
    let corpus = vec![
        ByorCorpusEntry {
            deck_name: "Core 2k".to_string(),
            card_id: 1,
            word: "桜".to_string(),
            canonical_kana: "さくら".to_string(),
            pitch_pattern: PitchPatternKind::Heiban,
            mora_count: 3,
            has_particle_context: false,
            is_heavy_initial: false,
            sentence_mora_count: None,
            hazards: Vec::new(),
            last_practiced_at_ms: 0,
            practice_count: 0,
            ..ByorCorpusEntry::default()
        },
        ByorCorpusEntry {
            deck_name: "Core 2k".to_string(),
            card_id: 2,
            word: "心".to_string(),
            canonical_kana: "こころ".to_string(),
            pitch_pattern: PitchPatternKind::Nakadaka,
            mora_count: 3,
            has_particle_context: false,
            is_heavy_initial: false,
            sentence_mora_count: None,
            hazards: Vec::new(),
            last_practiced_at_ms: 0,
            practice_count: 0,
            ..ByorCorpusEntry::default()
        },
        ByorCorpusEntry {
            deck_name: "Core 2k".to_string(),
            card_id: 3,
            word: "命".to_string(),
            canonical_kana: "いのち".to_string(),
            pitch_pattern: PitchPatternKind::Atamadaka,
            mora_count: 3,
            has_particle_context: false,
            is_heavy_initial: false,
            sentence_mora_count: None,
            hazards: Vec::new(),
            last_practiced_at_ms: 0,
            practice_count: 0,
            ..ByorCorpusEntry::default()
        },
        ByorCorpusEntry {
            deck_name: "Core 2k".to_string(),
            card_id: 4,
            word: "天気".to_string(),
            canonical_kana: "てんき".to_string(),
            pitch_pattern: PitchPatternKind::Atamadaka,
            mora_count: 3,
            has_particle_context: false,
            is_heavy_initial: false,
            sentence_mora_count: None,
            hazards: Vec::new(),
            last_practiced_at_ms: 0,
            practice_count: 0,
            ..ByorCorpusEntry::default()
        },
        ByorCorpusEntry {
            deck_name: "Core 2k".to_string(),
            card_id: 5,
            word: "卵".to_string(),
            canonical_kana: "たまご".to_string(),
            pitch_pattern: PitchPatternKind::Nakadaka,
            mora_count: 3,
            has_particle_context: false,
            is_heavy_initial: false,
            sentence_mora_count: None,
            hazards: Vec::new(),
            last_practiced_at_ms: 0,
            practice_count: 0,
            ..ByorCorpusEntry::default()
        },
        ByorCorpusEntry {
            deck_name: "Core 2k".to_string(),
            card_id: 6,
            word: "友達".to_string(),
            canonical_kana: "ともだち".to_string(),
            pitch_pattern: PitchPatternKind::Heiban,
            mora_count: 4,
            has_particle_context: false,
            is_heavy_initial: false,
            sentence_mora_count: None,
            hazards: Vec::new(),
            last_practiced_at_ms: 0,
            practice_count: 0,
            ..ByorCorpusEntry::default()
        },
    ];
    let profile = LearnerSkillProfile::new();
    let plan = kotodama_core::learn::generate_daily_lesson(today, &profile, &corpus, &cards);

    let mut app = KotodamaApp::default();
    let _ = app.update(Message::CloseSetupModal);
    let _ = app.update(Message::SelectTab(NavTab::Practice));
    let _ = app.update(Message::DailyLessonLoaded(Ok((profile, Some(plan)))));
    let _ = app.update(Message::StartDailyLesson);

    // 1. Teaching step: mic, R hotkey, shadow flow, and MicMonitorTick cannot record.
    assert!(matches!(
        app.practice_state.active_step(),
        Some(LessonStep::Teaching(_))
    ));
    let _ = app.update(Message::PracticeToggleRecording);
    let _ = app.update(Message::PracticeKeyShortcut(
        PracticeShortcutAction::ToggleRecord,
    ));
    let _ = app.update(Message::PracticeStartShadowFlow);
    let _ = app.update(Message::MicMonitorTick);
    assert!(app.practice_recording.is_none());
    assert!(!app.practice_state.has_active_countdown());

    // Advance through Teaching items until ListeningQuiz.
    while matches!(
        app.practice_state.active_step(),
        Some(LessonStep::Teaching(_))
    ) {
        let _ = app.update(Message::AdvanceLessonItem);
    }
    assert!(matches!(
        app.practice_state.active_step(),
        Some(LessonStep::ListeningQuiz(_))
    ));

    // 2. ListeningQuiz step: mic & R hotkey remain completely unreachable.
    let _ = app.update(Message::PracticeToggleRecording);
    let _ = app.update(Message::PracticeKeyShortcut(
        PracticeShortcutAction::ToggleRecord,
    ));
    let _ = app.update(Message::MicMonitorTick);
    assert!(app.practice_recording.is_none());

    // Finish remaining items -> LessonComplete.
    while app.practice_state.is_active_lesson() {
        if matches!(
            app.practice_state.active_step(),
            Some(LessonStep::ListeningQuiz(_))
        ) {
            let _ = app.update(Message::AnswerPerceptionOption(0));
        }
        let _ = app.update(Message::AdvanceLessonItem);
    }
    assert!(matches!(
        app.practice_state.active_step(),
        Some(LessonStep::LessonComplete(_))
    ));

    // 3. LessonComplete step: mic & R hotkey remain unreachable.
    let _ = app.update(Message::PracticeToggleRecording);
    let _ = app.update(Message::PracticeKeyShortcut(
        PracticeShortcutAction::ToggleRecord,
    ));
    let _ = app.update(Message::MicMonitorTick);
    assert!(app.practice_recording.is_none());
}

#[test]
fn finishing_daily_lesson_enters_lesson_complete_with_zero_fsrs_fallback() -> anyhow::Result<()> {
    use kotodama_core::models::LearnerSkillProfile;

    let dir = tempfile::tempdir()?;
    let mut app = KotodamaApp::with_storage_paths(
        dir.path().join("settings.json"),
        dir.path().join("deck.json"),
        dir.path().join("kotodama.db"),
    );
    let _ = app.update(Message::CloseSetupModal);

    let card1 = sample_practice_card(1, "桜", "さくら");
    let card2 = sample_practice_card(2, "心", "こころ");
    let plan = DailyLessonPlan {
        date: NaiveDate::from_ymd_opt(2026, 12, 9).expect("valid date"),
        focus_skill: SkillKey::ProductionNakadaka,
        focus_label: "Nakadaka Speaking".to_string(),
        perception_unlocked: true,
        sentence_length_ceiling: 8,
        blocks: vec![
            LessonBlock {
                kind: LessonBlockKind::TeachingIntro,
                title: "Lesson Guide".to_string(),
                subtitle: "Listen first".to_string(),
                grading_state: LessonGradingState::UngradedTeaching,
                micro_lesson_id: Some("four-pitch-patterns".to_string()),
                items: vec![LessonItem {
                    card: card1.clone(),
                    target_clip: PracticeTargetClip::Word,
                    target_skill: SkillKey::ProductionNakadaka,
                    perception: None,
                    teaching: Some(TeachingPromptInfo {
                        pattern: PitchPatternKind::Heiban,
                        pattern_label: "Heiban · Rises on mora 2 and stays high".to_string(),
                        listening_tip: "Steady high tone.".to_string(),
                        mora_specs: vec![
                            ("さ".to_string(), false, false),
                            ("く".to_string(), true, false),
                            ("ら".to_string(), true, false),
                        ],
                        canonical_kana: "さくら".to_string(),
                        highlighted_phrase: None,
                        sentence_context: None,
                    }),
                    audio_slice_ms: None,
                    phrase_slice: None,
                }],
            },
            LessonBlock {
                kind: LessonBlockKind::UngradedWarmup,
                title: "Speaking Warmup".to_string(),
                subtitle: "Warmup".to_string(),
                grading_state: LessonGradingState::UngradedWarmup,
                micro_lesson_id: None,
                items: vec![LessonItem {
                    card: card1,
                    target_clip: PracticeTargetClip::Word,
                    target_skill: SkillKey::ProductionNakadaka,
                    perception: None,
                    teaching: None,
                    audio_slice_ms: None,
                    phrase_slice: None,
                }],
            },
            LessonBlock {
                kind: LessonBlockKind::BlockedProduction,
                title: "Word Pronunciation".to_string(),
                subtitle: "Speak words".to_string(),
                grading_state: LessonGradingState::Graded,
                micro_lesson_id: None,
                items: vec![LessonItem {
                    card: card2,
                    target_clip: PracticeTargetClip::Word,
                    target_skill: SkillKey::ProductionNakadaka,
                    perception: None,
                    teaching: None,
                    audio_slice_ms: None,
                    phrase_slice: None,
                }],
            },
        ],
    };

    let _ = app.update(Message::DailyLessonLoaded(Ok((
        LearnerSkillProfile::new(),
        Some(plan),
    ))));
    let _ = app.update(Message::StartDailyLesson);
    assert!(matches!(
        app.practice_state.active_step(),
        Some(LessonStep::Teaching(_))
    ));
    let _ = app.update(Message::AdvanceLessonItem);
    assert!(matches!(
        app.practice_state.active_step(),
        Some(LessonStep::SpeakingWarmup(_))
    ));
    let _ = app.update(Message::AdvanceLessonItem);
    assert!(matches!(
        app.practice_state.active_step(),
        Some(LessonStep::SpeakingDrill(_))
    ));
    let _ = app.update(Message::AdvanceLessonItem);
    assert!(matches!(
        app.practice_state.active_step(),
        Some(LessonStep::LessonComplete(_))
    ));

    for pref in [ThemePreference::Light, ThemePreference::Dark] {
        app.settings.theme_preference = pref;
        let _rendered = app.view();
    }
    Ok(())
}

#[test]
fn speaking_step_renders_pitch_contour_mora_clarity_ab_and_controls_across_themes()
-> anyhow::Result<()> {
    use kotodama_core::models::{
        MoraEvaluation, MoraJudgement, PitchAnalysis, PracticeEvaluationResult, RecordedTake,
    };

    let mut app = KotodamaApp::default();
    let _ = app.update(Message::CloseSetupModal);
    let _ = app.update(Message::SelectTab(NavTab::Practice));

    let card = sample_practice_card(7, "橋", "はし");
    let plan = DailyLessonPlan {
        date: NaiveDate::from_ymd_opt(2026, 12, 9).expect("valid date"),
        focus_skill: SkillKey::ProductionOdaka,
        focus_label: "Odaka Speaking".to_string(),
        perception_unlocked: true,
        sentence_length_ceiling: 8,
        blocks: vec![LessonBlock {
            kind: LessonBlockKind::BlockedProduction,
            title: "Word Pronunciation".to_string(),
            subtitle: "Speak words".to_string(),
            grading_state: LessonGradingState::Graded,
            micro_lesson_id: None,
            items: vec![LessonItem {
                card,
                target_clip: PracticeTargetClip::Word,
                target_skill: SkillKey::ProductionOdaka,
                perception: None,
                teaching: None,
                audio_slice_ms: None,
                phrase_slice: None,
            }],
        }],
    };
    app.practice_state.begin_daily_lesson(&plan, false);

    let ref_audio = make_tone(180.0);
    let user_audio = make_tone(205.0);
    let pitch = PitchAnalysis::new(
        vec![Some(-1.0), Some(1.0)],
        vec![Some(-0.8), Some(0.9)],
        0.35,
        14.0,
        180.0,
        205.0,
        Utc::now(),
    )?;
    let breakdown = kotodama_core::scoring::practice::combine_practice_score(
        PracticeMode::CombinedShadowing,
        Some(90.0),
        Some(14.0),
        &app.settings.score_thresholds,
    )?;

    if let Some(speaking) = app
        .practice_state
        .active_step_mut()
        .and_then(LessonStep::speaking_mut)
    {
        speaking.reference_audio = Some(ref_audio);
        speaking.ab_playback_active = true;
        speaking.last_take = Some(RecordedTake {
            raw_audio: user_audio.clone(),
            trimmed_audio: user_audio,
            peak_level: 0.4,
            speech_detected: true,
            stop_reason: kotodama_core::models::CaptureStopReason::Manual,
        });
        speaking.last_evaluation = Some(PracticeEvaluationResult {
            card_id: 7,
            mode: PracticeMode::CombinedShadowing,
            mora_evaluation: Some(MoraEvaluation {
                attempts: vec![
                    MoraJudgement {
                        expected_kana: "は".to_string(),
                        heard_kana: Some("は".to_string()),
                        confidence: 0.92,
                    },
                    MoraJudgement {
                        expected_kana: "し".to_string(),
                        heard_kana: Some("し".to_string()),
                        confidence: 0.88,
                    },
                ],
                mora_accuracy_percent: 90.0,
                scorer_name: "test".to_string(),
                accepted_allophone_notes: Vec::new(),
                recognized_phonemes: vec!["h".to_string(), "a".to_string(), "sh".to_string(), "i".to_string()],
                mora_spans: Vec::new(),
            }),
            pitch_analysis: Some(pitch),
            breakdown,
            duration_ms: 800,
            evaluated_at: Utc::now(),
            coaching_cues: vec!["Tail-high pattern (Odaka): step up on beat 2, stay high through beat 2, and drop onto the next particle.".to_string()],
        });
    }

    for pref in [ThemePreference::Light, ThemePreference::Dark] {
        app.settings.theme_preference = pref;
        let _rendered = app.view();
    }

    assert_eq!(
        app.practice_state.pitch_contour_timing_mode,
        crate::ui::practice::PitchContourTimingMode::ActualTiming
    );
    let _ = app.update(Message::PracticeSetPitchContourTimingMode(
        crate::ui::practice::PitchContourTimingMode::AlignedToNative,
    ));
    assert_eq!(
        app.practice_state.pitch_contour_timing_mode,
        crate::ui::practice::PitchContourTimingMode::AlignedToNative
    );
    let _aligned_view = app.view();
    Ok(())
}

#[test]
fn focused_practice_runs_through_lesson_step_state_machine_to_complete() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut app = KotodamaApp::with_storage_paths(
        dir.path().join("settings.json"),
        dir.path().join("deck.json"),
        dir.path().join("kotodama.db"),
    );
    let _ = app.update(Message::CloseSetupModal);
    app.deck_workspace.active_deck = Some(DeckConfig {
        deck_name: "Core 2k".to_string(),
        source: DeckSource::LocalCollection {
            collection_path: dir.path().join("collection.anki2"),
            media_dir: dir.path().to_path_buf(),
        },
        field_mapping: FieldMapping {
            word_field: "Word".to_string(),
            kana_field: "Kana".to_string(),
            sentence_field: None,
            sentence_kana_field: None,
            word_audio_field: "Audio".to_string(),
            sentence_audio_field: None,
        },
        last_synced_at: None,
        flagged_audio_count: 0,
    });
    app.loaded_cards = vec![
        sample_practice_card(1, "桜", "さくら"),
        sample_practice_card(2, "心", "こころ"),
        sample_practice_card(3, "命", "いのち"),
        sample_practice_card(4, "天気", "てんき"),
        sample_practice_card(5, "卵", "たまご"),
        sample_practice_card(6, "友達", "ともだち"),
    ];

    let _ = app.update(Message::StartFocusedPractice(FocusedPracticeKind::PitchListening));
    assert!(matches!(
        app.practice_state.active_step(),
        Some(LessonStep::Teaching(_))
    ));
    while app.practice_state.is_active_lesson() {
        if matches!(
            app.practice_state.active_step(),
            Some(LessonStep::ListeningQuiz(_))
        ) {
            let _ = app.update(Message::PracticeKeyShortcut(
                PracticeShortcutAction::SelectChoice(0),
            ));
        }
        let _ = app.update(Message::AdvanceLessonItem);
    }
    assert!(matches!(
        app.practice_state.active_step(),
        Some(LessonStep::LessonComplete(_))
    ));

    let _ = app.update(Message::PracticeEndSession);
    let _ = app.update(Message::StartFocusedPractice(FocusedPracticeKind::PitchAccent));
    assert!(matches!(
        app.practice_state.active_step(),
        Some(LessonStep::SpeakingDrill(_))
    ));
    assert!(app.practice_state.is_speaking_step());
    Ok(())
}

#[test]
fn foreground_import_and_verification_locks_navigation_until_complete() {
    use crate::ui::messages::BackgroundVerificationOutcome;
    use kotodama_core::models::ImportProgress;

    let mut app = KotodamaApp {
        show_setup_modal: true,
        auto_close_setup_after_verification: true,
        bg_verification_progress: Some(ImportProgress {
            stage_label: "Verifying reference audio...".to_string(),
            completed: 3,
            total: 10,
        }),
        ..KotodamaApp::default()
    };
    assert!(app.is_deck_processing());

    // Cannot close modal or navigate tabs/practice while deck processing is active.
    let _ = app.update(Message::CloseSetupModal);
    assert!(app.show_setup_modal);
    let _ = app.update(Message::SelectTab(NavTab::Practice));
    assert_eq!(app.active_tab, NavTab::Dashboard);
    let _ = app.update(Message::StartFocusedPractice(FocusedPracticeKind::PitchAccent));
    assert!(matches!(app.practice_state.phase, PracticePhase::Lobby));

    // Completing foreground verification unlocks navigation and closes clean setup modal.
    let _ = app.update(Message::BackgroundVerificationCompleted(Ok(
        BackgroundVerificationOutcome {
            deck_name: "Core 2k".to_string(),
            verified_clips: 10,
            auto_excluded_cards: 0,
        },
    )));
    assert!(!app.is_deck_processing());
    assert!(!app.show_setup_modal);

    let _ = app.update(Message::SelectTab(NavTab::Practice));
    assert_eq!(app.active_tab, NavTab::Practice);
}
