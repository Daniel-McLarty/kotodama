// SPDX-License-Identifier: MPL-2.0

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

const CURRENT_SCHEMA_VERSION: &str = "7";

const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS sync_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS app_settings (
    setting_key TEXT PRIMARY KEY,
    value_json TEXT NOT NULL,
    updated_at_ms INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS daily_streak (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    current_streak_days INTEGER NOT NULL DEFAULT 0,
    longest_streak_days INTEGER NOT NULL DEFAULT 0,
    total_sessions INTEGER NOT NULL DEFAULT 0,
    cards_practiced_today INTEGER NOT NULL DEFAULT 0,
    minutes_practiced_today INTEGER NOT NULL DEFAULT 0,
    last_practice_date TEXT,
    daily_goal_kind TEXT NOT NULL DEFAULT 'Lessons',
    daily_goal_value INTEGER NOT NULL DEFAULT 1,
    lessons_completed_today INTEGER NOT NULL DEFAULT 0,
    updated_at_ms INTEGER NOT NULL DEFAULT 0
);

INSERT OR IGNORE INTO daily_streak (
    id,
    current_streak_days,
    longest_streak_days,
    total_sessions,
    cards_practiced_today,
    minutes_practiced_today,
    last_practice_date,
    daily_goal_kind,
    daily_goal_value
) VALUES (1, 0, 0, 0, 0, 0, NULL, 'Lessons', 1);

CREATE TABLE IF NOT EXISTS fsrs_card_states (
    card_id INTEGER PRIMARY KEY,
    stability REAL NOT NULL,
    stability_fast REAL NOT NULL DEFAULT 0.0,
    difficulty REAL NOT NULL,
    elapsed_days INTEGER NOT NULL,
    scheduled_days INTEGER NOT NULL,
    reps INTEGER NOT NULL,
    lapses INTEGER NOT NULL,
    due_at TEXT NOT NULL,
    last_reviewed_at TEXT,
    last_rating TEXT
);

CREATE INDEX IF NOT EXISTS idx_fsrs_due_at ON fsrs_card_states (due_at);

CREATE TABLE IF NOT EXISTS review_logs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    event_id TEXT,
    device_id TEXT,
    card_id INTEGER NOT NULL,
    deck_name TEXT NOT NULL,
    word TEXT NOT NULL,
    kana TEXT NOT NULL,
    practice_mode TEXT NOT NULL,
    mora_accuracy_percent REAL,
    pitch_error_percent REAL,
    dtw_distance REAL,
    combined_score_percent REAL NOT NULL,
    recommended_rating TEXT NOT NULL,
    applied_rating TEXT NOT NULL,
    was_manual_override INTEGER NOT NULL,
    duration_ms INTEGER NOT NULL,
    reviewed_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_review_logs_card_id ON review_logs (card_id);
CREATE INDEX IF NOT EXISTS idx_review_logs_reviewed_at ON review_logs (reviewed_at);
CREATE INDEX IF NOT EXISTS idx_review_logs_deck_name ON review_logs (deck_name);

CREATE TABLE IF NOT EXISTS mora_attempts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    event_id TEXT,
    device_id TEXT,
    review_id INTEGER REFERENCES review_logs(id) ON DELETE CASCADE,
    review_event_id TEXT,
    card_id INTEGER NOT NULL,
    expected_kana TEXT NOT NULL,
    heard_kana TEXT,
    is_correct INTEGER NOT NULL,
    confidence REAL NOT NULL,
    recorded_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_mora_attempts_expected ON mora_attempts (expected_kana);

CREATE TABLE IF NOT EXISTS kana_confusion_counts (
    expected_kana TEXT NOT NULL,
    heard_label TEXT NOT NULL,
    count INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (expected_kana, heard_label)
);

CREATE TABLE IF NOT EXISTS deck_configs (
    deck_name TEXT PRIMARY KEY,
    source_json TEXT NOT NULL,
    field_mapping_json TEXT NOT NULL,
    last_synced_at TEXT,
    flagged_audio_count INTEGER NOT NULL DEFAULT 0,
    is_active INTEGER NOT NULL DEFAULT 0,
    audio_report_json TEXT,
    updated_at_ms INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS deck_field_mappings (
    deck_name TEXT PRIMARY KEY,
    field_mapping_json TEXT NOT NULL,
    updated_at_ms INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS imported_cards (
    deck_name TEXT NOT NULL,
    card_id INTEGER NOT NULL,
    note_id INTEGER NOT NULL,
    word TEXT NOT NULL,
    kana TEXT NOT NULL,
    sentence TEXT,
    sentence_kana TEXT,
    word_audio TEXT NOT NULL,
    sentence_audio TEXT,
    audio_sha256 TEXT,
    sentence_audio_sha256 TEXT,
    anki_queue INTEGER NOT NULL DEFAULT 2,
    audio_issues_json TEXT NOT NULL DEFAULT '[]',
    updated_at_ms INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (deck_name, card_id)
);

CREATE INDEX IF NOT EXISTS idx_imported_cards_deck_name ON imported_cards (deck_name);

CREATE TABLE IF NOT EXISTS excluded_cards (
    deck_name TEXT NOT NULL,
    card_id INTEGER NOT NULL,
    display_label TEXT NOT NULL DEFAULT '',
    exclusion_reason TEXT NOT NULL DEFAULT '',
    updated_at_ms INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (deck_name, card_id)
);

CREATE TABLE IF NOT EXISTS reference_audio_verifications (
    audio_sha256 TEXT NOT NULL,
    canonical_target_key TEXT NOT NULL,
    passed INTEGER NOT NULL,
    mora_accuracy_percent REAL,
    pitch_matched INTEGER,
    issues_json TEXT NOT NULL DEFAULT '[]',
    reference_realization_json TEXT,
    pitch_contrast_st REAL,
    verified_at TEXT NOT NULL,
    PRIMARY KEY (audio_sha256, canonical_target_key)
);

CREATE TABLE IF NOT EXISTS audio_file_cache (
    file_path TEXT PRIMARY KEY,
    file_size INTEGER NOT NULL,
    modified_secs INTEGER NOT NULL,
    modified_nanos INTEGER NOT NULL,
    audio_sha256 TEXT NOT NULL,
    issues_json TEXT NOT NULL DEFAULT '[]'
);

CREATE TABLE IF NOT EXISTS paired_devices (
    device_id TEXT PRIMARY KEY,
    device_name TEXT NOT NULL,
    token_hash TEXT NOT NULL UNIQUE,
    paired_at TEXT NOT NULL,
    last_synced_at TEXT,
    revoked_at TEXT
);

CREATE INDEX IF NOT EXISTS idx_paired_devices_token_hash ON paired_devices (token_hash);

CREATE TABLE IF NOT EXISTS skill_mastery (
    skill_key TEXT PRIMARY KEY,
    mastery_percent REAL NOT NULL DEFAULT 0.0,
    attempts INTEGER NOT NULL DEFAULT 0,
    correct_count INTEGER NOT NULL DEFAULT 0,
    updated_at_ms INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS learner_profile_state (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    sentence_length_ceiling INTEGER NOT NULL DEFAULT 8,
    recent_sentence_scores_json TEXT NOT NULL DEFAULT '[]',
    placement_tested_out INTEGER NOT NULL DEFAULT 0,
    updated_at_ms INTEGER NOT NULL DEFAULT 0
);

INSERT OR IGNORE INTO learner_profile_state (
    id,
    sentence_length_ceiling,
    recent_sentence_scores_json,
    placement_tested_out,
    updated_at_ms
) VALUES (1, 8, '[]', 0, 0);

CREATE TABLE IF NOT EXISTS byor_corpus_index (
    deck_name TEXT NOT NULL,
    card_id INTEGER NOT NULL,
    word TEXT NOT NULL,
    canonical_kana TEXT NOT NULL,
    pitch_pattern TEXT NOT NULL,
    mora_count INTEGER NOT NULL,
    has_particle_context INTEGER NOT NULL DEFAULT 0,
    is_heavy_initial INTEGER NOT NULL DEFAULT 0,
    sentence_mora_count INTEGER,
    hazards_json TEXT NOT NULL DEFAULT '[]',
    last_practiced_at_ms INTEGER NOT NULL DEFAULT 0,
    practice_count INTEGER NOT NULL DEFAULT 0,
    pitch_contrast_st REAL,
    particle_surface TEXT,
    phrase_slice_start_ms REAL,
    phrase_slice_end_ms REAL,
    PRIMARY KEY (deck_name, card_id)
);

CREATE INDEX IF NOT EXISTS idx_byor_corpus_pattern ON byor_corpus_index (deck_name, pitch_pattern);
"#;

pub(super) fn configure_and_migrate(conn: &mut Connection) -> Result<()> {
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;",
    )
    .context("Failed to configure SQLite pragmas")?;

    conn.execute_batch(SCHEMA_SQL)
        .context("Failed to initialize Kotodama SQLite schema")?;

    ensure_column_exists(
        conn,
        "fsrs_card_states",
        "stability_fast",
        "ALTER TABLE fsrs_card_states ADD COLUMN stability_fast REAL NOT NULL DEFAULT 0.0",
    )?;
    ensure_column_exists(
        conn,
        "imported_cards",
        "sentence_kana",
        "ALTER TABLE imported_cards ADD COLUMN sentence_kana TEXT",
    )?;
    ensure_column_exists(
        conn,
        "imported_cards",
        "audio_sha256",
        "ALTER TABLE imported_cards ADD COLUMN audio_sha256 TEXT",
    )?;
    ensure_column_exists(
        conn,
        "imported_cards",
        "sentence_audio_sha256",
        "ALTER TABLE imported_cards ADD COLUMN sentence_audio_sha256 TEXT",
    )?;
    ensure_column_exists(
        conn,
        "imported_cards",
        "updated_at_ms",
        "ALTER TABLE imported_cards ADD COLUMN updated_at_ms INTEGER NOT NULL DEFAULT 0",
    )?;
    ensure_column_exists(
        conn,
        "imported_cards",
        "deleted",
        "ALTER TABLE imported_cards ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0",
    )?;

    ensure_column_exists(
        conn,
        "review_logs",
        "event_id",
        "ALTER TABLE review_logs ADD COLUMN event_id TEXT",
    )?;
    ensure_column_exists(
        conn,
        "review_logs",
        "device_id",
        "ALTER TABLE review_logs ADD COLUMN device_id TEXT",
    )?;

    ensure_column_exists(
        conn,
        "mora_attempts",
        "event_id",
        "ALTER TABLE mora_attempts ADD COLUMN event_id TEXT",
    )?;
    ensure_column_exists(
        conn,
        "mora_attempts",
        "device_id",
        "ALTER TABLE mora_attempts ADD COLUMN device_id TEXT",
    )?;
    ensure_column_exists(
        conn,
        "mora_attempts",
        "review_event_id",
        "ALTER TABLE mora_attempts ADD COLUMN review_event_id TEXT",
    )?;

    ensure_column_exists(
        conn,
        "deck_configs",
        "updated_at_ms",
        "ALTER TABLE deck_configs ADD COLUMN updated_at_ms INTEGER NOT NULL DEFAULT 0",
    )?;
    ensure_column_exists(
        conn,
        "deck_configs",
        "deleted",
        "ALTER TABLE deck_configs ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0",
    )?;

    ensure_column_exists(
        conn,
        "deck_field_mappings",
        "updated_at_ms",
        "ALTER TABLE deck_field_mappings ADD COLUMN updated_at_ms INTEGER NOT NULL DEFAULT 0",
    )?;
    ensure_column_exists(
        conn,
        "deck_field_mappings",
        "deleted",
        "ALTER TABLE deck_field_mappings ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0",
    )?;

    ensure_column_exists(
        conn,
        "excluded_cards",
        "exclusion_reason",
        "ALTER TABLE excluded_cards ADD COLUMN exclusion_reason TEXT NOT NULL DEFAULT ''",
    )?;
    ensure_column_exists(
        conn,
        "excluded_cards",
        "updated_at_ms",
        "ALTER TABLE excluded_cards ADD COLUMN updated_at_ms INTEGER NOT NULL DEFAULT 0",
    )?;
    ensure_column_exists(
        conn,
        "excluded_cards",
        "deleted",
        "ALTER TABLE excluded_cards ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0",
    )?;

    ensure_column_exists(
        conn,
        "daily_streak",
        "lessons_completed_today",
        "ALTER TABLE daily_streak ADD COLUMN lessons_completed_today INTEGER NOT NULL DEFAULT 0",
    )?;
    ensure_column_exists(
        conn,
        "daily_streak",
        "updated_at_ms",
        "ALTER TABLE daily_streak ADD COLUMN updated_at_ms INTEGER NOT NULL DEFAULT 0",
    )?;

    ensure_column_exists(
        conn,
        "reference_audio_verifications",
        "reference_realization_json",
        "ALTER TABLE reference_audio_verifications ADD COLUMN reference_realization_json TEXT",
    )?;
    ensure_column_exists(
        conn,
        "reference_audio_verifications",
        "pitch_contrast_st",
        "ALTER TABLE reference_audio_verifications ADD COLUMN pitch_contrast_st REAL",
    )?;
    ensure_column_exists(
        conn,
        "byor_corpus_index",
        "pitch_contrast_st",
        "ALTER TABLE byor_corpus_index ADD COLUMN pitch_contrast_st REAL",
    )?;
    ensure_column_exists(
        conn,
        "byor_corpus_index",
        "particle_surface",
        "ALTER TABLE byor_corpus_index ADD COLUMN particle_surface TEXT",
    )?;
    ensure_column_exists(
        conn,
        "byor_corpus_index",
        "phrase_slice_start_ms",
        "ALTER TABLE byor_corpus_index ADD COLUMN phrase_slice_start_ms REAL",
    )?;
    ensure_column_exists(
        conn,
        "byor_corpus_index",
        "phrase_slice_end_ms",
        "ALTER TABLE byor_corpus_index ADD COLUMN phrase_slice_end_ms REAL",
    )?;

    let local_device_id = ensure_device_id(conn)?;
    backfill_sync_identifiers(conn, &local_device_id)?;

    conn.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_review_logs_event_id ON review_logs (event_id);
         CREATE UNIQUE INDEX IF NOT EXISTS idx_mora_attempts_event_id ON mora_attempts (event_id);
         CREATE INDEX IF NOT EXISTS idx_mora_attempts_review_event_id ON mora_attempts (review_event_id);
         CREATE INDEX IF NOT EXISTS idx_imported_cards_audio_sha256 ON imported_cards (audio_sha256);",
    )
    .context("Failed to create sync-safe SQLite indexes")?;

    conn.execute(
        "INSERT OR REPLACE INTO sync_meta (key, value) VALUES ('schema_version', ?1)",
        params![CURRENT_SCHEMA_VERSION],
    )
    .context("Failed to record schema_version in sync_meta")?;
    conn.execute_batch("PRAGMA user_version = 5;")
        .context("Failed to update SQLite user_version")?;

    Ok(())
}

pub(super) fn read_device_id_conn(conn: &Connection) -> Result<String> {
    let device_id: Option<String> = conn
        .query_row(
            "SELECT value FROM sync_meta WHERE key = 'device_id'",
            [],
            |row| row.get(0),
        )
        .optional()
        .context("Failed to query device_id from sync_meta")?;
    device_id
        .filter(|value| !value.trim().is_empty())
        .context("sync_meta is missing a persisted device_id")
}

fn ensure_device_id(conn: &Connection) -> Result<String> {
    let generated = Uuid::new_v4().to_string();
    conn.execute(
        "INSERT OR IGNORE INTO sync_meta (key, value) VALUES ('device_id', ?1)",
        params![generated],
    )
    .context("Failed to initialize local device_id in sync_meta")?;
    read_device_id_conn(conn)
}

fn ensure_column_exists(
    conn: &Connection,
    table: &str,
    column: &str,
    alter_sql: &str,
) -> Result<()> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .with_context(|| format!("Failed to inspect {table} columns"))?;
    let columns = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .with_context(|| format!("Failed to read {table} column names"))?
        .collect::<std::result::Result<Vec<_>, _>>()
        .with_context(|| format!("Failed to collect {table} column names"))?;

    if !columns.iter().any(|col| col == column) {
        conn.execute(alter_sql, [])
            .with_context(|| format!("Failed to add {column} column to {table}"))?;
    }
    Ok(())
}

fn backfill_sync_identifiers(conn: &mut Connection, local_device_id: &str) -> Result<()> {
    let tx = conn
        .transaction()
        .context("Failed to start sync identifier backfill transaction")?;

    {
        let mut select_missing = tx
            .prepare("SELECT id FROM review_logs WHERE event_id IS NULL OR TRIM(event_id) = ''")
            .context("Failed to prepare legacy review_logs event_id query")?;
        let missing_ids = select_missing
            .query_map([], |row| row.get::<_, i64>(0))
            .context("Failed to query legacy review_logs rows")?
            .collect::<std::result::Result<Vec<_>, _>>()
            .context("Failed to collect legacy review_logs row IDs")?;

        let mut update_event = tx
            .prepare("UPDATE review_logs SET event_id = ?1 WHERE id = ?2")
            .context("Failed to prepare review_logs event_id backfill")?;
        for row_id in missing_ids {
            let uuid = Uuid::new_v4().to_string();
            update_event
                .execute(params![uuid, row_id])
                .with_context(|| format!("Failed to backfill event_id for review {row_id}"))?;
        }
    }

    tx.execute(
        "UPDATE review_logs SET device_id = ?1 WHERE device_id IS NULL OR TRIM(device_id) = ''",
        params![local_device_id],
    )
    .context("Failed to backfill device_id on legacy review_logs rows")?;

    {
        let mut select_missing = tx
            .prepare("SELECT id FROM mora_attempts WHERE event_id IS NULL OR TRIM(event_id) = ''")
            .context("Failed to prepare legacy mora_attempts event_id query")?;
        let missing_ids = select_missing
            .query_map([], |row| row.get::<_, i64>(0))
            .context("Failed to query legacy mora_attempts rows")?
            .collect::<std::result::Result<Vec<_>, _>>()
            .context("Failed to collect legacy mora_attempts row IDs")?;

        let mut update_event = tx
            .prepare("UPDATE mora_attempts SET event_id = ?1 WHERE id = ?2")
            .context("Failed to prepare mora_attempts event_id backfill")?;
        for row_id in missing_ids {
            let uuid = Uuid::new_v4().to_string();
            update_event
                .execute(params![uuid, row_id])
                .with_context(|| format!("Failed to backfill event_id for attempt {row_id}"))?;
        }
    }

    tx.execute(
        "UPDATE mora_attempts SET device_id = ?1 WHERE device_id IS NULL OR TRIM(device_id) = ''",
        params![local_device_id],
    )
    .context("Failed to backfill device_id on legacy mora_attempts rows")?;

    tx.execute(
        "UPDATE mora_attempts
         SET review_event_id = (
             SELECT event_id FROM review_logs WHERE review_logs.id = mora_attempts.review_id
         )
         WHERE review_event_id IS NULL AND review_id IS NOT NULL",
        [],
    )
    .context("Failed to backfill review_event_id on legacy mora_attempts rows")?;

    tx.commit()
        .context("Failed to commit sync identifier backfill transaction")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use anyhow::Result;
    use rusqlite::Connection;
    use tempfile::tempdir;

    use super::*;
    use crate::storage::db::KotodamaDb;

    fn table_columns(conn: &Connection, table: &str) -> Result<HashSet<String>> {
        let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
        let cols = stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<std::result::Result<HashSet<_>, _>>()?;
        Ok(cols)
    }

    #[test]
    fn legacy_v113_schema_migrates_and_backfills_sync_identifiers_idempotently() -> Result<()> {
        let dir = tempdir()?;
        let db_path = dir.path().join("legacy_v113.db");

        {
            let conn = Connection::open(&db_path)?;
            conn.execute_batch(
                "
                CREATE TABLE daily_streak (
                    id INTEGER PRIMARY KEY CHECK (id = 1),
                    current_streak_days INTEGER NOT NULL DEFAULT 0,
                    longest_streak_days INTEGER NOT NULL DEFAULT 0,
                    total_sessions INTEGER NOT NULL DEFAULT 0,
                    cards_practiced_today INTEGER NOT NULL DEFAULT 0,
                    minutes_practiced_today INTEGER NOT NULL DEFAULT 0,
                    last_practice_date TEXT,
                    daily_goal_kind TEXT NOT NULL DEFAULT 'Cards',
                    daily_goal_value INTEGER NOT NULL DEFAULT 10
                );
                INSERT INTO daily_streak (id, current_streak_days, longest_streak_days, total_sessions)
                VALUES (1, 3, 5, 12);

                CREATE TABLE fsrs_card_states (
                    card_id INTEGER PRIMARY KEY,
                    stability REAL NOT NULL,
                    difficulty REAL NOT NULL,
                    elapsed_days INTEGER NOT NULL,
                    scheduled_days INTEGER NOT NULL,
                    reps INTEGER NOT NULL,
                    lapses INTEGER NOT NULL,
                    due_at TEXT NOT NULL,
                    last_reviewed_at TEXT,
                    last_rating TEXT
                );

                CREATE TABLE review_logs (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    card_id INTEGER NOT NULL,
                    deck_name TEXT NOT NULL,
                    word TEXT NOT NULL,
                    kana TEXT NOT NULL,
                    practice_mode TEXT NOT NULL,
                    mora_accuracy_percent REAL,
                    pitch_error_percent REAL,
                    dtw_distance REAL,
                    combined_score_percent REAL NOT NULL,
                    recommended_rating TEXT NOT NULL,
                    applied_rating TEXT NOT NULL,
                    was_manual_override INTEGER NOT NULL,
                    duration_ms INTEGER NOT NULL,
                    reviewed_at TEXT NOT NULL
                );
                INSERT INTO review_logs (
                    id, card_id, deck_name, word, kana, practice_mode,
                    mora_accuracy_percent, pitch_error_percent, dtw_distance,
                    combined_score_percent, recommended_rating, applied_rating,
                    was_manual_override, duration_ms, reviewed_at
                ) VALUES
                    (1, 101, 'Core 2k', '水', 'みず', 'CombinedShadowing', 95.0, 8.0, 0.4, 93.5, 'Easy', 'Easy', 0, 1400, '2026-12-01T10:00:00Z'),
                    (2, 102, 'Core 2k', '靴', 'くつ', 'MoraPurity', 80.0, NULL, NULL, 80.0, 'Good', 'Good', 0, 1100, '2026-12-02T11:00:00Z');

                CREATE TABLE mora_attempts (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    review_id INTEGER REFERENCES review_logs(id) ON DELETE CASCADE,
                    card_id INTEGER NOT NULL,
                    expected_kana TEXT NOT NULL,
                    heard_kana TEXT,
                    is_correct INTEGER NOT NULL,
                    confidence REAL NOT NULL,
                    recorded_at TEXT NOT NULL
                );
                INSERT INTO mora_attempts (review_id, card_id, expected_kana, heard_kana, is_correct, confidence, recorded_at)
                VALUES
                    (1, 101, 'み', 'み', 1, 0.96, '2026-12-01T10:00:00Z'),
                    (2, 102, 'つ', 'す', 0, 0.42, '2026-12-02T11:00:00Z');

                CREATE TABLE deck_configs (
                    deck_name TEXT PRIMARY KEY,
                    source_json TEXT NOT NULL,
                    field_mapping_json TEXT NOT NULL,
                    last_synced_at TEXT,
                    flagged_audio_count INTEGER NOT NULL DEFAULT 0,
                    is_active INTEGER NOT NULL DEFAULT 0,
                    audio_report_json TEXT
                );

                CREATE TABLE deck_field_mappings (
                    deck_name TEXT PRIMARY KEY,
                    field_mapping_json TEXT NOT NULL
                );

                CREATE TABLE imported_cards (
                    deck_name TEXT NOT NULL,
                    card_id INTEGER NOT NULL,
                    note_id INTEGER NOT NULL,
                    word TEXT NOT NULL,
                    kana TEXT NOT NULL,
                    sentence TEXT,
                    word_audio TEXT NOT NULL,
                    sentence_audio TEXT,
                    anki_queue INTEGER NOT NULL DEFAULT 2,
                    audio_issues_json TEXT NOT NULL DEFAULT '[]',
                    PRIMARY KEY (deck_name, card_id)
                );
                INSERT INTO imported_cards (
                    deck_name, card_id, note_id, word, kana, word_audio
                ) VALUES ('Core 2k', 101, 1001, '水', 'みず', 'mizu.mp3');

                CREATE TABLE excluded_cards (
                    deck_name TEXT NOT NULL,
                    card_id INTEGER NOT NULL,
                    display_label TEXT NOT NULL DEFAULT '',
                    PRIMARY KEY (deck_name, card_id)
                );
                INSERT INTO excluded_cards (deck_name, card_id, display_label)
                VALUES ('Core 2k', 102, '靴 (くつ)');
                ",
            )?;
        }

        let db = KotodamaDb::open(&db_path)?;
        let device_id = db.device_id()?;
        assert!(Uuid::parse_str(&device_id).is_ok());

        let reviews = db.list_review_logs(None)?;
        assert_eq!(reviews.len(), 2);
        let ev_ids: HashSet<String> = reviews
            .iter()
            .filter_map(|r| r.event_id.clone())
            .collect();
        assert_eq!(ev_ids.len(), 2);
        for review in &reviews {
            let eid = review
                .event_id
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("missing backfilled review event_id"))?;
            assert!(Uuid::parse_str(eid).is_ok());
            assert_eq!(review.device_id.as_deref(), Some(device_id.as_str()));
        }

        let imported = db.load_imported_cards("Core 2k")?;
        assert_eq!(imported.len(), 1);
        assert_eq!(imported[0].word_audio_sha256, None);
        assert_eq!(imported[0].sentence_audio_sha256, None);

        let workspace = db.load_deck_workspace_metadata()?;
        assert!(workspace.is_card_excluded("Core 2k", 102));
        drop(db);

        // Verify schema columns, indexes, review_event_id linkage, and idempotent reopen.
        {
            let conn = Connection::open(&db_path)?;
            assert!(table_columns(&conn, "review_logs")?.contains("event_id"));
            assert!(table_columns(&conn, "review_logs")?.contains("device_id"));
            assert!(table_columns(&conn, "mora_attempts")?.contains("event_id"));
            assert!(table_columns(&conn, "mora_attempts")?.contains("review_event_id"));
            assert!(table_columns(&conn, "imported_cards")?.contains("audio_sha256"));
            assert!(table_columns(&conn, "imported_cards")?.contains("sentence_audio_sha256"));
            assert!(table_columns(&conn, "imported_cards")?.contains("deleted"));
            assert!(table_columns(&conn, "excluded_cards")?.contains("updated_at_ms"));
            assert!(table_columns(&conn, "excluded_cards")?.contains("exclusion_reason"));
            assert!(table_columns(&conn, "reference_audio_verifications")?.contains("issues_json"));
            assert!(table_columns(&conn, "reference_audio_verifications")?.contains("reference_realization_json"));
            assert!(table_columns(&conn, "reference_audio_verifications")?.contains("pitch_contrast_st"));
            assert!(table_columns(&conn, "audio_file_cache")?.contains("audio_sha256"));
            assert!(table_columns(&conn, "app_settings")?.contains("value_json"));
            assert!(table_columns(&conn, "paired_devices")?.contains("token_hash"));
            assert!(table_columns(&conn, "paired_devices")?.contains("revoked_at"));
            assert!(table_columns(&conn, "daily_streak")?.contains("lessons_completed_today"));
            assert!(table_columns(&conn, "skill_mastery")?.contains("mastery_percent"));
            assert!(table_columns(&conn, "learner_profile_state")?.contains("sentence_length_ceiling"));
            assert!(table_columns(&conn, "byor_corpus_index")?.contains("pitch_pattern"));
            assert!(table_columns(&conn, "byor_corpus_index")?.contains("pitch_contrast_st"));
            assert!(table_columns(&conn, "byor_corpus_index")?.contains("particle_surface"));
            assert!(table_columns(&conn, "byor_corpus_index")?.contains("phrase_slice_start_ms"));
            assert!(table_columns(&conn, "byor_corpus_index")?.contains("phrase_slice_end_ms"));
            let schema_version: String = conn.query_row(
                "SELECT value FROM sync_meta WHERE key = 'schema_version'",
                [],
                |row| row.get(0),
            )?;
            assert_eq!(schema_version, "7");

            let linked_count: i64 = conn.query_row(
                "SELECT COUNT(*)
                 FROM mora_attempts m
                 JOIN review_logs r ON r.id = m.review_id
                 WHERE m.review_event_id = r.event_id AND m.event_id IS NOT NULL",
                [],
                |row| row.get(0),
            )?;
            assert_eq!(linked_count, 2);
        }

        let reopened = KotodamaDb::open(&db_path)?;
        assert_eq!(reopened.device_id()?, device_id);
        let reopened_reviews = reopened.list_review_logs(None)?;
        assert_eq!(reopened_reviews, reviews);
        Ok(())
    }
}
