// SPDX-License-Identifier: MPL-2.0

use std::f32::consts::TAU;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use tempfile::TempDir;
use tokio::sync::Mutex;

use kotodama_core::anki::validator::compute_file_sha256;
use kotodama_core::models::{
    AnkiCard, DeckAudioReport, DeckConfig, DeckSource, FieldMapping, PairRequest, PairResponse,
    PairingQrPayload, ReviewSyncRequest, SYNC_PROTOCOL_VERSION,
};
use kotodama_core::scoring::fsrs_bridge::FsrsScheduler;
use kotodama_core::storage::db::KotodamaDb;
use kotodama_core::sync::protocol::{build_sync_manifest, process_review_sync};

use crate::types::{
    FfiFocusedPracticeKind, FfiLearningStage, FfiMoraChartCategory, FfiThemeMode,
};
use crate::{
    KotodamaEngine, compute_mic_level_snapshot, kotodama_version, parse_pairing_qr,
    segment_kana_morae,
};

const BANNED_JARGON: [&str; 9] = [
    "BYOR",
    "HVPT",
    "Ear-First Gate",
    "Teaching Intro",
    "Perception Drill",
    "Ceiling-Bounded",
    "FSRS",
    "VAD speech threshold",
    "exemplars",
];

fn assert_plain_english(text: &str) {
    let lower = text.to_ascii_lowercase();
    for term in BANNED_JARGON {
        assert!(
            !lower.contains(&term.to_ascii_lowercase()),
            "Found banned internal term '{term}' in FFI output: {text}"
        );
    }
}

fn write_pitch_wav(
    path: &Path,
    sample_rate: u32,
    duration_ms: u64,
    start_hz: f32,
    end_hz: f32,
) -> anyhow::Result<()> {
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

    let mut phase = 0.0_f32;
    for frame in 0..total_frames {
        let progress = frame as f32 / total_frames.max(1) as f32;
        let hz = start_hz + (end_hz - start_hz) * progress;
        phase += TAU * hz / sample_rate as f32;
        let sample = phase.sin() * 0.45;
        let pcm = (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16;
        bytes.extend_from_slice(&pcm.to_le_bytes());
    }

    fs::write(path, bytes)?;
    Ok(())
}

fn synth_sine_pcm(sample_rate: u32, duration_ms: u64, start_hz: f32, end_hz: f32) -> Vec<f32> {
    let total_frames = (u64::from(sample_rate) * duration_ms / 1000) as usize;
    let mut out = Vec::with_capacity(total_frames);
    let mut phase = 0.0_f32;
    for frame in 0..total_frames {
        let progress = frame as f32 / total_frames.max(1) as f32;
        let hz = start_hz + (end_hz - start_hz) * progress;
        phase += TAU * hz / sample_rate as f32;
        out.push(phase.sin() * 0.4);
    }
    out
}

fn seed_card(
    id: i64,
    word: &str,
    kana: &str,
    sentence: Option<(&str, &str)>,
    word_audio: &str,
    word_sha: &str,
    sent_audio: Option<(&str, &str)>,
) -> AnkiCard {
    AnkiCard {
        card_id: id,
        note_id: id * 10,
        deck_name: "Core 2k".to_string(),
        word: word.to_string(),
        kana: kana.to_string(),
        sentence: sentence.map(|(s, _)| s.to_string()),
        sentence_kana: sentence.map(|(_, k)| k.to_string()),
        word_audio: word_audio.to_string(),
        word_audio_sha256: Some(word_sha.to_string()),
        sentence_audio: sent_audio.map(|(a, _)| a.to_string()),
        sentence_audio_sha256: sent_audio.map(|(_, sha)| sha.to_string()),
        anki_queue: AnkiCard::LEARNED_QUEUE,
        audio_issues: Vec::new(),
        last_pitch_error_percent: None,
        phonetic_profile: None,
    }
}

struct MockServerState {
    db: KotodamaDb,
    media_dir: std::path::PathBuf,
}

#[test]
fn top_level_helpers_validate_qr_mic_levels_and_morae() -> anyhow::Result<()> {
    assert!(!kotodama_version().is_empty());
    assert_eq!(segment_kana_morae("しゃしん".to_string()), vec!["しゃ", "し", "ん"]);

    let snap = compute_mic_level_snapshot(vec![0.05; 320], 0.025);
    assert!(snap.speech_detected);
    assert!(!snap.clipping);
    assert!(snap.rms > 0.04);

    let qr = PairingQrPayload {
        v: SYNC_PROTOCOL_VERSION,
        host: "192.168.1.10".to_string(),
        port: 48721,
        token: "tok-123".to_string(),
        device_id: "host-uuid".to_string(),
        host_name: "Desktop".to_string(),
    };
    let parsed = parse_pairing_qr(qr.to_qr_string()?)?;
    assert_eq!(parsed.host, "192.168.1.10");
    assert_eq!(parsed.port, 48721);
    assert_eq!(parsed.token, "tok-123");

    assert!(parse_pairing_qr("{bad json}".to_string()).is_err());
    Ok(())
}

#[test]
fn learn_library_exposes_six_lessons_106_morae_without_jargon() -> anyhow::Result<()> {
    let dir = TempDir::new()?;
    let engine = KotodamaEngine::new(
        dir.path().join("data").display().to_string(),
        dir.path().join("cache").display().to_string(),
    )?;

    let lessons = engine.list_micro_lessons();
    assert_eq!(lessons.len(), 6);
    for lesson in &lessons {
        assert_plain_english(&lesson.title);
        assert_plain_english(&lesson.subtitle);
        assert_plain_english(&lesson.summary);
        for sec in &lesson.sections {
            assert_plain_english(&sec.heading);
            assert_plain_english(&sec.body);
        }
    }

    let all_morae = engine.list_mora_chart(None);
    assert_eq!(all_morae.len(), 106);
    assert_eq!(
        engine
            .list_mora_chart(Some(FfiMoraChartCategory::SpecialMorae))
            .len(),
        3
    );
    for entry in &all_morae {
        assert_plain_english(&entry.articulation);
        assert_plain_english(&entry.english_trap);
        assert_plain_english(&entry.allophones_and_variations);
    }
    Ok(())
}

#[test]
fn end_to_end_lan_sync_lessons_scoring_settings_and_resets() -> anyhow::Result<()> {
    let host_dir = TempDir::new()?;
    let mobile_dir = TempDir::new()?;
    let media_dir = host_dir.path().join("media");
    fs::create_dir_all(&media_dir)?;

    let words = [
        (1, "桜", "さくら", Some(("桜が咲いた。", "さくらがさいた。")), 180.0, 240.0),
        (2, "朝日", "あさひ", Some(("朝日が昇る。", "あさひがのぼる。")), 250.0, 140.0),
        (3, "心", "こころ", Some(("心が温かい。", "こころがあたたかい。")), 160.0, 220.0),
        (4, "眼鏡", "めがね", None, 240.0, 150.0),
        (5, "切手", "きって", Some(("切手を貼る。", "きってをは。")), 170.0, 220.0),
        (6, "先生", "せんせい", Some(("先生に聞く。", "せんせいにきく。")), 180.0, 230.0),
    ];

    let mut host_db = KotodamaDb::open(&host_dir.path().join("host.db"))?;
    let mut cards = Vec::new();
    for (id, word, kana, sent, f0_a, f0_b) in &words {
        let word_name = format!("word_{id}.wav");
        let word_path = media_dir.join(&word_name);
        write_pitch_wav(&word_path, 16_000, 650, *f0_a, *f0_b)?;
        let word_sha = compute_file_sha256(&word_path)?;

        let sent_info = if let Some((s, _)) = sent {
            let s_name = format!("sent_{id}.wav");
            let s_path = media_dir.join(&s_name);
            write_pitch_wav(&s_path, 16_000, 1_100, *f0_a, *f0_b)?;
            let s_sha = compute_file_sha256(&s_path)?;
            let _ = s;
            Some((s_name, s_sha))
        } else {
            None
        };

        cards.push(seed_card(
            *id,
            word,
            kana,
            *sent,
            &word_name,
            &word_sha,
            sent_info.as_ref().map(|(n, s)| (n.as_str(), s.as_str())),
        ));
    }

    let deck_cfg = DeckConfig {
        deck_name: "Core 2k".to_string(),
        source: DeckSource::LocalCollection {
            collection_path: host_dir.path().join("collection.anki2"),
            media_dir: media_dir.clone(),
        },
        field_mapping: FieldMapping {
            word_field: "Word".to_string(),
            kana_field: "Kana".to_string(),
            sentence_field: Some("Sentence".to_string()),
            sentence_kana_field: Some("SentenceKana".to_string()),
            word_audio_field: "Audio".to_string(),
            sentence_audio_field: Some("SentenceAudio".to_string()),
        },
        last_synced_at: Some(Utc::now()),
        flagged_audio_count: 0,
    };
    host_db.sync_imported_deck(&deck_cfg, &cards, &DeckAudioReport::default())?;
    let host_device_id = host_db.device_id()?;

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    let shared = Arc::new(Mutex::new(MockServerState {
        db: host_db,
        media_dir: media_dir.clone(),
    }));

    let app = Router::new()
        .route(
            "/sync/pair",
            post(|Json(req): Json<PairRequest>| async move {
                Json(PairResponse {
                    protocol_version: SYNC_PROTOCOL_VERSION,
                    server_device_id: "host-uuid".to_string(),
                    host_name: "Desktop Test".to_string(),
                    auth_token: format!("bearer-{}", req.device_id),
                    paired_at: Utc::now(),
                })
            }),
        )
        .route(
            "/sync/manifest",
            get(|State(st): State<Arc<Mutex<MockServerState>>>| async move {
                let guard = st.lock().await;
                let manifest = build_sync_manifest(&guard.db, Some(&guard.media_dir), "Desktop Test")
                    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
                Ok::<_, StatusCode>(Json(manifest))
            }),
        )
        .route(
            "/sync/audio/{sha}",
            get(
                |AxumPath(sha): AxumPath<String>, State(st): State<Arc<Mutex<MockServerState>>>| async move {
                    let guard = st.lock().await;
                    let bytes = kotodama_core::sync::protocol::resolve_audio_bytes_by_sha256(
                        &guard.db,
                        Some(&guard.media_dir),
                        &sha,
                    )
                    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
                    .ok_or(StatusCode::NOT_FOUND)?;
                    Ok::<_, StatusCode>(bytes.1)
                },
            ),
        )
        .route(
            "/sync/reviews",
            post(
                |State(st): State<Arc<Mutex<MockServerState>>>, Json(req): Json<ReviewSyncRequest>| async move {
                    let mut guard = st.lock().await;
                    let scheduler = FsrsScheduler::default_scheduler()
                        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
                    let resp = process_review_sync(&mut guard.db, &req, &scheduler)
                        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
                    Ok::<_, StatusCode>(Json(resp))
                },
            ),
        )
        .with_state(Arc::clone(&shared));

    let addr = rt.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Ok::<_, anyhow::Error>(addr)
    })?;

    let engine = KotodamaEngine::new(
        mobile_dir.path().join("data").display().to_string(),
        mobile_dir.path().join("cache").display().to_string(),
    )?;

    let qr_json = PairingQrPayload {
        v: SYNC_PROTOCOL_VERSION,
        host: addr.ip().to_string(),
        port: addr.port(),
        token: "one-time-tok".to_string(),
        device_id: host_device_id,
        host_name: "Desktop Test".to_string(),
    }
    .to_qr_string()?;

    let paired = engine.pair_with_qr_json(qr_json, "Pixel 8".to_string())?;
    assert_eq!(paired.host_name, "Desktop Test");
    assert!(engine.get_paired_host()?.is_some());

    let sync_summary = engine.sync_with_host()?;
    assert_eq!(sync_summary.decks_synced, 1);
    assert_eq!(sync_summary.cards_synced, 6);
    assert!(sync_summary.audio_files_downloaded >= 6);

    let deck = engine
        .get_active_deck_summary()?
        .expect("active deck exists after sync");
    assert_eq!(deck.deck_name, "Core 2k");
    assert_eq!(deck.active_cards, 6);

    // Stage 1 daily lesson generation & banned-jargon check.
    let lesson = engine
        .generate_today_lesson()?
        .expect("daily lesson generated");
    assert!(!lesson.blocks.is_empty());
    assert_plain_english(&lesson.focus_label);
    for block in &lesson.blocks {
        assert_plain_english(&block.title);
        assert_plain_english(&block.subtitle);
        for item in &block.items {
            if let Some(t) = &item.teaching {
                assert_plain_english(&t.pattern_label);
                assert_plain_english(&t.listening_tip);
            }
        }
    }

    // Placement check unlocks Stage 2 speaking drills.
    let placement = engine
        .generate_placement_check()?
        .expect("placement check generated");
    assert_eq!(placement.blocks[0].items.len(), 4);
    let dash_unlocked = engine.complete_daily_lesson(1, true, true)?;
    assert!(dash_unlocked.production_unlocked);
    assert_eq!(dash_unlocked.current_stage, FfiLearningStage::WordPronunciation);
    assert_plain_english(&dash_unlocked.stage_unlock_hint);

    // Focused lessons across all 5 categories.
    for kind in [
        FfiFocusedPracticeKind::PitchListening,
        FfiFocusedPracticeKind::PitchAccent,
        FfiFocusedPracticeKind::MoraRhythm,
        FfiFocusedPracticeKind::SentenceShadowing,
        FfiFocusedPracticeKind::WeakestKana,
    ] {
        let focused = engine.generate_focused_lesson(kind)?;
        assert!(focused.is_some(), "focused lesson {kind:?} should generate");
    }

    // Reference audio decoding (1.0x and 0.75x) + speaking evaluation (pitch fallback when ONNX absent).
    let ref_normal = engine.load_item_reference_audio(1, false, None, None, false)?;
    let ref_slow = engine.load_item_reference_audio(1, false, None, None, true)?;
    assert!(ref_slow.duration_ms > ref_normal.duration_ms);

    let user_pcm = synth_sine_pcm(16_000, 650, 260.0, 120.0); // deliberate opposite contour -> low score & A/B replay
    let eval = engine.evaluate_speaking_take(
        1,
        false,
        None,
        None,
        user_pcm,
        false,
        "production.heiban".to_string(),
        true,
    )?;
    assert!(eval.pitch_accuracy_percent.is_some());
    assert!(!eval.actual_timing_contour.reference_st.is_empty());
    assert!(!eval.aligned_contour.reference_st.is_empty());
    assert!(eval.ab_replay_audio.is_some());

    // Complete daily lesson updates streak with singular/plural grammar.
    let after_lesson = engine.complete_daily_lesson(4, false, false)?;
    assert_eq!(after_lesson.current_streak_days, 1);
    assert_eq!(after_lesson.streak_label, "1 day");
    assert_eq!(after_lesson.today_progress_label, "1 lesson today");

    // Push speaking reviews back to desktop host!
    let sync_back = engine.sync_with_host()?;
    assert!(sync_back.reviews_uploaded >= 1);

    // Learn deck examples lookup.
    let examples = engine.find_deck_examples_for_mora("さ".to_string(), 5)?;
    assert!(!examples.is_empty());
    let ex_audio = engine.load_example_audio(examples[0].card_id, false, false)?;
    assert!(!ex_audio.samples.is_empty());

    // Settings update & persistence.
    let mut settings = engine.get_settings()?;
    settings.theme_mode = FfiThemeMode::Dark;
    settings.mic_input_gain = 1.75;
    settings.auto_play_ab_on_miss = false;
    let saved_settings = engine.update_settings(settings)?;
    assert_eq!(saved_settings.theme_mode, FfiThemeMode::Dark);
    assert!((saved_settings.mic_input_gain - 1.75).abs() < 0.01);
    assert!(!saved_settings.auto_play_ab_on_miss);

    // Exports work cleanly.
    let json_path = mobile_dir.path().join("export.json");
    let _ = engine.export_progress_json(json_path.display().to_string())?;
    assert!(json_path.is_file());
    let csv_paths =
        engine.export_progress_csv(mobile_dir.path().join("csv").display().to_string())?;
    assert_eq!(csv_paths.len(), 3);

    // Progress reset keeps synced deck while clearing progress.
    let after_reset = engine.reset_progress()?;
    assert_eq!(after_reset.total_reviews, 0);
    assert_eq!(after_reset.streak_label, "0 days");
    assert!(engine.get_active_deck_summary()?.is_some());

    // Factory reset clears synced deck and pairing.
    engine.factory_reset(false)?;
    assert!(engine.get_active_deck_summary()?.is_none());
    assert!(engine.get_paired_host()?.is_none());

    Ok(())
}
