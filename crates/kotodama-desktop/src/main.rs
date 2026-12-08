// SPDX-License-Identifier: MPL-2.0
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod sync;
mod ui;

use std::process::ExitCode;

use ui::KotodamaApp;

const WINDOW_ICON_PNG: &[u8] = include_bytes!("../../../assets/icons/128x128.png");

/// Loads Kotodama's embedded PNG icon for the desktop application window.
fn load_window_icon() -> Option<iced::window::Icon> {
    iced::window::icon::from_file_data(WINDOW_ICON_PNG, None).ok()
}

/// Builds the default desktop window settings, including size, icon, and Linux app ID.
fn build_window_settings() -> iced::window::Settings {
    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let mut settings = iced::window::Settings {
        size: iced::Size::new(1080.0, 720.0),
        icon: load_window_icon(),
        ..Default::default()
    };

    #[cfg(target_os = "linux")]
    {
        settings.platform_specific.application_id = "kotodama".to_string();
    }

    settings
}

fn main() -> ExitCode {
    let result = iced::application(KotodamaApp::boot, KotodamaApp::update, KotodamaApp::view)
        .title(KotodamaApp::title)
        .theme(KotodamaApp::theme)
        .subscription(KotodamaApp::subscription)
        .window(build_window_settings())
        .run();

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("Kotodama failed to launch desktop window: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod integration_tests {
    use std::f32::consts::TAU;
    use std::fs;
    use std::net::TcpListener;
    use std::path::Path;
    use std::sync::Arc;

    use anyhow::Result;
    use chrono::{NaiveDate, TimeZone, Utc};
    use rusqlite::Connection;
    use tempfile::TempDir;

    use kotodama_core::anki::{reader, validator};
    use crate::audio::capture::{MicMonitorHandle, RecordingSession};
    use crate::audio::playback;
    use kotodama_core::audio::dsp;
    use kotodama_core::models::{
        AnkiCard, AudioQualityIssue, CtcLogitsMatrix, DailyGoal, DecodedAudio, DeckConfig,
        DeckSource, FsrsRating, MoraScoreRequest, MoraTargetResolution, NavTab,
        PhonemeModelStatus, PitchExtractionConfig, PracticeMode, PracticeTargetClip,
        ScoreThresholds, VadConfig,
    };
    use kotodama_core::scoring::fsrs_bridge::FsrsScheduler;
    use kotodama_core::scoring::model_manager::{self, ModelDownloadHandle};
    use kotodama_core::scoring::mora::{self, MoraScorer, PhonemeCtcBackend, PhonemeCtcMoraScorer};
    use kotodama_core::scoring::pitch;
    use kotodama_core::storage::{db::KotodamaDb, export};
    use crate::ui::KotodamaApp;

    fn write_test_wav(
        path: &Path,
        sample_rate: u32,
        duration_ms: u64,
        freq_hz: f32,
        amplitude: f32,
    ) -> Result<()> {
        let total_frames = (u64::from(sample_rate) * duration_ms / 1000) as usize;
        let data_bytes_len = (total_frames * 2) as u32;
        let riff_size = 36_u32 + data_bytes_len;

        let mut bytes = Vec::with_capacity(44 + data_bytes_len as usize);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&riff_size.to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&sample_rate.to_le_bytes());
        bytes.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        bytes.extend_from_slice(&2_u16.to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_bytes_len.to_le_bytes());

        for frame in 0..total_frames {
            let t = frame as f32 / sample_rate as f32;
            let sample = (TAU * freq_hz * t).sin() * amplitude;
            let pcm = (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16;
            bytes.extend_from_slice(&pcm.to_le_bytes());
        }

        fs::write(path, bytes)?;
        Ok(())
    }

    fn create_e2e_anki_collection(collection_path: &Path, media_dir: &Path) -> Result<()> {
        fs::create_dir_all(media_dir)?;
        write_test_wav(&media_dir.join("mizu.wav"), 16_000, 650, 180.0, 0.35)?;
        write_test_wav(&media_dir.join("mizu_sent.wav"), 16_000, 950, 195.0, 0.35)?;
        write_test_wav(&media_dir.join("short.wav"), 16_000, 80, 220.0, 0.35)?;
        write_test_wav(&media_dir.join("clipped.wav"), 16_000, 500, 220.0, 1.25)?;
        write_test_wav(&media_dir.join("hashi.wav"), 16_000, 650, 190.0, 0.35)?;

        let conn = Connection::open(collection_path)?;
        conn.execute_batch(
            "
            CREATE TABLE col (
                id INTEGER PRIMARY KEY,
                models TEXT NOT NULL,
                decks TEXT NOT NULL
            );
            CREATE TABLE notes (
                id INTEGER PRIMARY KEY,
                mid INTEGER NOT NULL,
                flds TEXT NOT NULL
            );
            CREATE TABLE cards (
                id INTEGER PRIMARY KEY,
                nid INTEGER NOT NULL,
                did INTEGER NOT NULL,
                ord INTEGER NOT NULL,
                queue INTEGER NOT NULL
            );
            ",
        )?;

        let models = serde_json::json!({
            "10": {
                "id": 10,
                "name": "Japanese Core",
                "flds": [
                    { "name": "Expression", "ord": 0 },
                    { "name": "Reading", "ord": 1 },
                    { "name": "WordAudio", "ord": 2 },
                    { "name": "Sentence", "ord": 3 },
                    { "name": "SentenceKana", "ord": 4 },
                    { "name": "SentenceAudio", "ord": 5 }
                ]
            }
        })
        .to_string();

        let decks = serde_json::json!({
            "1": { "id": 1, "name": "Default" },
            "200": { "id": 200, "name": "Core 2k" }
        })
        .to_string();

        conn.execute(
            "INSERT INTO col (id, models, decks) VALUES (1, ?1, ?2)",
            [models, decks],
        )?;

        // Card 5001: clean word + sentence audio + sentence kana.
        conn.execute(
            "INSERT INTO notes (id, mid, flds) VALUES (1001, 10, ?1)",
            ["水\x1fみず\x1f[sound:mizu.wav]\x1f水を飲む。\x1fみずをのむ。\x1f[sound:mizu_sent.wav]"],
        )?;
        // Card 5002: flagged short word clip.
        conn.execute(
            "INSERT INTO notes (id, mid, flds) VALUES (1002, 10, ?1)",
            ["靴\x1fくつ\x1f[sound:short.wav]\x1f\x1f\x1f"],
        )?;
        // Card 5003: flagged clipped word clip + missing sentence clip.
        conn.execute(
            "INSERT INTO notes (id, mid, flds) VALUES (1003, 10, ?1)",
            ["傘\x1fかさ\x1f[sound:clipped.wav]\x1f\x1f\x1f[sound:missing_clip.wav]"],
        )?;
        // Card 5004: initially ungraduated (queue = 0) so initial import excludes it.
        conn.execute(
            "INSERT INTO notes (id, mid, flds) VALUES (1004, 10, ?1)",
            ["橋\x1fはし\x1f[sound:hashi.wav]\x1f\x1f\x1f"],
        )?;

        conn.execute(
            "INSERT INTO cards (id, nid, did, ord, queue) VALUES (5001, 1001, 200, 0, 2)",
            [],
        )?;
        conn.execute(
            "INSERT INTO cards (id, nid, did, ord, queue) VALUES (5002, 1002, 200, 0, 2)",
            [],
        )?;
        conn.execute(
            "INSERT INTO cards (id, nid, did, ord, queue) VALUES (5003, 1003, 200, 0, 2)",
            [],
        )?;
        conn.execute(
            "INSERT INTO cards (id, nid, did, ord, queue) VALUES (5004, 1004, 200, 0, 0)",
            [],
        )?;

        Ok(())
    }

    struct DeterministicWordAndSentenceCtc;

    impl PhonemeCtcBackend for DeterministicWordAndSentenceCtc {
        fn name(&self) -> &'static str {
            "e2e-synthetic-ctc"
        }

        fn infer_logits(&self, mono_16khz: &[f32]) -> Result<CtcLogitsMatrix> {
            let vocab = vec![
                "PAD".to_string(),
                "m".to_string(),
                "i".to_string(),
                "z".to_string(),
                "u".to_string(),
                "o".to_string(),
                "n".to_string(),
            ];
            // Word take (~650 ms) emits みず (`m i z u`); longer sentence take (>= 800 ms) emits みずをのむ.
            let seq: &[usize] = if mono_16khz.len() >= 12_800 {
                &[0, 1, 2, 0, 3, 4, 0, 5, 0, 6, 5, 0, 1, 4, 0]
            } else {
                &[0, 1, 2, 0, 3, 4, 0]
            };
            let mut logits = vec![-6.0_f32; seq.len() * vocab.len()];
            for (t, &tok) in seq.iter().enumerate() {
                logits[t * vocab.len() + tok] = 6.0;
            }
            CtcLogitsMatrix::new(seq.len(), vocab.len(), logits, vocab, 0)
        }
    }

    fn make_tone(sample_rate: u32, duration_ms: u64, freq_hz: f32) -> DecodedAudio {
        let frames = (u64::from(sample_rate) * duration_ms / 1000) as usize;
        DecodedAudio {
            samples: (0..frames)
                .map(|i| (TAU * freq_hz * i as f32 / sample_rate as f32).sin() * 0.4)
                .collect(),
            sample_rate,
            channels: 1,
        }
    }

    #[test]
    fn e2e_import_restart_sync_score_fsrs_rollover_and_export() -> Result<()> {
        let dir = TempDir::new()?;
        let collection_path = dir.path().join("collection.anki2");
        let media_dir = reader::infer_media_dir(&collection_path);
        create_e2e_anki_collection(&collection_path, &media_dir)?;

        let settings_path = dir.path().join("settings.json");
        let deck_config_path = dir.path().join("deck_config.json");
        let db_path = dir.path().join("kotodama.db");

        // 1. First-run boot opens Dashboard + onboarding setup modal.
        {
            let first_boot = KotodamaApp::with_storage_paths(
                settings_path.clone(),
                deck_config_path.clone(),
                db_path.clone(),
            );
            assert_eq!(first_boot.active_tab_for_test(), NavTab::Dashboard);
            assert!(first_boot.show_setup_modal_for_test());
            assert!(first_boot.loaded_cards_for_test().is_empty());
        }

        // 2. Inspect Anki collection, map fields (including sentence kana), import & validate GIGO audio.
        let source = DeckSource::LocalCollection {
            collection_path: collection_path.clone(),
            media_dir: media_dir.clone(),
        };
        let (summary, discovered_media) = reader::inspect_collection(&source)?;
        assert_eq!(discovered_media.as_deref(), Some(media_dir.as_path()));
        let sample_notes = reader::load_learned_notes(&source, "Core 2k", Some(25))?;
        assert_eq!(sample_notes.len(), 3);

        let note_type = summary
            .note_types
            .first()
            .ok_or_else(|| anyhow::anyhow!("expected Japanese Core note type"))?;
        let mapping = reader::suggest_field_mapping(&note_type.field_names, &sample_notes);
        mapping.validate()?;
        assert_eq!(mapping.sentence_kana_field.as_deref(), Some("SentenceKana"));

        let mut imported = reader::import_learned_cards(&source, "Core 2k", &mapping)?;
        assert_eq!(imported.len(), 3);
        let report = validator::validate_deck_cards(&mut imported, &media_dir);
        assert_eq!(report.total_cards, 3);
        assert_eq!(report.flagged_cards, 2);
        assert_eq!(report.too_short_clips, 1);
        assert_eq!(report.clipped_clips, 1);
        assert_eq!(report.missing_files, 1);

        let mut workspace = kotodama_core::models::DeckWorkspaceConfig::default();
        for flagged in imported.iter().filter(|c| c.has_audio_warnings()) {
            workspace.exclude_card("Core 2k", flagged.card_id, Some(flagged.display_label()));
        }

        let initial_config = DeckConfig {
            deck_name: "Core 2k".to_string(),
            source: source.clone(),
            field_mapping: mapping.clone(),
            last_synced_at: Some(Utc::now()),
            flagged_audio_count: report.flagged_cards,
        };
        workspace.active_deck = Some(initial_config.clone());
        workspace
            .saved_mappings
            .insert("Core 2k".to_string(), mapping.clone());

        {
            let mut db = KotodamaDb::open(&db_path)?;
            let sync = db.sync_imported_deck(&initial_config, &imported, &report)?;
            assert_eq!(sync.added_cards, 3);
            db.save_deck_workspace_metadata(&workspace)?;
        }

        // 3. Simulated app restart restores cards, mapping, exclusions, and media path cleanly.
        {
            let restarted = KotodamaApp::with_storage_paths(
                settings_path.clone(),
                deck_config_path.clone(),
                db_path.clone(),
            );
            assert_eq!(restarted.active_tab_for_test(), NavTab::Dashboard);
            assert!(!restarted.show_setup_modal_for_test());
            assert_eq!(restarted.loaded_cards_for_test().len(), 3);
            assert_eq!(restarted.active_practice_cards().len(), 1);
            assert_eq!(
                restarted.active_media_dir_for_test(),
                Some(media_dir.clone())
            );
            assert!(
                restarted
                    .deck_workspace_for_test()
                    .is_card_excluded("Core 2k", 5002)
            );
        }

        // 4. Score word take & sentence take (verifying sentence mora target resolution) + commit FSRS reviews.
        let mizu_card = imported
            .iter()
            .find(|c| c.card_id == 5001)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("missing card 5001"))?;
        assert_eq!(
            mora::resolve_card_mora_target(&mizu_card, PracticeTargetClip::Word),
            MoraTargetResolution::Ready {
                kana: "みず".to_string(),
                is_sentence: false,
            }
        );
        assert_eq!(
            mora::resolve_card_mora_target(&mizu_card, PracticeTargetClip::Sentence),
            MoraTargetResolution::Ready {
                kana: "みずおのむ。".to_string(),
                is_sentence: true,
            }
        );

        let ref_word = playback::decode_audio_file(&media_dir.join("mizu.wav"))?;
        let user_word = make_tone(16_000, 650, 200.0);
        let ref_sentence = playback::decode_audio_file(&media_dir.join("mizu_sent.wav"))?;
        let user_sentence = make_tone(16_000, 950, 210.0);

        let pitch_cfg = PitchExtractionConfig::default();
        assert!(!dsp::extract_f0_contour(&ref_word, &pitch_cfg)?.is_empty());
        let word_pitch = pitch::score_pitch(&ref_word, &user_word, &pitch_cfg)?;
        let sent_pitch = pitch::score_pitch(&ref_sentence, &user_sentence, &pitch_cfg)?;

        let scorer = PhonemeCtcMoraScorer::new(DeterministicWordAndSentenceCtc);
        let day1 = NaiveDate::from_ymd_opt(2026, 11, 20)
            .ok_or_else(|| anyhow::anyhow!("invalid date"))?;
        let day1_ts = Utc
            .with_ymd_and_hms(2026, 11, 20, 14, 0, 0)
            .single()
            .ok_or_else(|| anyhow::anyhow!("ambiguous timestamp"))?;

        let word_mora = scorer.score_morae(&MoraScoreRequest {
            card_id: mizu_card.card_id,
            target_kana_sequence: mizu_card.kana.clone(),
            is_sentence: false,
            reference_mora_phonemes: None,
            target_mora_units: None,
            user_audio: user_word,
            recorded_at: day1_ts,
        })?;
        assert_eq!(word_mora.attempts.len(), 2);

        let (sent_kana, sent_is_sentence) =
            match mora::resolve_card_mora_target(&mizu_card, PracticeTargetClip::Sentence) {
                MoraTargetResolution::Ready { kana, is_sentence } => (kana, is_sentence),
                MoraTargetResolution::DeriveFromReferenceAudio { .. } => {
                    anyhow::bail!("expected ready sentence kana")
                }
            };
        let sent_mora = scorer.score_morae(&MoraScoreRequest {
            card_id: mizu_card.card_id,
            target_kana_sequence: sent_kana,
            is_sentence: sent_is_sentence,
            reference_mora_phonemes: None,
            target_mora_units: None,
            user_audio: user_sentence,
            recorded_at: day1_ts,
        })?;
        assert_eq!(sent_mora.attempts.len(), 5);
        assert!(sent_mora.mora_accuracy_percent > 90.0);

        let thresholds = ScoreThresholds::default();
        let word_breakdown = pitch::combine_practice_score(
            PracticeMode::CombinedShadowing,
            Some(word_mora.mora_accuracy_percent),
            Some(word_pitch.pitch_error_percent),
            &thresholds,
        )?;
        let sent_breakdown = pitch::combine_practice_score(
            PracticeMode::CombinedShadowing,
            Some(sent_mora.mora_accuracy_percent),
            Some(sent_pitch.pitch_error_percent),
            &thresholds,
        )?;

        let scheduler = FsrsScheduler::default_scheduler()?;
        {
            let mut db = KotodamaDb::open(&db_path)?;
            let (_, _, streak1) = scheduler.record_review_with_streak_minutes_on_date(
                &mut db,
                &mizu_card,
                &word_breakdown,
                &word_mora.attempts,
                &thresholds,
                Some(word_breakdown.recommended_rating),
                Some(word_pitch.dtw_distance),
                1200,
                1,
                DailyGoal::Cards(10),
                day1_ts,
                day1,
            )?;
            assert_eq!(streak1.current_streak_days, 1);

            let (_, _, streak2) = scheduler.record_review_with_streak_minutes_on_date(
                &mut db,
                &mizu_card,
                &sent_breakdown,
                &sent_mora.attempts,
                &thresholds,
                Some(FsrsRating::Good),
                Some(sent_pitch.dtw_distance),
                1800,
                1,
                DailyGoal::Cards(10),
                day1_ts,
                day1,
            )?;
            assert_eq!(streak2.cards_practiced_today, 2);
            assert!(db.get_fsrs_state(mizu_card.card_id)?.is_some());
        }

        // 5. Modify source collection (graduate card 5004 & update note 1001) and run incremental sync.
        {
            let conn = Connection::open(&collection_path)?;
            conn.execute("UPDATE cards SET queue = 2 WHERE id = 5004", [])?;
            conn.execute(
                "UPDATE notes SET flds = ?1 WHERE id = 1001",
                ["水\x1fみず\x1f[sound:mizu.wav]\x1f冷たい水を飲む。\x1fつめたいみずをのむ。\x1f[sound:mizu_sent.wav]"],
            )?;
        }
        {
            let mut synced_cards = reader::import_learned_cards(&source, "Core 2k", &mapping)?;
            let sync_audio_report = validator::validate_deck_cards(&mut synced_cards, &media_dir);
            let mut db = KotodamaDb::open(&db_path)?;
            let sync_report = db.sync_imported_deck(&initial_config, &synced_cards, &sync_audio_report)?;
            assert_eq!(sync_report.added_cards, 1);
            assert_eq!(sync_report.updated_cards, 1);
            assert_eq!(sync_report.total_cards, 4);
            assert_eq!(sync_report.preserved_exclusions, 2);
            assert_eq!(sync_report.preserved_fsrs_states, 1);
            assert!(db.get_fsrs_state(mizu_card.card_id)?.is_some());
        }

        // 6. Date rollover: +1 day resets daily goal while preserving streak; +3 days breaks streak to 0.
        let day2 = NaiveDate::from_ymd_opt(2026, 11, 21)
            .ok_or_else(|| anyhow::anyhow!("invalid date"))?;
        let day4 = NaiveDate::from_ymd_opt(2026, 11, 23)
            .ok_or_else(|| anyhow::anyhow!("invalid date"))?;
        {
            let db = KotodamaDb::open(&db_path)?;
            let rolled_day2 = db.reconcile_daily_streak_for_date(day2)?;
            assert_eq!(rolled_day2.cards_practiced_today, 0);
            assert_eq!(rolled_day2.current_streak_days, 1);

            let rolled_day4 = db.reconcile_daily_streak_for_date(day4)?;
            assert_eq!(rolled_day4.current_streak_days, 0);
            assert_eq!(rolled_day4.longest_streak_days, 1);
        }

        // 7. Export CSV directory and JSON snapshot and verify UTF-8 outputs & row counts.
        let export_dir = dir.path().join("exports");
        let json_path = export_dir.join("kotodama_snapshot.json");
        {
            let db = KotodamaDb::open(&db_path)?;
            let csv_report = export::export_db_to_csv_directory(&db, &export_dir)?;
            assert_eq!(csv_report.review_rows, 2);
            assert!(csv_report.kana_rows >= 5);
            assert_eq!(csv_report.pitch_rows, 2);

            let reviews_csv = fs::read_to_string(&csv_report.reviews_path)?;
            assert!(reviews_csv.contains("水") && reviews_csv.contains("みず"));
            let kana_csv = fs::read_to_string(&csv_report.kana_confusion_path)?;
            assert!(kana_csv.contains("の"));

            let bundle = export::export_db_to_json(&db, &json_path)?;
            assert_eq!(bundle.review_history.len(), 2);
            let json_text = fs::read_to_string(&json_path)?;
            assert!(json_text.contains("みず"));
        }

        // 8. Reset all progress clears reviews/FSRS/kana/streaks while preserving imported deck & exclusions.
        {
            let mut db = KotodamaDb::open(&db_path)?;
            let fresh_streak = db.reset_all_progress(DailyGoal::Cards(10))?;
            assert_eq!(fresh_streak.current_streak_days, 0);
            assert_eq!(fresh_streak.total_sessions, 0);
            assert!(db.list_review_logs(None)?.is_empty());
            assert!(db.get_fsrs_state(mizu_card.card_id)?.is_none());
            assert!(db.list_all_kana_stats()?.is_empty());
            assert_eq!(db.load_imported_cards("Core 2k")?.len(), 4);
            assert_eq!(
                db.load_deck_workspace_metadata()?
                    .excluded_count_for_deck("Core 2k"),
                2
            );
        }

        Ok(())
    }

    #[test]
    fn e2e_error_paths_never_panic_on_missing_files_bad_schemas_offline_or_unplugged_audio()
    -> Result<()> {
        let dir = TempDir::new()?;

        // 1. Missing and corrupt Anki collection files.
        let missing_collection = dir.path().join("missing.anki2");
        assert!(reader::inspect_local_collection(&missing_collection, dir.path()).is_err());

        let corrupt_collection = dir.path().join("corrupt.anki2");
        fs::write(&corrupt_collection, b"definitely-not-a-sqlite-file")?;
        assert!(reader::inspect_local_collection(&corrupt_collection, dir.path()).is_err());

        // 2. Changed/unexpected SQLite schema missing Anki tables.
        let bad_schema_collection = dir.path().join("bad_schema.anki2");
        {
            let conn = Connection::open(&bad_schema_collection)?;
            conn.execute_batch("CREATE TABLE unrelated (id INTEGER PRIMARY KEY, name TEXT);")?;
        }
        assert!(reader::inspect_local_collection(&bad_schema_collection, dir.path()).is_err());

        // 3. Missing and corrupt audio files in decoder & validator.
        let media_dir = dir.path().join("collection.media");
        fs::create_dir_all(&media_dir)?;
        let corrupt_audio = media_dir.join("broken.wav");
        fs::write(&corrupt_audio, b"RIFF0000BROKEN")?;
        assert!(playback::decode_audio_file(&media_dir.join("does_not_exist.wav")).is_err());
        assert!(playback::decode_audio_file(&corrupt_audio).is_err());

        let mut cards = vec![AnkiCard {
            card_id: 1,
            note_id: 2,
            deck_name: "Test".to_string(),
            word: "水".to_string(),
            kana: "みず".to_string(),
            sentence: None,
            sentence_kana: None,
            word_audio: "broken.wav".to_string(),
            word_audio_sha256: None,
            sentence_audio: Some("absent.wav".to_string()),
            sentence_audio_sha256: None,
            anki_queue: AnkiCard::LEARNED_QUEUE,
            audio_issues: Vec::new(),
            last_pitch_error_percent: None,
        }];
        let audio_report = validator::validate_deck_cards(&mut cards, &media_dir);
        assert_eq!(audio_report.flagged_cards, 1);
        assert!(
            cards[0]
                .audio_issues
                .iter()
                .any(|issue| matches!(issue, AudioQualityIssue::DecodeFailed { .. }))
        );
        assert!(cards[0].audio_issues.contains(&AudioQualityIssue::MissingFile));

        // 4. Offline phoneme model check and failed download against closed loopback port.
        let empty_cache = dir.path().join("models").join("hubert");
        assert_eq!(
            model_manager::inspect_cached_model(&empty_cache),
            PhonemeModelStatus::NotDownloaded
        );
        let closed_listener = TcpListener::bind("127.0.0.1:0")?;
        let closed_port = closed_listener.local_addr()?.port();
        drop(closed_listener);
        let handle = Arc::new(ModelDownloadHandle::new());
        let offline_res = model_manager::download_model_from_base_url(
            &format!("http://127.0.0.1:{closed_port}"),
            &empty_cache,
            Some(handle.as_ref()),
        );
        assert!(offline_res.is_err());

        // 5. Missing/unplugged microphone device & invalid VAD configuration.
        assert!(MicMonitorHandle::start(Some("NoSuchMic_Phase9"), 0.02, 1.0).is_err());
        let invalid_vad = VadConfig {
            rms_threshold: 0.0,
            input_gain: 1.0,
            trailing_silence_ms: 800,
            frame_ms: 20,
            padding_ms: 150,
            auto_stop: true,
            max_duration_ms: 10_000,
        };
        assert!(RecordingSession::start(None, invalid_vad).is_err());

        // 6. Malformed CTC logits dimension mismatch fails cleanly.
        assert!(
            CtcLogitsMatrix::new(2, 3, vec![0.0; 4], vec!["PAD".to_string(); 3], 0).is_err()
        );
        let tiny_matrix =
            CtcLogitsMatrix::new(1, 2, vec![1.0, 2.0], vec!["PAD".to_string(), "a".to_string()], 0)?;
        assert!(
            mora::score_ctc_logits_for_morae(
                99,
                "あいう",
                &tiny_matrix,
                Utc::now(),
                "stub",
            )
            .is_err()
        );

        Ok(())
    }

    #[test]
    fn embedded_window_icon_and_settings_are_valid() {
        let icon = super::load_window_icon();
        assert!(icon.is_some(), "embedded 128x128 PNG icon should decode");

        if let Some(decoded) = icon {
            let (rgba, size) = decoded.into_raw();
            assert_eq!(size.width, 128);
            assert_eq!(size.height, 128);
            assert_eq!(rgba.len(), 128 * 128 * 4);
        }

        let settings = super::build_window_settings();
        assert_eq!(settings.size, iced::Size::new(1080.0, 720.0));
        assert!(settings.icon.is_some());

        #[cfg(target_os = "linux")]
        assert_eq!(settings.platform_specific.application_id, "kotodama");
    }
}
