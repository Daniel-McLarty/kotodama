// SPDX-License-Identifier: MPL-2.0

mod byor_corpus;
mod migrations;
mod skill_profile;
mod sync;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use anyhow::{Context, Result};
use chrono::{DateTime, Local, NaiveDate, SecondsFormat, Utc};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use uuid::Uuid;

use crate::models::{
    AnkiCard, AudioQualityIssue, CachedAudioFileValidation, CardPitchSummary, DailyAccuracyPoint,
    DailyGoal, DailyStreak, DashboardSnapshot, DeckAudioReport, DeckConfig, DeckSource,
    DeckSyncReport, DeckWorkspaceConfig, ExportBundle, FieldMapping, FsrsCardState, FsrsRating,
    KanaStats, MoraAttempt, PitchErrorLogEntry, PracticeMode, ReferenceRealization,
    ReferenceVerificationRecord, ReviewLogEntry,
};

/// Local SQLite store managing independent FSRS scheduling, streaks, review history, and kana stats.
pub struct KotodamaDb {
    pub(super) conn: Connection,
}

impl KotodamaDb {
    /// Opens or creates a file-backed Kotodama SQLite database at `path` and ensures schema readiness.
    pub fn open(path: &Path) -> Result<Self> {
        super::ensure_parent_dir(path, "database")?;

        let mut conn = Connection::open(path)
            .with_context(|| format!("Failed to open Kotodama database at {}", path.display()))?;
        migrations::configure_and_migrate(&mut conn)?;
        Ok(Self { conn })
    }

    /// Opens an isolated in-memory Kotodama SQLite database with the full schema initialized.
    pub fn open_in_memory() -> Result<Self> {
        let mut conn = Connection::open_in_memory()
            .context("Failed to open in-memory Kotodama SQLite database")?;
        migrations::configure_and_migrate(&mut conn)?;
        Ok(Self { conn })
    }

    /// Returns the persistent client-generated device UUID stored in `sync_meta`.
    pub fn device_id(&self) -> Result<String> {
        migrations::read_device_id_conn(&self.conn)
    }

    /// Loads the raw persisted [`DailyStreak`] row without reconciling against a calendar date.
    pub fn load_daily_streak(&self) -> Result<DailyStreak> {
        load_daily_streak_conn(&self.conn)
    }

    /// Loads the persisted [`DailyStreak`] reconciled against `today` without mutating SQLite.
    pub fn load_daily_streak_for_date(&self, today: NaiveDate) -> Result<DailyStreak> {
        let mut streak = load_daily_streak_conn(&self.conn)?;
        streak.refresh_for_date(today);
        Ok(streak)
    }

    /// Reconciles persisted daily goal and streak counters against `today`, saving changes to SQLite.
    pub fn reconcile_daily_streak_for_date(&self, today: NaiveDate) -> Result<DailyStreak> {
        let mut streak = load_daily_streak_conn(&self.conn)?;
        if streak.refresh_for_date(today) {
            save_daily_streak_conn(&self.conn, &streak)?;
        }
        Ok(streak)
    }

    /// Persists the given [`DailyStreak`] record in SQLite.
    pub fn save_daily_streak(&self, streak: &DailyStreak) -> Result<()> {
        save_daily_streak_conn(&self.conn, streak)
    }

    /// Persists active deck configuration, saved field mappings, and excluded card IDs in SQLite.
    pub fn save_deck_workspace_metadata(&mut self, workspace: &DeckWorkspaceConfig) -> Result<()> {
        let now_ms = now_millis();
        let tx = self
            .conn
            .transaction()
            .context("Failed to start SQLite transaction for deck workspace metadata")?;

        let active_name = workspace
            .active_deck
            .as_ref()
            .map(|deck| deck.deck_name.as_str());
        if let Some(name) = active_name {
            tx.execute(
                "UPDATE deck_configs
                 SET is_active = 0, updated_at_ms = ?1
                 WHERE is_active = 1 AND deck_name != ?2",
                params![now_ms, name],
            )
            .context("Failed to clear previous active deck flag in SQLite")?;
        } else {
            tx.execute(
                "UPDATE deck_configs SET is_active = 0, updated_at_ms = ?1 WHERE is_active = 1",
                params![now_ms],
            )
            .context("Failed to clear active deck flag in SQLite")?;
        }

        if let Some(active) = &workspace.active_deck {
            active.validate()?;
            upsert_deck_config_tx(&tx, active, None, false, now_ms)?;
            upsert_field_mapping_tx(&tx, &active.deck_name, &active.field_mapping, now_ms)?;
        }

        for (deck_name, mapping) in &workspace.saved_mappings {
            upsert_field_mapping_tx(&tx, deck_name, mapping, now_ms)?;
        }

        sync_excluded_cards_tombstones_tx(&tx, workspace, now_ms)?;

        tx.commit()
            .context("Failed to commit deck workspace metadata transaction")?;
        Ok(())
    }

    /// Loads active deck configuration, per-deck field mappings, and card exclusions from SQLite.
    pub fn load_deck_workspace_metadata(&self) -> Result<DeckWorkspaceConfig> {
        let active_deck = self
            .conn
            .query_row(
                "SELECT deck_name, source_json, field_mapping_json, last_synced_at, flagged_audio_count
                 FROM deck_configs
                 WHERE is_active = 1 AND deleted = 0
                 LIMIT 1",
                [],
                |row| {
                    let deck_name: String = row.get(0)?;
                    let source_json: String = row.get(1)?;
                    let mapping_json: String = row.get(2)?;
                    let last_synced_raw: Option<String> = row.get(3)?;
                    let flagged_audio_count =
                        usize::try_from(row.get::<_, i64>(4)?).unwrap_or(0);
                    Ok((
                        deck_name,
                        source_json,
                        mapping_json,
                        last_synced_raw,
                        flagged_audio_count,
                    ))
                },
            )
            .optional()
            .context("Failed to load active deck configuration from SQLite")?
            .map(
                |(deck_name, source_json, mapping_json, last_synced_raw, flagged_audio_count)| -> Result<DeckConfig> {
                    let source: DeckSource = serde_json::from_str(&source_json).with_context(|| {
                        format!("Failed to parse DeckSource JSON for '{deck_name}'")
                    })?;
                    let field_mapping: FieldMapping =
                        serde_json::from_str(&mapping_json).with_context(|| {
                            format!("Failed to parse FieldMapping JSON for '{deck_name}'")
                        })?;
                    let last_synced_at = last_synced_raw
                        .as_deref()
                        .map(parse_utc)
                        .transpose()?;
                    Ok(DeckConfig {
                        deck_name,
                        source,
                        field_mapping,
                        last_synced_at,
                        flagged_audio_count,
                    })
                },
            )
            .transpose()?;

        let mut mapping_stmt = self
            .conn
            .prepare(
                "SELECT deck_name, field_mapping_json
                 FROM deck_field_mappings
                 WHERE deleted = 0
                 ORDER BY deck_name ASC",
            )
            .context("Failed to prepare deck_field_mappings query")?;
        let mapping_rows = mapping_stmt
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .context("Failed to query deck_field_mappings")?;
        let mut saved_mappings = BTreeMap::new();
        for row in mapping_rows {
            let (deck_name, mapping_json) =
                row.context("Failed to read deck_field_mappings row")?;
            let mapping: FieldMapping = serde_json::from_str(&mapping_json).with_context(|| {
                format!("Failed to parse saved field mapping for deck '{deck_name}'")
            })?;
            saved_mappings.insert(deck_name, mapping);
        }

        let mut excluded_stmt = self
            .conn
            .prepare(
                "SELECT deck_name, card_id, display_label, exclusion_reason
                 FROM excluded_cards
                 WHERE deleted = 0
                 ORDER BY deck_name ASC, card_id ASC",
            )
            .context("Failed to prepare excluded_cards query")?;
        let excluded_rows = excluded_stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .context("Failed to query excluded_cards")?;
        let mut excluded_card_ids: BTreeMap<String, std::collections::BTreeSet<i64>> = BTreeMap::new();
        let mut excluded_card_labels: BTreeMap<i64, String> = BTreeMap::new();
        let mut excluded_card_reasons: BTreeMap<i64, String> = BTreeMap::new();
        for row in excluded_rows {
            let (deck_name, card_id, display_label, exclusion_reason) =
                row.context("Failed to read excluded_cards row")?;
            excluded_card_ids
                .entry(deck_name)
                .or_default()
                .insert(card_id);
            if !display_label.trim().is_empty() {
                excluded_card_labels.insert(card_id, display_label);
            }
            if !exclusion_reason.trim().is_empty() {
                excluded_card_reasons.insert(card_id, exclusion_reason);
            }
        }

        Ok(DeckWorkspaceConfig {
            active_deck,
            saved_mappings,
            excluded_card_ids,
            excluded_card_labels,
            excluded_card_reasons,
        })
    }

    /// Loads the persisted [`DeckAudioReport`] for the currently active deck, if recorded.
    pub fn load_active_deck_audio_report(&self) -> Result<Option<DeckAudioReport>> {
        let raw_opt: Option<Option<String>> = self
            .conn
            .query_row(
                "SELECT audio_report_json
                 FROM deck_configs
                 WHERE is_active = 1 AND deleted = 0
                 LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()
            .context("Failed to query active deck audio report from SQLite")?;

        match raw_opt.flatten() {
            Some(raw) if !raw.trim().is_empty() => serde_json::from_str(&raw)
                .context("Failed to parse persisted DeckAudioReport JSON")
                .map(Some),
            _ => Ok(None),
        }
    }

    /// Looks up a cached [`ReferenceVerificationRecord`] by `(audio_sha256, canonical_target_key)`.
    pub fn get_reference_verification(
        &self,
        audio_sha256: &str,
        canonical_target_key: &str,
    ) -> Result<Option<ReferenceVerificationRecord>> {
        let row = self
            .conn
            .query_row(
                "SELECT audio_sha256, canonical_target_key, passed, mora_accuracy_percent,
                        pitch_matched, issues_json, reference_realization_json, pitch_contrast_st,
                        verified_at
                 FROM reference_audio_verifications
                 WHERE audio_sha256 = ?1 AND canonical_target_key = ?2",
                params![audio_sha256, canonical_target_key],
                |r| {
                    let sha: String = r.get(0)?;
                    let key: String = r.get(1)?;
                    let passed = r.get::<_, i64>(2)? != 0;
                    let mora_acc = r.get::<_, Option<f64>>(3)?.map(|v| v as f32);
                    let pitch_matched = r.get::<_, Option<i64>>(4)?.map(|v| v != 0);
                    let issues_json: String = r.get(5)?;
                    let realization_json: Option<String> = r.get(6)?;
                    let pitch_contrast_st = r.get::<_, Option<f64>>(7)?.map(|v| v as f32);
                    let verified_raw: String = r.get(8)?;
                    Ok((
                        sha,
                        key,
                        passed,
                        mora_acc,
                        pitch_matched,
                        issues_json,
                        realization_json,
                        pitch_contrast_st,
                        verified_raw,
                    ))
                },
            )
            .optional()
            .context("Failed to query reference_audio_verifications")?;

        row.map(
            |(
                sha,
                key,
                passed,
                mora_accuracy_percent,
                pitch_matched,
                issues_json,
                realization_json,
                pitch_contrast_st,
                verified_raw,
            )| {
                let issues: Vec<AudioQualityIssue> =
                    serde_json::from_str(&issues_json).unwrap_or_default();
                let reference_realization: Option<ReferenceRealization> = realization_json
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .and_then(|s| serde_json::from_str(s).ok());
                let verified_at = parse_utc(&verified_raw)?;
                Ok(ReferenceVerificationRecord {
                    audio_sha256: sha,
                    canonical_target_key: key,
                    passed,
                    mora_accuracy_percent,
                    pitch_matched,
                    issues,
                    reference_realization,
                    pitch_contrast_st,
                    verified_at,
                })
            },
        )
        .transpose()
    }

    /// Persists or updates a [`ReferenceVerificationRecord`] in SQLite.
    pub fn upsert_reference_verification(
        &self,
        record: &ReferenceVerificationRecord,
    ) -> Result<()> {
        let issues_json = serde_json::to_string(&record.issues)
            .context("Failed to serialize ReferenceVerificationRecord issues")?;
        let realization_json = record
            .reference_realization
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .context("Failed to serialize ReferenceRealization")?;
        let pitch_int: Option<i64> = record.pitch_matched.map(i64::from);
        let mora_f64: Option<f64> = record.mora_accuracy_percent.map(f64::from);
        let contrast_f64: Option<f64> = record.pitch_contrast_st.map(f64::from);
        self.conn
            .execute(
                "INSERT INTO reference_audio_verifications (
                     audio_sha256, canonical_target_key, passed, mora_accuracy_percent,
                     pitch_matched, issues_json, reference_realization_json, pitch_contrast_st,
                     verified_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(audio_sha256, canonical_target_key) DO UPDATE SET
                     passed = excluded.passed,
                     mora_accuracy_percent = excluded.mora_accuracy_percent,
                     pitch_matched = excluded.pitch_matched,
                     issues_json = excluded.issues_json,
                     reference_realization_json = excluded.reference_realization_json,
                     pitch_contrast_st = COALESCE(excluded.pitch_contrast_st, reference_audio_verifications.pitch_contrast_st),
                     verified_at = excluded.verified_at",
                params![
                    record.audio_sha256,
                    record.canonical_target_key,
                    i64::from(record.passed),
                    mora_f64,
                    pitch_int,
                    issues_json,
                    realization_json,
                    contrast_f64,
                    format_utc(record.verified_at),
                ],
            )
            .context("Failed to upsert reference_audio_verifications row")?;
        Ok(())
    }

    /// Loads cached file-level audio validation metadata keyed by `file_path`.
    pub fn load_audio_file_cache(&self) -> Result<HashMap<String, CachedAudioFileValidation>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT file_path, file_size, modified_secs, modified_nanos, audio_sha256, issues_json
                 FROM audio_file_cache",
            )
            .context("Failed to prepare audio_file_cache query")?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    u64::try_from(row.get::<_, i64>(1)?).unwrap_or(0),
                    row.get::<_, i64>(2)?,
                    u32::try_from(row.get::<_, i64>(3)?).unwrap_or(0),
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                ))
            })
            .context("Failed to query audio_file_cache")?;

        let mut map = HashMap::new();
        for row in rows {
            let (file_path, file_size, modified_secs, modified_nanos, audio_sha256, issues_json) =
                row.context("Failed to read audio_file_cache row")?;
            let issues: Vec<AudioQualityIssue> =
                serde_json::from_str(&issues_json).unwrap_or_default();
            map.insert(
                file_path.clone(),
                CachedAudioFileValidation {
                    file_path,
                    file_size,
                    modified_secs,
                    modified_nanos,
                    audio_sha256,
                    issues,
                },
            );
        }
        Ok(map)
    }

    /// Non-destructively auto-excludes failed reference cards while respecting manual restores (`deleted = 1`)
    /// unless the card's audio/content changed (`force_recheck_card_ids`).
    pub fn apply_canonical_auto_exclusions(
        &mut self,
        deck_name: &str,
        failures: &[(i64, String, String)],
        force_recheck_card_ids: &HashSet<i64>,
    ) -> Result<usize> {
        if failures.is_empty() {
            return Ok(0);
        }
        let now_ms = now_millis();
        let tx = self
            .conn
            .transaction()
            .context("Failed to start canonical auto-exclusion transaction")?;

        let mut existing: HashMap<i64, (bool, String)> = HashMap::new();
        {
            let mut stmt = tx
                .prepare(
                    "SELECT card_id, deleted, exclusion_reason
                     FROM excluded_cards
                     WHERE deck_name = ?1",
                )
                .context("Failed to prepare excluded_cards lookup for auto-exclusion")?;
            let rows = stmt
                .query_map(params![deck_name], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)? != 0,
                        row.get::<_, String>(2)?,
                    ))
                })
                .context("Failed to query excluded_cards for auto-exclusion")?;
            for row in rows {
                let (cid, deleted, reason) = row.context("Failed to read excluded_cards row")?;
                existing.insert(cid, (deleted, reason));
            }
        }

        let mut upsert_stmt = tx
            .prepare(
                "INSERT INTO excluded_cards (
                     deck_name, card_id, display_label, exclusion_reason, updated_at_ms, deleted
                 ) VALUES (?1, ?2, ?3, ?4, ?5, 0)
                 ON CONFLICT(deck_name, card_id) DO UPDATE SET
                     display_label = excluded.display_label,
                     exclusion_reason = excluded.exclusion_reason,
                     updated_at_ms = excluded.updated_at_ms,
                     deleted = 0",
            )
            .context("Failed to prepare canonical auto-exclusion upsert")?;

        let mut applied = 0_usize;
        for (card_id, display_label, reason) in failures {
            match existing.get(card_id) {
                Some((true, _)) if !force_recheck_card_ids.contains(card_id) => {
                    // User manually restored this unchanged card; do not re-exclude.
                    continue;
                }
                Some((false, prev_reason)) if prev_reason == reason => {
                    continue;
                }
                _ => {
                    upsert_stmt
                        .execute(params![deck_name, card_id, display_label, reason, now_ms])
                        .with_context(|| {
                            format!("Failed to auto-exclude card {card_id} in deck '{deck_name}'")
                        })?;
                    applied = applied.saturating_add(1);
                }
            }
        }
        drop(upsert_stmt);
        tx.commit()
            .context("Failed to commit canonical auto-exclusion transaction")?;
        Ok(applied)
    }

    /// Loads persisted learned [`AnkiCard`] rows for `deck_name`, hydrated with latest pitch errors.
    pub fn load_imported_cards(&self, deck_name: &str) -> Result<Vec<AnkiCard>> {
        let latest_pitch = self.latest_pitch_errors_by_card()?;
        load_imported_cards_conn(&self.conn, deck_name, &latest_pitch)
    }

    /// Incrementally syncs `incoming_cards` and `config` into SQLite while preserving FSRS states,
    /// review history, kana stats, and per-deck card exclusions.
    pub fn sync_imported_deck(
        &mut self,
        config: &DeckConfig,
        incoming_cards: &[AnkiCard],
        audio_report: &DeckAudioReport,
    ) -> Result<DeckSyncReport> {
        self.sync_imported_deck_with_audio_cache(config, incoming_cards, audio_report, &[])
    }

    /// Incrementally syncs `incoming_cards`, `config`, and `new_audio_cache` inside a single SQLite
    /// transaction while preserving FSRS states, review history, kana stats, and per-deck exclusions.
    pub fn sync_imported_deck_with_audio_cache(
        &mut self,
        config: &DeckConfig,
        incoming_cards: &[AnkiCard],
        audio_report: &DeckAudioReport,
        new_audio_cache: &[CachedAudioFileValidation],
    ) -> Result<DeckSyncReport> {
        config.validate()?;
        let now_ms = now_millis();

        let tx = self
            .conn
            .transaction()
            .context("Failed to start incremental deck sync SQLite transaction")?;

        let existing_cards: HashMap<i64, AnkiCard> =
            load_imported_cards_conn(&tx, &config.deck_name, &BTreeMap::new())?
                .into_iter()
                .map(|card| (card.card_id, card))
                .collect();

        let preserved_exclusions = usize::try_from(
            tx.query_row(
                "SELECT COUNT(*) FROM excluded_cards WHERE deck_name = ?1 AND deleted = 0",
                params![config.deck_name],
                |row| row.get::<_, i64>(0),
            )
            .context("Failed to count preserved deck exclusions")?,
        )
        .unwrap_or(0);

        let preserved_fsrs_states = usize::try_from(
            tx.query_row("SELECT COUNT(*) FROM fsrs_card_states", [], |row| {
                row.get::<_, i64>(0)
            })
            .context("Failed to count preserved FSRS card states")?,
        )
        .unwrap_or(0);

        let mut deduplicated_incoming: BTreeMap<i64, &AnkiCard> = BTreeMap::new();
        for card in incoming_cards {
            deduplicated_incoming.insert(card.card_id, card);
        }

        let mut added_cards = 0_usize;
        let mut updated_cards = 0_usize;

        {
            let mut upsert_card = tx
                .prepare(
                    "INSERT INTO imported_cards (
                         deck_name, card_id, note_id, word, kana, sentence, sentence_kana,
                         word_audio, sentence_audio, audio_sha256, sentence_audio_sha256,
                         anki_queue, audio_issues_json, updated_at_ms, deleted
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, 0)
                     ON CONFLICT(deck_name, card_id) DO UPDATE SET
                         note_id = excluded.note_id,
                         word = excluded.word,
                         kana = excluded.kana,
                         sentence = excluded.sentence,
                         sentence_kana = excluded.sentence_kana,
                         word_audio = excluded.word_audio,
                         sentence_audio = excluded.sentence_audio,
                         audio_sha256 = excluded.audio_sha256,
                         sentence_audio_sha256 = excluded.sentence_audio_sha256,
                         anki_queue = excluded.anki_queue,
                         audio_issues_json = excluded.audio_issues_json,
                         updated_at_ms = excluded.updated_at_ms,
                         deleted = 0",
                )
                .context("Failed to prepare imported_cards upsert statement")?;

            for (&card_id, card) in &deduplicated_incoming {
                let is_changed = match existing_cards.get(&card_id) {
                    None => {
                        added_cards = added_cards.saturating_add(1);
                        true
                    }
                    Some(prev) => imported_card_content_changed(prev, card),
                };

                if is_changed {
                    if existing_cards.contains_key(&card_id) {
                        updated_cards = updated_cards.saturating_add(1);
                    }
                    let issues_json = serde_json::to_string(&card.audio_issues)
                        .context("Failed to serialize card audio_issues JSON")?;
                    upsert_card
                        .execute(params![
                            config.deck_name,
                            card.card_id,
                            card.note_id,
                            card.word,
                            card.kana,
                            card.sentence.as_deref(),
                            card.sentence_kana.as_deref(),
                            card.word_audio,
                            card.sentence_audio.as_deref(),
                            card.word_audio_sha256.as_deref(),
                            card.sentence_audio_sha256.as_deref(),
                            i64::from(card.anki_queue),
                            issues_json,
                            now_ms,
                        ])
                        .with_context(|| {
                            format!(
                                "Failed to upsert imported card {} for deck '{}'",
                                card.card_id, config.deck_name
                            )
                        })?;
                }
            }
        }

        let mut removed_cards = 0_usize;
        {
            let mut tombstone_card = tx
                .prepare(
                    "UPDATE imported_cards
                     SET deleted = 1, updated_at_ms = ?1
                     WHERE deck_name = ?2 AND card_id = ?3 AND deleted = 0",
                )
                .context("Failed to prepare imported_cards tombstone statement")?;

            for existing_id in existing_cards.keys() {
                if !deduplicated_incoming.contains_key(existing_id) {
                    tombstone_card
                        .execute(params![now_ms, config.deck_name, existing_id])
                        .with_context(|| {
                            format!(
                                "Failed to tombstone removed Anki card {existing_id} from deck '{}'",
                                config.deck_name
                            )
                        })?;
                    removed_cards = removed_cards.saturating_add(1);
                }
            }
        }

        tx.execute(
            "UPDATE deck_configs SET is_active = 0, updated_at_ms = ?1 WHERE is_active = 1 AND deck_name != ?2",
            params![now_ms, config.deck_name],
        )
        .context("Failed to clear active deck flag during sync")?;
        upsert_deck_config_tx(&tx, config, Some(audio_report), true, now_ms)?;
        upsert_field_mapping_tx(&tx, &config.deck_name, &config.field_mapping, now_ms)?;

        if !new_audio_cache.is_empty() {
            let mut upsert_cache = tx
                .prepare(
                    "INSERT INTO audio_file_cache (
                         file_path, file_size, modified_secs, modified_nanos, audio_sha256, issues_json
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT(file_path) DO UPDATE SET
                         file_size = excluded.file_size,
                         modified_secs = excluded.modified_secs,
                         modified_nanos = excluded.modified_nanos,
                         audio_sha256 = excluded.audio_sha256,
                         issues_json = excluded.issues_json",
                )
                .context("Failed to prepare audio_file_cache upsert statement")?;
            for entry in new_audio_cache {
                let issues_json = serde_json::to_string(&entry.issues)
                    .context("Failed to serialize audio_file_cache issues JSON")?;
                upsert_cache
                    .execute(params![
                        entry.file_path,
                        i64::try_from(entry.file_size).unwrap_or(i64::MAX),
                        entry.modified_secs,
                        i64::from(entry.modified_nanos),
                        entry.audio_sha256,
                        issues_json,
                    ])
                    .with_context(|| {
                        format!("Failed to upsert audio_file_cache entry '{}'", entry.file_path)
                    })?;
            }
        }

        tx.commit()
            .context("Failed to commit incremental deck sync transaction")?;

        Ok(DeckSyncReport {
            deck_name: config.deck_name.clone(),
            added_cards,
            updated_cards,
            removed_cards,
            total_cards: deduplicated_incoming.len(),
            preserved_exclusions,
            preserved_fsrs_states,
            audio_report: audio_report.clone(),
        })
    }

    /// Records completed practice activity on `date` into the persisted [`DailyStreak`] row.
    pub fn record_practice_activity(
        &self,
        date: NaiveDate,
        cards_completed: u32,
        minutes_spent: u32,
        daily_goal: DailyGoal,
    ) -> Result<DailyStreak> {
        let mut streak = self.load_daily_streak()?;
        streak.daily_goal = daily_goal;
        streak.record_practice(date, cards_completed, minutes_spent);
        self.save_daily_streak(&streak)?;
        Ok(streak)
    }

    /// Fetches the persisted [`FsrsCardState`] for `card_id`, if any reviews exist.
    pub fn get_fsrs_state(&self, card_id: i64) -> Result<Option<FsrsCardState>> {
        let row = self
            .conn
            .query_row(
                "SELECT card_id, stability, stability_fast, difficulty, elapsed_days,
                        scheduled_days, reps, lapses, due_at, last_reviewed_at, last_rating
                 FROM fsrs_card_states
                 WHERE card_id = ?1",
                params![card_id],
                row_to_fsrs_state,
            )
            .optional()
            .with_context(|| format!("Failed to load FSRS state for card {card_id}"))?;

        row.transpose()
    }

    #[cfg(test)]
    fn upsert_fsrs_state(&self, state: &FsrsCardState) -> Result<()> {
        upsert_fsrs_state_conn(&self.conn, state)
    }

    fn list_fsrs_states(&self) -> Result<Vec<FsrsCardState>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT card_id, stability, stability_fast, difficulty, elapsed_days,
                        scheduled_days, reps, lapses, due_at, last_reviewed_at, last_rating
                 FROM fsrs_card_states
                 ORDER BY card_id ASC",
            )
            .context("Failed to prepare FSRS state listing query")?;

        let mut states = stmt
            .query_map([], row_to_fsrs_state)
            .context("Failed to query FSRS states")?
            .map(|res| {
                res.context("Failed to read FSRS state row")?
                    .context("Failed to parse FSRS state row")
            })
            .collect::<Result<Vec<_>>>()?;

        states.sort_by(|left, right| {
            left.due_at
                .cmp(&right.due_at)
                .then_with(|| left.card_id.cmp(&right.card_id))
        });
        Ok(states)
    }

    /// Orders candidate card IDs by due priority: overdue/due cards earliest first, then unseen cards.
    pub fn list_due_card_ids(
        &self,
        candidate_card_ids: &[i64],
        now: DateTime<Utc>,
    ) -> Result<Vec<i64>> {
        let states_by_id: HashMap<i64, FsrsCardState> = self
            .list_fsrs_states()?
            .into_iter()
            .map(|state| (state.card_id, state))
            .collect();

        let mut seen = HashSet::with_capacity(candidate_card_ids.len());
        let mut due_cards: Vec<(DateTime<Utc>, i64)> = Vec::new();
        let mut unseen_cards: Vec<i64> = Vec::new();

        for &card_id in candidate_card_ids {
            if !seen.insert(card_id) {
                continue;
            }
            match states_by_id.get(&card_id) {
                Some(state) => {
                    if state.is_due(now) {
                        due_cards.push((state.due_at, card_id));
                    }
                }
                None => unseen_cards.push(card_id),
            }
        }

        due_cards.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));

        let mut ordered = Vec::with_capacity(due_cards.len() + unseen_cards.len());
        ordered.extend(due_cards.into_iter().map(|(_, card_id)| card_id));
        ordered.extend(unseen_cards);
        Ok(ordered)
    }

    /// Lists due and unseen card IDs ordered by due timestamp and progressive difficulty for unseen cards.
    pub fn list_due_card_ids_curriculum(
        &self,
        cards: &[AnkiCard],
        candidate_card_ids: &[i64],
        now: DateTime<Utc>,
    ) -> Result<Vec<i64>> {
        let states_by_id: HashMap<i64, FsrsCardState> = self
            .list_fsrs_states()?
            .into_iter()
            .map(|state| (state.card_id, state))
            .collect();
        let difficulty_by_id: HashMap<i64, u16> = cards
            .iter()
            .map(|c| {
                (
                    c.card_id,
                    c.phonetic_profile
                        .as_ref()
                        .map_or(u16::MAX, |p| p.difficulty_score),
                )
            })
            .collect();

        let mut seen = HashSet::with_capacity(candidate_card_ids.len());
        let mut due_cards: Vec<(DateTime<Utc>, i64)> = Vec::new();
        let mut unseen_cards: Vec<(u16, i64)> = Vec::new();

        for &card_id in candidate_card_ids {
            if !seen.insert(card_id) {
                continue;
            }
            match states_by_id.get(&card_id) {
                Some(state) => {
                    if state.is_due(now) {
                        due_cards.push((state.due_at, card_id));
                    }
                }
                None => unseen_cards.push((
                    difficulty_by_id.get(&card_id).copied().unwrap_or(u16::MAX),
                    card_id,
                )),
            }
        }

        due_cards.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
        unseen_cards.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));

        let mut ordered = Vec::with_capacity(due_cards.len() + unseen_cards.len());
        ordered.extend(due_cards.into_iter().map(|(_, card_id)| card_id));
        ordered.extend(unseen_cards.into_iter().map(|(_, card_id)| card_id));
        Ok(ordered)
    }

    /// Counts total persisted review log entries in SQLite.
    pub fn count_review_logs(&self) -> Result<usize> {
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM review_logs", [], |row| row.get(0))?;
        Ok(count.max(0) as usize)
    }

    /// Lists review logs ordered chronologically from newest to oldest, optionally capped by `limit`.
    pub fn list_review_logs(&self, limit: Option<usize>) -> Result<Vec<ReviewLogEntry>> {
        let sql = "SELECT id, event_id, device_id, card_id, deck_name, word, kana, practice_mode,
                          mora_accuracy_percent, pitch_error_percent, dtw_distance,
                          combined_score_percent, recommended_rating, applied_rating,
                          was_manual_override, duration_ms, reviewed_at
                   FROM review_logs
                   ORDER BY reviewed_at DESC, id DESC";

        let mut stmt = self
            .conn
            .prepare(sql)
            .context("Failed to prepare review logs query")?;

        let mut logs = stmt
            .query_map([], row_to_review_log)
            .context("Failed to query review logs")?
            .map(|res| {
                res.context("Failed to read review log row")?
                    .context("Failed to parse review log row")
            })
            .collect::<Result<Vec<_>>>()?;

        logs.sort_by(|left, right| {
            right
                .reviewed_at
                .cmp(&left.reviewed_at)
                .then_with(|| right.id.cmp(&left.id))
        });

        if let Some(max_rows) = limit {
            logs.truncate(max_rows);
        }
        Ok(logs)
    }

    #[cfg(test)]
    fn list_card_pitch_history(&self, card_id: i64) -> Result<Vec<PitchErrorLogEntry>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, event_id, device_id, card_id, deck_name, word, kana, pitch_error_percent,
                        COALESCE(dtw_distance, 0.0), reviewed_at
                 FROM review_logs
                 WHERE card_id = ?1 AND pitch_error_percent IS NOT NULL
                 ORDER BY reviewed_at DESC, id DESC",
            )
            .with_context(|| format!("Failed to prepare pitch history query for card {card_id}"))?;

        let mut entries = stmt
            .query_map(params![card_id], row_to_pitch_log)
            .with_context(|| format!("Failed to query pitch history for card {card_id}"))?
            .map(|res| {
                res.context("Failed to read pitch error row")?
                    .context("Failed to parse pitch error row")
            })
            .collect::<Result<Vec<_>>>()?;

        entries.sort_by(|left, right| {
            right
                .reviewed_at
                .cmp(&left.reviewed_at)
                .then_with(|| right.review_id.cmp(&left.review_id))
        });
        Ok(entries)
    }

    fn list_pitch_error_logs(&self) -> Result<Vec<PitchErrorLogEntry>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, event_id, device_id, card_id, deck_name, word, kana, pitch_error_percent,
                        COALESCE(dtw_distance, 0.0), reviewed_at
                 FROM review_logs
                 WHERE pitch_error_percent IS NOT NULL
                 ORDER BY reviewed_at DESC, id DESC",
            )
            .context("Failed to prepare pitch error logs query")?;

        let mut entries = stmt
            .query_map([], row_to_pitch_log)
            .context("Failed to query pitch error logs")?
            .map(|res| {
                res.context("Failed to read pitch error row")?
                    .context("Failed to parse pitch error row")
            })
            .collect::<Result<Vec<_>>>()?;

        entries.sort_by(|left, right| {
            right
                .reviewed_at
                .cmp(&left.reviewed_at)
                .then_with(|| right.review_id.cmp(&left.review_id))
        });
        Ok(entries)
    }

    /// Returns each card's most recent pitch error percentage keyed by `card_id`.
    pub fn latest_pitch_errors_by_card(&self) -> Result<BTreeMap<i64, f32>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT card_id, pitch_error_percent
                 FROM review_logs
                 WHERE pitch_error_percent IS NOT NULL
                 ORDER BY reviewed_at ASC, id ASC",
            )
            .context("Failed to prepare latest pitch error query")?;

        let rows = stmt
            .query_map([], |row| {
                let card_id: i64 = row.get(0)?;
                let pitch_error_percent = row.get::<_, f64>(1)? as f32;
                Ok((card_id, pitch_error_percent))
            })
            .context("Failed to query latest pitch errors by card")?;

        let mut latest = BTreeMap::new();
        for row in rows {
            let (card_id, pitch_error_percent) =
                row.context("Failed to read latest pitch error row")?;
            latest.insert(card_id, pitch_error_percent);
        }
        Ok(latest)
    }

    #[cfg(test)]
    fn daily_accuracy_series(&self) -> Result<Vec<DailyAccuracyPoint>> {
        let reviews = self.list_review_logs(None)?;
        Ok(aggregate_daily_accuracy_series(&reviews))
    }

    #[cfg(test)]
    fn list_card_pitch_summaries(&self) -> Result<Vec<CardPitchSummary>> {
        let logs = self.list_pitch_error_logs()?;
        Ok(summarize_card_pitch_logs(&logs))
    }

    #[cfg(test)]
    fn load_dashboard_snapshot(&self) -> Result<DashboardSnapshot> {
        self.load_dashboard_snapshot_for_date(Local::now().date_naive())
    }

    /// Loads dashboard analytics while reconciling daily goal and streak counters against `today`.
    pub fn load_dashboard_snapshot_for_date(&self, today: NaiveDate) -> Result<DashboardSnapshot> {
        let streak = self.reconcile_daily_streak_for_date(today)?;
        let skill_profile = self.load_skill_profile()?;
        let reviews = self.list_review_logs(None)?;
        let kana_stats = self.list_all_kana_stats()?;
        let pitch_error_logs = self.list_pitch_error_logs()?;

        let daily_series = aggregate_daily_accuracy_series(&reviews);
        let card_pitch_summaries = summarize_card_pitch_logs(&pitch_error_logs);

        let mut mora_sum = 0.0_f64;
        let mut mora_count = 0_u64;
        let mut pitch_sum = 0.0_f64;
        let mut pitch_count = 0_u64;
        for entry in &reviews {
            if let Some(mora) = entry.mora_accuracy_percent {
                mora_sum += f64::from(mora);
                mora_count = mora_count.saturating_add(1);
            }
            if let Some(pitch) = entry.pitch_error_percent {
                pitch_sum += f64::from(pitch);
                pitch_count = pitch_count.saturating_add(1);
            }
        }

        Ok(DashboardSnapshot {
            streak,
            total_reviews: reviews.len() as u64,
            overall_mora_accuracy_percent: (mora_count > 0)
                .then_some((mora_sum / mora_count.max(1) as f64) as f32),
            overall_pitch_error_percent: (pitch_count > 0)
                .then_some((pitch_sum / pitch_count.max(1) as f64) as f32),
            tracked_kana_count: kana_stats.len(),
            daily_series,
            kana_stats,
            card_pitch_summaries,
            pitch_error_logs,
            skill_profile,
        })
    }

    #[cfg(test)]
    fn record_mora_attempts(
        &mut self,
        review_id: Option<i64>,
        attempts: &[MoraAttempt],
    ) -> Result<()> {
        if attempts.is_empty() {
            return Ok(());
        }
        let local_device_id = self.device_id()?;
        let tx = self
            .conn
            .transaction()
            .context("Failed to start SQLite transaction for mora attempts")?;
        record_mora_attempts_tx(&tx, review_id, None, attempts, &local_device_id)?;
        tx.commit()
            .context("Failed to commit mora attempts SQLite transaction")?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn get_kana_stats(&self, kana: &str) -> Result<Option<KanaStats>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT heard_label, count
                 FROM kana_confusion_counts
                 WHERE expected_kana = ?1",
            )
            .with_context(|| format!("Failed to prepare kana stats query for '{kana}'"))?;

        let rows = stmt
            .query_map(params![kana], |row| {
                let heard_label: String = row.get(0)?;
                let count = u64::try_from(row.get::<_, i64>(1)?).unwrap_or(0);
                Ok((heard_label, count))
            })
            .with_context(|| format!("Failed to query kana confusion counts for '{kana}'"))?
            .collect::<std::result::Result<Vec<_>, _>>()
            .with_context(|| format!("Failed to collect kana confusion rows for '{kana}'"))?;

        if rows.is_empty() {
            return Ok(None);
        }

        let mut stats = KanaStats::new(kana);
        for (heard_label, count) in rows {
            apply_confusion_row(&mut stats, heard_label, count);
        }

        Ok(Some(stats))
    }

    /// Lists all tracked kana clarity records sorted by lowest accuracy first for targeted drilling.
    pub fn list_all_kana_stats(&self) -> Result<Vec<KanaStats>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT expected_kana, heard_label, count
                 FROM kana_confusion_counts
                 ORDER BY expected_kana ASC",
            )
            .context("Failed to prepare full kana confusion query")?;

        let mut by_kana: BTreeMap<String, KanaStats> = BTreeMap::new();
        let rows = stmt
            .query_map([], |row| {
                let expected_kana: String = row.get(0)?;
                let heard_label: String = row.get(1)?;
                let count = u64::try_from(row.get::<_, i64>(2)?).unwrap_or(0);
                Ok((expected_kana, heard_label, count))
            })
            .context("Failed to query full kana confusion matrix")?;

        for row in rows {
            let (expected_kana, heard_label, count) =
                row.context("Failed to read kana confusion row")?;
            if let Some(stats) = by_kana.get_mut(&expected_kana) {
                apply_confusion_row(stats, heard_label, count);
            } else {
                let mut stats = KanaStats::new(&expected_kana);
                apply_confusion_row(&mut stats, heard_label, count);
                by_kana.insert(expected_kana, stats);
            }
        }

        let mut list: Vec<KanaStats> = by_kana.into_values().collect();
        list.sort_by(|left, right| {
            left.accuracy_percent()
                .total_cmp(&right.accuracy_percent())
                .then_with(|| right.total_attempts.cmp(&left.total_attempts))
                .then_with(|| left.kana.cmp(&right.kana))
        });
        Ok(list)
    }

    /// Commits a review log, its mora attempts, updated FSRS state, and daily streak in one transaction.
    pub fn commit_review_transaction(
        &mut self,
        review: &ReviewLogEntry,
        attempts: &[MoraAttempt],
        next_fsrs_state: &FsrsCardState,
        streak_date: NaiveDate,
        minutes_spent: u32,
        daily_goal: DailyGoal,
    ) -> Result<(i64, DailyStreak)> {
        let local_device_id = self.device_id()?;
        let tx = self
            .conn
            .transaction()
            .context("Failed to start atomic review commit transaction")?;

        let (review_id, review_event_id) = insert_review_log_conn(&tx, review, &local_device_id)?;
        record_mora_attempts_tx(
            &tx,
            Some(review_id),
            Some(review_event_id.as_str()),
            attempts,
            &local_device_id,
        )?;
        upsert_fsrs_state_conn(&tx, next_fsrs_state)?;

        let mut streak = load_daily_streak_conn(&tx)?;
        streak.daily_goal = daily_goal;
        streak.record_practice(streak_date, 1, minutes_spent);
        save_daily_streak_conn(&tx, &streak)?;

        tx.commit()
            .context("Failed to commit review SQLite transaction")?;
        Ok((review_id, streak))
    }

    /// Persists a graded speaking drill attempt and per-mora clarity data for Dashboard analytics
    /// without altering FSRS state or incrementing lesson-completion streaks.
    pub fn record_speaking_drill_analytics(
        &mut self,
        review: &ReviewLogEntry,
        attempts: &[MoraAttempt],
    ) -> Result<i64> {
        let local_device_id = self.device_id()?;
        let tx = self
            .conn
            .transaction()
            .context("Failed to start SQLite transaction for speaking analytics")?;

        let (review_id, review_event_id) = insert_review_log_conn(&tx, review, &local_device_id)?;
        record_mora_attempts_tx(
            &tx,
            Some(review_id),
            Some(review_event_id.as_str()),
            attempts,
            &local_device_id,
        )?;

        tx.commit()
            .context("Failed to commit speaking analytics SQLite transaction")?;
        Ok(review_id)
    }

    /// Resets all pronunciation streaks, FSRS schedules, review history, and kana stats while preserving connected decks and exclusions.
    pub fn reset_all_progress(&mut self, daily_goal: DailyGoal) -> Result<DailyStreak> {
        let tx = self
            .conn
            .transaction()
            .context("Failed to start progress reset SQLite transaction")?;

        tx.execute("DELETE FROM mora_attempts", [])
            .context("Failed to clear mora_attempts during progress reset")?;
        tx.execute("DELETE FROM kana_confusion_counts", [])
            .context("Failed to clear kana_confusion_counts during progress reset")?;
        tx.execute("DELETE FROM review_logs", [])
            .context("Failed to clear review_logs during progress reset")?;
        tx.execute("DELETE FROM fsrs_card_states", [])
            .context("Failed to clear fsrs_card_states during progress reset")?;
        tx.execute("DELETE FROM skill_mastery", [])
            .context("Failed to clear skill_mastery during progress reset")?;
        skill_profile::save_skill_profile_conn(&tx, &crate::models::LearnerSkillProfile::new())?;

        let fresh_streak = DailyStreak {
            daily_goal,
            ..DailyStreak::default()
        };
        save_daily_streak_conn(&tx, &fresh_streak)?;

        tx.commit()
            .context("Failed to commit progress reset SQLite transaction")?;
        Ok(fresh_streak)
    }

    pub(crate) fn build_export_bundle(&self) -> Result<ExportBundle> {
        Ok(ExportBundle {
            exported_at: Utc::now(),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            streak: self.load_daily_streak_for_date(Local::now().date_naive())?,
            review_history: self.list_review_logs(None)?,
            kana_stats: self.list_all_kana_stats()?,
            pitch_error_logs: self.list_pitch_error_logs()?,
            fsrs_states: self.list_fsrs_states()?,
        })
    }
}

pub(super) fn now_millis() -> i64 {
    Utc::now().timestamp_millis()
}

fn sync_excluded_cards_tombstones_tx(
    tx: &Transaction<'_>,
    workspace: &DeckWorkspaceConfig,
    now_ms: i64,
) -> Result<()> {
    let mut existing: HashMap<(String, i64), (String, String, bool)> = HashMap::new();
    {
        let mut stmt = tx
            .prepare(
                "SELECT deck_name, card_id, display_label, exclusion_reason, deleted FROM excluded_cards",
            )
            .context("Failed to prepare excluded_cards tombstone diff query")?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, i64>(4)? != 0,
                ))
            })
            .context("Failed to query existing excluded_cards rows")?;
        for row in rows {
            let (deck_name, card_id, display_label, exclusion_reason, deleted) =
                row.context("Failed to read excluded_cards row")?;
            existing.insert((deck_name, card_id), (display_label, exclusion_reason, deleted));
        }
    }

    let mut desired: HashSet<(String, i64)> = HashSet::new();
    let mut upsert_stmt = tx
        .prepare(
            "INSERT INTO excluded_cards (
                 deck_name, card_id, display_label, exclusion_reason, updated_at_ms, deleted
             ) VALUES (?1, ?2, ?3, ?4, ?5, 0)
             ON CONFLICT(deck_name, card_id) DO UPDATE SET
                 display_label = excluded.display_label,
                 exclusion_reason = excluded.exclusion_reason,
                 updated_at_ms = excluded.updated_at_ms,
                 deleted = 0",
        )
        .context("Failed to prepare excluded_cards upsert statement")?;

    for (deck_name, card_ids) in &workspace.excluded_card_ids {
        for &card_id in card_ids {
            desired.insert((deck_name.clone(), card_id));
            let label = workspace
                .excluded_card_labels
                .get(&card_id)
                .map(String::as_str)
                .unwrap_or("");
            let reason = workspace
                .excluded_card_reasons
                .get(&card_id)
                .map(String::as_str)
                .unwrap_or("");
            let needs_write = match existing.get(&(deck_name.clone(), card_id)) {
                None => true,
                Some((prev_label, prev_reason, prev_deleted)) => {
                    *prev_deleted || prev_label != label || prev_reason != reason
                }
            };
            if needs_write {
                upsert_stmt
                    .execute(params![deck_name, card_id, label, reason, now_ms])
                    .with_context(|| {
                        format!("Failed to persist excluded card {card_id} for deck '{deck_name}'")
                    })?;
            }
        }
    }

    let mut tombstone_stmt = tx
        .prepare(
            "UPDATE excluded_cards
             SET deleted = 1, updated_at_ms = ?1
             WHERE deck_name = ?2 AND card_id = ?3",
        )
        .context("Failed to prepare excluded_cards tombstone statement")?;
    for ((deck_name, card_id), (_, _, prev_deleted)) in existing {
        if !prev_deleted && !desired.contains(&(deck_name.clone(), card_id)) {
            tombstone_stmt
                .execute(params![now_ms, deck_name, card_id])
                .with_context(|| {
                    format!("Failed to tombstone restored card {card_id} for deck '{deck_name}'")
                })?;
        }
    }

    Ok(())
}

fn aggregate_daily_accuracy_series(reviews: &[ReviewLogEntry]) -> Vec<DailyAccuracyPoint> {
    #[derive(Default)]
    struct DayAccumulator {
        review_count: u64,
        mora_sum: f64,
        mora_count: u64,
        pitch_sum: f64,
        pitch_count: u64,
        combined_sum: f64,
    }

    let mut by_date: BTreeMap<NaiveDate, DayAccumulator> = BTreeMap::new();
    for entry in reviews {
        let date = entry.reviewed_at.date_naive();
        let acc = by_date.entry(date).or_default();
        acc.review_count = acc.review_count.saturating_add(1);
        acc.combined_sum += f64::from(entry.combined_score_percent);
        if let Some(mora) = entry.mora_accuracy_percent {
            acc.mora_sum += f64::from(mora);
            acc.mora_count = acc.mora_count.saturating_add(1);
        }
        if let Some(pitch) = entry.pitch_error_percent {
            acc.pitch_sum += f64::from(pitch);
            acc.pitch_count = acc.pitch_count.saturating_add(1);
        }
    }

    by_date
        .into_iter()
        .map(|(date, acc)| DailyAccuracyPoint {
            date,
            review_count: acc.review_count,
            avg_mora_accuracy_percent: if acc.mora_count > 0 {
                Some((acc.mora_sum / acc.mora_count as f64) as f32)
            } else {
                None
            },
            avg_pitch_error_percent: if acc.pitch_count > 0 {
                Some((acc.pitch_sum / acc.pitch_count as f64) as f32)
            } else {
                None
            },
            avg_combined_score_percent: (acc.combined_sum / acc.review_count.max(1) as f64) as f32,
        })
        .collect()
}

fn summarize_card_pitch_logs(logs: &[PitchErrorLogEntry]) -> Vec<CardPitchSummary> {
    struct CardAccumulator<'a> {
        latest: &'a PitchErrorLogEntry,
        review_count: u64,
        sum_error: f64,
        best_error: f32,
        recent_errors_desc: Vec<f32>,
    }

    let mut by_card: BTreeMap<i64, CardAccumulator<'_>> = BTreeMap::new();
    for entry in logs {
        let acc = by_card.entry(entry.card_id).or_insert_with(|| CardAccumulator {
            latest: entry,
            review_count: 0,
            sum_error: 0.0,
            best_error: entry.pitch_error_percent,
            recent_errors_desc: Vec::with_capacity(12),
        });
        acc.review_count = acc.review_count.saturating_add(1);
        acc.sum_error += f64::from(entry.pitch_error_percent);
        if entry.pitch_error_percent < acc.best_error {
            acc.best_error = entry.pitch_error_percent;
        }
        if acc.recent_errors_desc.len() < 12 {
            acc.recent_errors_desc.push(entry.pitch_error_percent);
        }
    }

    let mut summaries: Vec<CardPitchSummary> = by_card
        .into_values()
        .map(|mut acc| {
            acc.recent_errors_desc.reverse();
            CardPitchSummary {
                card_id: acc.latest.card_id,
                deck_name: acc.latest.deck_name.clone(),
                word: acc.latest.word.clone(),
                kana: acc.latest.kana.clone(),
                review_count: acc.review_count,
                latest_pitch_error_percent: acc.latest.pitch_error_percent,
                average_pitch_error_percent: (acc.sum_error / acc.review_count.max(1) as f64)
                    as f32,
                best_pitch_error_percent: acc.best_error,
                latest_dtw_distance: acc.latest.dtw_distance,
                last_reviewed_at: acc.latest.reviewed_at,
                recent_errors: acc.recent_errors_desc,
            }
        })
        .collect();

    summaries.sort_by(|left, right| {
        right
            .latest_pitch_error_percent
            .total_cmp(&left.latest_pitch_error_percent)
            .then_with(|| right.last_reviewed_at.cmp(&left.last_reviewed_at))
            .then_with(|| left.card_id.cmp(&right.card_id))
    });
    summaries
}

fn load_daily_streak_conn(conn: &Connection) -> Result<DailyStreak> {
    conn.query_row(
        "SELECT current_streak_days, longest_streak_days, total_sessions,
                cards_practiced_today, minutes_practiced_today, lessons_completed_today,
                last_practice_date, daily_goal_kind, daily_goal_value
         FROM daily_streak
         WHERE id = 1",
        [],
        |row| {
            let current_streak_days = u32::try_from(row.get::<_, i64>(0)?).unwrap_or(0);
            let longest_streak_days = u32::try_from(row.get::<_, i64>(1)?).unwrap_or(0);
            let total_sessions = u64::try_from(row.get::<_, i64>(2)?).unwrap_or(0);
            let cards_practiced_today = u32::try_from(row.get::<_, i64>(3)?).unwrap_or(0);
            let minutes_practiced_today = u32::try_from(row.get::<_, i64>(4)?).unwrap_or(0);
            let lessons_completed_today = u32::try_from(row.get::<_, i64>(5)?).unwrap_or(0);
            let last_practice_raw: Option<String> = row.get(6)?;
            let goal_kind: String = row.get(7)?;
            let goal_value = u32::try_from(row.get::<_, i64>(8)?).unwrap_or(1);

            Ok((
                current_streak_days,
                longest_streak_days,
                total_sessions,
                cards_practiced_today,
                minutes_practiced_today,
                lessons_completed_today,
                last_practice_raw,
                goal_kind,
                goal_value,
            ))
        },
    )
    .context("Failed to read daily_streak row from SQLite")
    .and_then(
        |(
            current_streak_days,
            longest_streak_days,
            total_sessions,
            cards_practiced_today,
            minutes_practiced_today,
            lessons_completed_today,
            last_practice_raw,
            goal_kind,
            goal_value,
        )| {
            let last_practice_date = last_practice_raw
                .as_deref()
                .map(parse_naive_date)
                .transpose()?;
            let daily_goal = DailyGoal::from_parts(&goal_kind, goal_value)?;
            Ok(DailyStreak {
                current_streak_days,
                longest_streak_days,
                total_sessions,
                cards_practiced_today,
                minutes_practiced_today,
                lessons_completed_today,
                last_practice_date,
                daily_goal,
            })
        },
    )
}

fn save_daily_streak_conn(conn: &Connection, streak: &DailyStreak) -> Result<()> {
    let last_date = streak
        .last_practice_date
        .map(|date| date.format("%Y-%m-%d").to_string());
    let now_ms = now_millis();
    conn.execute(
        "UPDATE daily_streak
         SET current_streak_days = ?1,
             longest_streak_days = ?2,
             total_sessions = ?3,
             cards_practiced_today = ?4,
             minutes_practiced_today = ?5,
             lessons_completed_today = ?6,
             last_practice_date = ?7,
             daily_goal_kind = ?8,
             daily_goal_value = ?9,
             updated_at_ms = ?10
         WHERE id = 1",
        params![
            i64::from(streak.current_streak_days),
            i64::from(streak.longest_streak_days),
            i64::try_from(streak.total_sessions).unwrap_or(i64::MAX),
            i64::from(streak.cards_practiced_today),
            i64::from(streak.minutes_practiced_today),
            i64::from(streak.lessons_completed_today),
            last_date,
            streak.daily_goal.kind_str(),
            i64::from(streak.daily_goal.target_value()),
            now_ms,
        ],
    )
    .context("Failed to update daily_streak row in SQLite")?;
    Ok(())
}

pub(super) fn upsert_fsrs_state_conn(conn: &Connection, state: &FsrsCardState) -> Result<()> {
    let due_at = format_utc(state.due_at);
    let last_reviewed_at = state.last_reviewed_at.map(format_utc);
    let last_rating = state.last_rating.map(FsrsRating::as_db_str);

    conn.execute(
        "INSERT INTO fsrs_card_states (
             card_id, stability, stability_fast, difficulty, elapsed_days,
             scheduled_days, reps, lapses, due_at, last_reviewed_at, last_rating
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT(card_id) DO UPDATE SET
             stability = excluded.stability,
             stability_fast = excluded.stability_fast,
             difficulty = excluded.difficulty,
             elapsed_days = excluded.elapsed_days,
             scheduled_days = excluded.scheduled_days,
             reps = excluded.reps,
             lapses = excluded.lapses,
             due_at = excluded.due_at,
             last_reviewed_at = excluded.last_reviewed_at,
             last_rating = excluded.last_rating",
        params![
            state.card_id,
            state.stability,
            state.stability_fast,
            state.difficulty,
            i64::from(state.elapsed_days),
            i64::from(state.scheduled_days),
            i64::from(state.reps),
            i64::from(state.lapses),
            due_at,
            last_reviewed_at,
            last_rating,
        ],
    )
    .with_context(|| format!("Failed to upsert FSRS state for card {}", state.card_id))?;
    Ok(())
}

pub(super) fn resolve_sync_id(value: Option<&str>) -> String {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| Uuid::new_v4().to_string(), str::to_string)
}

pub(super) fn resolve_device_id(value: Option<&str>, fallback_device_id: &str) -> String {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| fallback_device_id.to_string(), str::to_string)
}

pub(super) fn insert_review_log_conn(
    conn: &Connection,
    entry: &ReviewLogEntry,
    fallback_device_id: &str,
) -> Result<(i64, String)> {
    let event_id = resolve_sync_id(entry.event_id.as_deref());
    let device_id = resolve_device_id(entry.device_id.as_deref(), fallback_device_id);
    conn.execute(
        "INSERT INTO review_logs (
             event_id, device_id, card_id, deck_name, word, kana, practice_mode,
             mora_accuracy_percent, pitch_error_percent, dtw_distance,
             combined_score_percent, recommended_rating, applied_rating,
             was_manual_override, duration_ms, reviewed_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
        params![
            event_id,
            device_id,
            entry.card_id,
            entry.deck_name,
            entry.word,
            entry.kana,
            entry.practice_mode.as_db_str(),
            entry.mora_accuracy_percent.map(f64::from),
            entry.pitch_error_percent.map(f64::from),
            entry.dtw_distance.map(f64::from),
            f64::from(entry.combined_score_percent),
            entry.recommended_rating.as_db_str(),
            entry.applied_rating.as_db_str(),
            i64::from(entry.was_manual_override),
            i64::try_from(entry.duration_ms).unwrap_or(i64::MAX),
            format_utc(entry.reviewed_at),
        ],
    )
    .with_context(|| format!("Failed to insert review log for card {}", entry.card_id))?;

    Ok((conn.last_insert_rowid(), event_id))
}

fn record_mora_attempts_tx(
    tx: &Transaction<'_>,
    review_id: Option<i64>,
    review_event_id: Option<&str>,
    attempts: &[MoraAttempt],
    fallback_device_id: &str,
) -> Result<()> {
    if attempts.is_empty() {
        return Ok(());
    }

    let mut insert_attempt = tx
        .prepare(
            "INSERT INTO mora_attempts (
                 event_id, device_id, review_id, review_event_id, card_id,
                 expected_kana, heard_kana, is_correct, confidence, recorded_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        )
        .context("Failed to prepare mora_attempts insert statement")?;

    let mut upsert_confusion = tx
        .prepare(
            "INSERT INTO kana_confusion_counts (expected_kana, heard_label, count)
             VALUES (?1, ?2, 1)
             ON CONFLICT(expected_kana, heard_label) DO UPDATE SET
                 count = kana_confusion_counts.count + 1",
        )
        .context("Failed to prepare kana_confusion_counts upsert statement")?;

    for attempt in attempts {
        let is_correct = attempt.is_correct();
        let heard_label = if is_correct {
            attempt.expected_kana.as_str()
        } else {
            attempt.heard_label()
        };
        let event_id = resolve_sync_id(attempt.event_id.as_deref());
        let device_id = resolve_device_id(attempt.device_id.as_deref(), fallback_device_id);

        insert_attempt
            .execute(params![
                event_id,
                device_id,
                review_id,
                review_event_id,
                attempt.card_id,
                attempt.expected_kana,
                attempt.heard_kana.as_deref(),
                i64::from(is_correct),
                f64::from(attempt.confidence),
                format_utc(attempt.recorded_at),
            ])
            .with_context(|| {
                format!(
                    "Failed to insert mora attempt for kana '{}'",
                    attempt.expected_kana
                )
            })?;

        upsert_confusion
            .execute(params![attempt.expected_kana, heard_label])
            .with_context(|| {
                format!(
                    "Failed to update kana confusion count for '{}' -> '{}'",
                    attempt.expected_kana, heard_label
                )
            })?;
    }

    Ok(())
}

fn row_to_fsrs_state(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<FsrsCardState>> {
    let card_id: i64 = row.get(0)?;
    let stability: f64 = row.get(1)?;
    let stability_fast: f64 = row.get(2)?;
    let difficulty: f64 = row.get(3)?;
    let elapsed_days = u32::try_from(row.get::<_, i64>(4)?).unwrap_or(0);
    let scheduled_days = u32::try_from(row.get::<_, i64>(5)?).unwrap_or(0);
    let reps = u32::try_from(row.get::<_, i64>(6)?).unwrap_or(0);
    let lapses = u32::try_from(row.get::<_, i64>(7)?).unwrap_or(0);
    let due_raw: String = row.get(8)?;
    let last_reviewed_raw: Option<String> = row.get(9)?;
    let last_rating_raw: Option<String> = row.get(10)?;

    Ok((|| {
        let due_at = parse_utc(&due_raw)?;
        let last_reviewed_at = last_reviewed_raw.as_deref().map(parse_utc).transpose()?;
        let last_rating = last_rating_raw
            .as_deref()
            .map(FsrsRating::from_db_str)
            .transpose()?;

        Ok(FsrsCardState {
            card_id,
            stability,
            stability_fast,
            difficulty,
            elapsed_days,
            scheduled_days,
            reps,
            lapses,
            due_at,
            last_reviewed_at,
            last_rating,
        })
    })())
}

pub(super) fn row_to_review_log(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<ReviewLogEntry>> {
    let id: i64 = row.get(0)?;
    let event_id: Option<String> = row.get(1)?;
    let device_id: Option<String> = row.get(2)?;
    let card_id: i64 = row.get(3)?;
    let deck_name: String = row.get(4)?;
    let word: String = row.get(5)?;
    let kana: String = row.get(6)?;
    let mode_raw: String = row.get(7)?;
    let mora_accuracy_percent = row.get::<_, Option<f64>>(8)?.map(|v| v as f32);
    let pitch_error_percent = row.get::<_, Option<f64>>(9)?.map(|v| v as f32);
    let dtw_distance = row.get::<_, Option<f64>>(10)?.map(|v| v as f32);
    let combined_score_percent = row.get::<_, f64>(11)? as f32;
    let recommended_raw: String = row.get(12)?;
    let applied_raw: String = row.get(13)?;
    let was_manual_override = row.get::<_, i64>(14)? != 0;
    let duration_ms = u64::try_from(row.get::<_, i64>(15)?).unwrap_or(0);
    let reviewed_raw: String = row.get(16)?;

    Ok((|| {
        Ok(ReviewLogEntry {
            id: Some(id),
            event_id,
            device_id,
            card_id,
            deck_name,
            word,
            kana,
            practice_mode: PracticeMode::from_db_str(&mode_raw)?,
            mora_accuracy_percent,
            pitch_error_percent,
            dtw_distance,
            combined_score_percent,
            recommended_rating: FsrsRating::from_db_str(&recommended_raw)?,
            applied_rating: FsrsRating::from_db_str(&applied_raw)?,
            was_manual_override,
            duration_ms,
            reviewed_at: parse_utc(&reviewed_raw)?,
        })
    })())
}

fn row_to_pitch_log(row: &rusqlite::Row<'_>) -> rusqlite::Result<Result<PitchErrorLogEntry>> {
    let review_id: i64 = row.get(0)?;
    let event_id: Option<String> = row.get(1)?;
    let device_id: Option<String> = row.get(2)?;
    let card_id: i64 = row.get(3)?;
    let deck_name: String = row.get(4)?;
    let word: String = row.get(5)?;
    let kana: String = row.get(6)?;
    let pitch_error_percent = row.get::<_, f64>(7)? as f32;
    let dtw_distance = row.get::<_, f64>(8)? as f32;
    let reviewed_raw: String = row.get(9)?;

    Ok((|| {
        Ok(PitchErrorLogEntry {
            review_id,
            event_id,
            device_id,
            card_id,
            deck_name,
            word,
            kana,
            pitch_error_percent,
            dtw_distance,
            reviewed_at: parse_utc(&reviewed_raw)?,
        })
    })())
}

fn upsert_deck_config_tx(
    tx: &Transaction<'_>,
    config: &DeckConfig,
    audio_report: Option<&DeckAudioReport>,
    overwrite_audio_report: bool,
    now_ms: i64,
) -> Result<()> {
    let source_json = serde_json::to_string(&config.source)
        .with_context(|| format!("Failed to serialize DeckSource for '{}'", config.deck_name))?;
    let mapping_json = serde_json::to_string(&config.field_mapping)
        .with_context(|| format!("Failed to serialize FieldMapping for '{}'", config.deck_name))?;
    let last_synced = config.last_synced_at.map(format_utc);
    let report_json = audio_report
        .map(serde_json::to_string)
        .transpose()
        .with_context(|| {
            format!(
                "Failed to serialize DeckAudioReport for '{}'",
                config.deck_name
            )
        })?;

    tx.execute(
        "INSERT INTO deck_configs (
             deck_name, source_json, field_mapping_json, last_synced_at,
             flagged_audio_count, is_active, audio_report_json, updated_at_ms, deleted
         ) VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?7, 0)
         ON CONFLICT(deck_name) DO UPDATE SET
             source_json = excluded.source_json,
             field_mapping_json = excluded.field_mapping_json,
             last_synced_at = excluded.last_synced_at,
             flagged_audio_count = excluded.flagged_audio_count,
             is_active = 1,
             audio_report_json = CASE
                 WHEN ?8 THEN excluded.audio_report_json
                 ELSE deck_configs.audio_report_json
             END,
             updated_at_ms = excluded.updated_at_ms,
             deleted = 0",
        params![
            config.deck_name,
            source_json,
            mapping_json,
            last_synced,
            i64::try_from(config.flagged_audio_count).unwrap_or(i64::MAX),
            report_json,
            now_ms,
            i64::from(overwrite_audio_report),
        ],
    )
    .with_context(|| format!("Failed to upsert deck_configs row for '{}'", config.deck_name))?;
    Ok(())
}

fn upsert_field_mapping_tx(
    tx: &Transaction<'_>,
    deck_name: &str,
    mapping: &FieldMapping,
    now_ms: i64,
) -> Result<()> {
    let mapping_json = serde_json::to_string(mapping)
        .with_context(|| format!("Failed to serialize FieldMapping for '{deck_name}'"))?;
    tx.execute(
        "INSERT INTO deck_field_mappings (deck_name, field_mapping_json, updated_at_ms, deleted)
         VALUES (?1, ?2, ?3, 0)
         ON CONFLICT(deck_name) DO UPDATE SET
             field_mapping_json = excluded.field_mapping_json,
             updated_at_ms = excluded.updated_at_ms,
             deleted = 0",
        params![deck_name, mapping_json, now_ms],
    )
    .with_context(|| format!("Failed to upsert deck_field_mappings row for '{deck_name}'"))?;
    Ok(())
}

fn load_imported_cards_conn(
    conn: &Connection,
    deck_name: &str,
    latest_pitch: &BTreeMap<i64, f32>,
) -> Result<Vec<AnkiCard>> {
    let mut stmt = conn
        .prepare(
            "SELECT card_id, note_id, word, kana, sentence, sentence_kana,
                    word_audio, audio_sha256, sentence_audio, sentence_audio_sha256,
                    anki_queue, audio_issues_json
             FROM imported_cards
             WHERE deck_name = ?1 AND deleted = 0
             ORDER BY card_id ASC",
        )
        .with_context(|| format!("Failed to prepare imported_cards query for '{deck_name}'"))?;

    let rows = stmt
        .query_map(params![deck_name], |row| {
            let card_id: i64 = row.get(0)?;
            let note_id: i64 = row.get(1)?;
            let word: String = row.get(2)?;
            let kana: String = row.get(3)?;
            let sentence: Option<String> = row.get(4)?;
            let sentence_kana: Option<String> = row.get(5)?;
            let word_audio: String = row.get(6)?;
            let word_audio_sha256: Option<String> = row.get(7)?;
            let sentence_audio: Option<String> = row.get(8)?;
            let sentence_audio_sha256: Option<String> = row.get(9)?;
            let anki_queue = i32::try_from(row.get::<_, i64>(10)?).unwrap_or(AnkiCard::LEARNED_QUEUE);
            let issues_json: String = row.get(11)?;
            Ok((
                card_id,
                note_id,
                word,
                kana,
                sentence,
                sentence_kana,
                word_audio,
                word_audio_sha256,
                sentence_audio,
                sentence_audio_sha256,
                anki_queue,
                issues_json,
            ))
        })
        .with_context(|| format!("Failed to query imported_cards for '{deck_name}'"))?;

    let mut cards = Vec::new();
    for row in rows {
        let (
            card_id,
            note_id,
            word,
            kana,
            sentence,
            sentence_kana,
            word_audio,
            word_audio_sha256,
            sentence_audio,
            sentence_audio_sha256,
            anki_queue,
            issues_json,
        ) = row.context("Failed to read imported_cards row")?;

        let audio_issues: Vec<AudioQualityIssue> =
            serde_json::from_str(&issues_json).with_context(|| {
                format!("Failed to parse audio_issues_json for card {card_id} in '{deck_name}'")
            })?;

        cards.push(AnkiCard {
            card_id,
            note_id,
            deck_name: deck_name.to_string(),
            word,
            kana,
            sentence,
            sentence_kana,
            word_audio,
            word_audio_sha256,
            sentence_audio,
            sentence_audio_sha256,
            anki_queue,
            audio_issues,
            last_pitch_error_percent: latest_pitch.get(&card_id).copied(),
            phonetic_profile: None,
        });
    }

    Ok(cards)
}

fn apply_confusion_row(stats: &mut KanaStats, heard_label: String, count: u64) {
    stats.total_attempts = stats.total_attempts.saturating_add(count);
    if heard_label == stats.kana {
        stats.correct_attempts = stats.correct_attempts.saturating_add(count);
    } else if count > 0 {
        let entry = stats.mistake_counts.entry(heard_label).or_insert(0);
        *entry = entry.saturating_add(count);
    }
}

fn imported_card_content_changed(existing: &AnkiCard, incoming: &AnkiCard) -> bool {
    existing.note_id != incoming.note_id
        || existing.word != incoming.word
        || existing.kana != incoming.kana
        || existing.sentence != incoming.sentence
        || existing.sentence_kana != incoming.sentence_kana
        || existing.word_audio != incoming.word_audio
        || existing.word_audio_sha256 != incoming.word_audio_sha256
        || existing.sentence_audio != incoming.sentence_audio
        || existing.sentence_audio_sha256 != incoming.sentence_audio_sha256
        || existing.anki_queue != incoming.anki_queue
        || existing.audio_issues != incoming.audio_issues
}

pub(super) fn format_utc(dt: DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(SecondsFormat::Micros, true)
}

pub(super) fn parse_utc(raw: &str) -> Result<DateTime<Utc>> {
    let parsed = DateTime::parse_from_rfc3339(raw)
        .with_context(|| format!("Invalid UTC timestamp '{raw}' in SQLite"))?;
    Ok(parsed.with_timezone(&Utc))
}

fn parse_naive_date(raw: &str) -> Result<NaiveDate> {
    NaiveDate::parse_from_str(raw, "%Y-%m-%d")
        .with_context(|| format!("Invalid calendar date '{raw}' in SQLite"))
}

#[cfg(test)]
mod tests {
    use chrono::{Duration, TimeZone};
    use tempfile::tempdir;

    use super::*;

    fn ts(year: i32, month: u32, day: u32, hour: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(year, month, day, hour, 0, 0)
            .single()
            .unwrap_or_else(Utc::now)
    }

    #[test]
    fn file_backed_db_persists_streaks_across_reopen() -> Result<()> {
        let dir = tempdir()?;
        let db_path = dir.path().join("nested").join("kotodama.db");
        let day1 = NaiveDate::from_ymd_opt(2026, 11, 24).unwrap_or(NaiveDate::MIN);
        let day2 = NaiveDate::from_ymd_opt(2026, 11, 25).unwrap_or(NaiveDate::MIN);
        let day5 = NaiveDate::from_ymd_opt(2026, 11, 28).unwrap_or(NaiveDate::MIN);

        {
            let db = KotodamaDb::open(&db_path)?;
            let initial = db.load_daily_streak()?;
            assert_eq!(initial.current_streak_days, 0);

            let s1 = db.record_practice_activity(day1, 5, 3, DailyGoal::Cards(10))?;
            assert_eq!(s1.current_streak_days, 1);
            assert_eq!(s1.cards_practiced_today, 5);

            let s1_same = db.record_practice_activity(day1, 5, 2, DailyGoal::Cards(10))?;
            assert_eq!(s1_same.current_streak_days, 1);
            assert_eq!(s1_same.cards_practiced_today, 10);

            let s2 = db.record_practice_activity(day2, 4, 2, DailyGoal::Cards(10))?;
            assert_eq!(s2.current_streak_days, 2);
            assert_eq!(s2.longest_streak_days, 2);
        }

        let reopened = KotodamaDb::open(&db_path)?;
        let persisted = reopened.load_daily_streak()?;
        assert_eq!(persisted.current_streak_days, 2);
        assert_eq!(persisted.longest_streak_days, 2);
        assert_eq!(persisted.total_sessions, 3);

        let after_gap = reopened.record_practice_activity(day5, 2, 1, DailyGoal::Minutes(15))?;
        assert_eq!(after_gap.current_streak_days, 1);
        assert_eq!(after_gap.longest_streak_days, 2);
        assert_eq!(after_gap.daily_goal, DailyGoal::Minutes(15));
        Ok(())
    }

    #[test]
    fn fsrs_state_upsert_lookup_and_due_queue_ordering() -> Result<()> {
        let db = KotodamaDb::open_in_memory()?;
        let now = ts(2026, 11, 26, 12);

        let overdue = FsrsCardState {
            card_id: 10,
            stability: 4.2,
            stability_fast: 3.8,
            difficulty: 5.1,
            elapsed_days: 2,
            scheduled_days: 2,
            reps: 3,
            lapses: 0,
            due_at: now - Duration::hours(6),
            last_reviewed_at: Some(now - Duration::days(2)),
            last_rating: Some(FsrsRating::Good),
        };
        let due_now = FsrsCardState {
            card_id: 20,
            stability: 1.5,
            stability_fast: 1.5,
            difficulty: 6.0,
            elapsed_days: 1,
            scheduled_days: 1,
            reps: 1,
            lapses: 1,
            due_at: now,
            last_reviewed_at: Some(now - Duration::days(1)),
            last_rating: Some(FsrsRating::Hard),
        };
        let future = FsrsCardState {
            card_id: 30,
            stability: 14.0,
            stability_fast: 14.0,
            difficulty: 4.0,
            elapsed_days: 5,
            scheduled_days: 14,
            reps: 4,
            lapses: 0,
            due_at: now + Duration::days(7),
            last_reviewed_at: Some(now - Duration::days(1)),
            last_rating: Some(FsrsRating::Easy),
        };

        db.upsert_fsrs_state(&due_now)?;
        db.upsert_fsrs_state(&future)?;
        db.upsert_fsrs_state(&overdue)?;

        let loaded = db.get_fsrs_state(10)?.expect("card 10 should exist");
        assert_eq!(loaded, overdue);
        assert!(db.get_fsrs_state(999)?.is_none());

        let ordered = db.list_due_card_ids(&[30, 40, 20, 10, 40, 50], now)?;
        assert_eq!(ordered, vec![10, 20, 40, 50]);
        Ok(())
    }

    #[test]
    fn mora_attempts_aggregate_into_top_five_confusion_matrix() -> Result<()> {
        let mut db = KotodamaDb::open_in_memory()?;
        let now = ts(2026, 11, 26, 15);
        let mut attempts = Vec::new();

        for _ in 0..82 {
            attempts.push(MoraAttempt {
                event_id: None,
                device_id: None,
                card_id: 1,
                expected_kana: "つ".to_string(),
                heard_kana: Some("つ".to_string()),
                confidence: 0.94,
                recorded_at: now,
            });
        }
        for (heard, count) in [
            (None, 6),
            (Some("す"), 5),
            (Some("ず"), 4),
            (Some("すう"), 3),
        ] {
            for _ in 0..count {
                attempts.push(MoraAttempt {
                    event_id: None,
                    device_id: None,
                    card_id: 1,
                    expected_kana: "つ".to_string(),
                    heard_kana: heard.map(str::to_string),
                    confidence: 0.42,
                    recorded_at: now,
                });
            }
        }

        db.record_mora_attempts(None, &attempts)?;

        let tsu = db.get_kana_stats("つ")?.expect("つ stats should exist");
        assert_eq!(tsu.total_attempts, 100);
        assert_eq!(tsu.correct_attempts, 82);
        assert_eq!(
            tsu.format_breakdown(),
            "つ: 82% correct — 6% unknown, 5% す, 4% ず, 3% すう"
        );
        assert!(db.get_kana_stats("ぬ")?.is_none());
        Ok(())
    }

    #[test]
    fn commit_review_transaction_persists_all_analytics_and_export_bundle() -> Result<()> {
        let mut db = KotodamaDb::open_in_memory()?;
        let t1 = ts(2026, 11, 25, 9);
        let t2 = ts(2026, 11, 26, 11);

        let r1 = ReviewLogEntry {
            id: None,
            event_id: None,
            device_id: None,
            card_id: 101,
            deck_name: "Core 2k".to_string(),
            word: "靴".to_string(),
            kana: "くつ".to_string(),
            practice_mode: PracticeMode::CombinedShadowing,
            mora_accuracy_percent: Some(50.0),
            pitch_error_percent: Some(20.0),
            dtw_distance: Some(1.2),
            combined_score_percent: 65.0,
            recommended_rating: FsrsRating::Hard,
            applied_rating: FsrsRating::Hard,
            was_manual_override: false,
            duration_ms: 1_800,
            reviewed_at: t1,
        };
        let state1 = FsrsCardState {
            card_id: 101,
            stability: 2.1,
            stability_fast: 2.0,
            difficulty: 5.5,
            elapsed_days: 0,
            scheduled_days: 2,
            reps: 1,
            lapses: 0,
            due_at: t1 + Duration::days(2),
            last_reviewed_at: Some(t1),
            last_rating: Some(FsrsRating::Hard),
        };
        let attempts1 = vec![
            MoraAttempt {
                event_id: None,
                device_id: None,
                card_id: 101,
                expected_kana: "く".to_string(),
                heard_kana: Some("く".to_string()),
                confidence: 0.9,
                recorded_at: t1,
            },
            MoraAttempt {
                event_id: None,
                device_id: None,
                card_id: 101,
                expected_kana: "つ".to_string(),
                heard_kana: Some("す".to_string()),
                confidence: 0.45,
                recorded_at: t1,
            },
        ];

        let (id1, streak1) = db.commit_review_transaction(
            &r1,
            &attempts1,
            &state1,
            t1.date_naive(),
            2,
            DailyGoal::Cards(10),
        )?;
        assert!(id1 > 0);
        assert_eq!(streak1.current_streak_days, 1);

        let r2 = ReviewLogEntry {
            id: None,
            event_id: None,
            device_id: None,
            card_id: 101,
            deck_name: "Core 2k".to_string(),
            word: "靴".to_string(),
            kana: "くつ".to_string(),
            practice_mode: PracticeMode::PitchAccent,
            mora_accuracy_percent: None,
            pitch_error_percent: Some(10.0),
            dtw_distance: Some(0.6),
            combined_score_percent: 90.0,
            recommended_rating: FsrsRating::Easy,
            applied_rating: FsrsRating::Good,
            was_manual_override: true,
            duration_ms: 1_100,
            reviewed_at: t2,
        };
        let state2 = FsrsCardState {
            card_id: 101,
            stability: 6.4,
            stability_fast: 6.1,
            difficulty: 4.9,
            elapsed_days: 1,
            scheduled_days: 6,
            reps: 2,
            lapses: 0,
            due_at: t2 + Duration::days(6),
            last_reviewed_at: Some(t2),
            last_rating: Some(FsrsRating::Good),
        };

        let (id2, streak2) = db.commit_review_transaction(
            &r2,
            &[],
            &state2,
            t2.date_naive(),
            1,
            DailyGoal::Cards(10),
        )?;
        assert!(id2 > id1);
        assert_eq!(streak2.current_streak_days, 2);

        let pitch_hist = db.list_card_pitch_history(101)?;
        assert_eq!(pitch_hist.len(), 2);
        assert!((pitch_hist[0].pitch_error_percent - 10.0).abs() < 1e-5);
        assert!(pitch_hist[0].event_id.is_some());
        assert_eq!(pitch_hist[0].device_id, Some(db.device_id()?));

        let latest_pitch = db.latest_pitch_errors_by_card()?;
        assert!((latest_pitch[&101] - 10.0).abs() < 1e-5);

        let series = db.daily_accuracy_series()?;
        assert_eq!(series.len(), 2);
        assert_eq!(series[0].avg_mora_accuracy_percent, Some(50.0));
        assert_eq!(series[1].avg_mora_accuracy_percent, None);
        assert_eq!(series[1].avg_pitch_error_percent, Some(10.0));

        let bundle = db.build_export_bundle()?;
        assert_eq!(bundle.review_history.len(), 2);
        assert_eq!(bundle.kana_stats.len(), 2);
        assert_eq!(bundle.kana_stats[0].kana, "つ");
        assert_eq!(bundle.pitch_error_logs.len(), 2);
        assert_eq!(bundle.fsrs_states.len(), 1);
        assert_eq!(bundle.streak.total_sessions, 2);
        Ok(())
    }

    #[test]
    fn dashboard_snapshot_handles_empty_db_and_aggregates_multi_card_pitch_history() -> Result<()> {
        let mut db = KotodamaDb::open_in_memory()?;
        let empty = db.load_dashboard_snapshot()?;
        assert!(empty.is_empty());
        assert_eq!(empty.total_reviews, 0);
        assert_eq!(empty.overall_mora_accuracy_percent, None);
        assert_eq!(empty.overall_pitch_error_percent, None);
        assert!(empty.card_pitch_summaries.is_empty());

        let t1 = ts(2026, 11, 25, 9);
        let t2 = ts(2026, 11, 26, 11);
        let t3 = ts(2026, 11, 27, 14);

        let reviews = [
            (
                ReviewLogEntry {
                    id: None,
                    event_id: None,
                    device_id: None,
                    card_id: 101,
                    deck_name: "Core 2k".to_string(),
                    word: "橋".to_string(),
                    kana: "はし".to_string(),
                    practice_mode: PracticeMode::CombinedShadowing,
                    mora_accuracy_percent: Some(75.0),
                    pitch_error_percent: Some(30.0),
                    dtw_distance: Some(1.6),
                    combined_score_percent: 72.5,
                    recommended_rating: FsrsRating::Hard,
                    applied_rating: FsrsRating::Hard,
                    was_manual_override: false,
                    duration_ms: 1_500,
                    reviewed_at: t1,
                },
                vec![MoraAttempt {
                    event_id: None,
                    device_id: None,
                    card_id: 101,
                    expected_kana: "は".to_string(),
                    heard_kana: Some("は".to_string()),
                    confidence: 0.9,
                    recorded_at: t1,
                }],
            ),
            (
                ReviewLogEntry {
                    id: None,
                    event_id: None,
                    device_id: None,
                    card_id: 101,
                    deck_name: "Core 2k".to_string(),
                    word: "橋".to_string(),
                    kana: "はし".to_string(),
                    practice_mode: PracticeMode::PitchAccent,
                    mora_accuracy_percent: None,
                    pitch_error_percent: Some(12.0),
                    dtw_distance: Some(0.6),
                    combined_score_percent: 88.0,
                    recommended_rating: FsrsRating::Good,
                    applied_rating: FsrsRating::Good,
                    was_manual_override: false,
                    duration_ms: 1_100,
                    reviewed_at: t2,
                },
                Vec::new(),
            ),
            (
                ReviewLogEntry {
                    id: None,
                    event_id: None,
                    device_id: None,
                    card_id: 202,
                    deck_name: "Core 2k".to_string(),
                    word: "雨".to_string(),
                    kana: "あめ".to_string(),
                    practice_mode: PracticeMode::CombinedShadowing,
                    mora_accuracy_percent: Some(95.0),
                    pitch_error_percent: Some(26.0),
                    dtw_distance: Some(1.4),
                    combined_score_percent: 84.5,
                    recommended_rating: FsrsRating::Good,
                    applied_rating: FsrsRating::Good,
                    was_manual_override: false,
                    duration_ms: 1_300,
                    reviewed_at: t3,
                },
                vec![MoraAttempt {
                    event_id: None,
                    device_id: None,
                    card_id: 202,
                    expected_kana: "あ".to_string(),
                    heard_kana: Some("あ".to_string()),
                    confidence: 0.95,
                    recorded_at: t3,
                }],
            ),
        ];

        for (review, attempts) in reviews {
            let state = FsrsCardState::new_unseen(review.card_id, review.reviewed_at);
            db.commit_review_transaction(
                &review,
                &attempts,
                &state,
                review.reviewed_at.date_naive(),
                1,
                DailyGoal::Cards(10),
            )?;
        }

        let summaries = db.list_card_pitch_summaries()?;
        assert_eq!(summaries.len(), 2);
        assert_eq!(summaries[0].card_id, 202);
        assert_eq!(summaries[0].review_count, 1);
        assert_eq!(summaries[1].card_id, 101);
        assert_eq!(summaries[1].review_count, 2);
        assert!((summaries[1].latest_pitch_error_percent - 12.0).abs() < 1e-5);
        assert!((summaries[1].average_pitch_error_percent - 21.0).abs() < 1e-5);
        assert!((summaries[1].best_pitch_error_percent - 12.0).abs() < 1e-5);
        assert_eq!(summaries[1].recent_errors, vec![30.0, 12.0]);

        let snapshot = db.load_dashboard_snapshot()?;
        assert!(!snapshot.is_empty());
        assert_eq!(snapshot.total_reviews, 3);
        assert_eq!(snapshot.tracked_kana_count, 2);
        assert_eq!(snapshot.daily_series.len(), 3);
        assert_eq!(snapshot.pitch_error_logs.len(), 3);
        assert!((snapshot.overall_mora_accuracy_percent.unwrap_or(0.0) - 85.0).abs() < 1e-4);
        assert!(
            (snapshot.overall_pitch_error_percent.unwrap_or(0.0) - ((30.0 + 12.0 + 26.0) / 3.0))
                .abs()
                < 1e-4
        );
        Ok(())
    }

    fn sample_deck_config(deck_name: &str) -> DeckConfig {
        DeckConfig {
            deck_name: deck_name.to_string(),
            source: DeckSource::LocalCollection {
                collection_path: std::path::PathBuf::from("/tmp/collection.anki2"),
                media_dir: std::path::PathBuf::from("/tmp/collection.media"),
            },
            field_mapping: FieldMapping {
                word_field: "Expression".to_string(),
                kana_field: "Reading".to_string(),
                sentence_field: Some("Sentence".to_string()),
                sentence_kana_field: None,
                word_audio_field: "WordAudio".to_string(),
                sentence_audio_field: Some("SentenceAudio".to_string()),
            },
            last_synced_at: Some(ts(2026, 11, 29, 9)),
            flagged_audio_count: 1,
        }
    }

    fn sample_card(deck_name: &str, card_id: i64, word: &str, kana: &str) -> AnkiCard {
        AnkiCard {
            card_id,
            note_id: card_id * 10,
            deck_name: deck_name.to_string(),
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
    fn deck_persistence_survives_db_reopen_with_cards_mappings_and_exclusions() -> Result<()> {
        let dir = tempdir()?;
        let db_path = dir.path().join("kotodama.db");
        let config = sample_deck_config("Core 2k");
        let mut card1 = sample_card("Core 2k", 101, "水", "みず");
        card1.word_audio_sha256 = Some("abc123".to_string());
        let mut card2 = sample_card("Core 2k", 102, "靴", "くつ");
        card2.audio_issues = vec![AudioQualityIssue::MissingFile];
        let report = DeckAudioReport {
            total_cards: 2,
            total_clips_checked: 4,
            flagged_cards: 1,
            missing_files: 1,
            ..DeckAudioReport::default()
        };

        {
            let mut db = KotodamaDb::open(&db_path)?;
            let sync_report = db.sync_imported_deck(&config, &[card1.clone(), card2.clone()], &report)?;
            assert_eq!(sync_report.added_cards, 2);
            assert_eq!(sync_report.total_cards, 2);

            let mut workspace = db.load_deck_workspace_metadata()?;
            workspace.exclude_card("Core 2k", 102, Some(card2.display_label()));
            db.save_deck_workspace_metadata(&workspace)?;
        }

        let reopened = KotodamaDb::open(&db_path)?;
        let loaded_workspace = reopened.load_deck_workspace_metadata()?;
        assert_eq!(loaded_workspace.active_deck, Some(config.clone()));
        assert_eq!(
            loaded_workspace.saved_mappings.get("Core 2k"),
            Some(&config.field_mapping)
        );
        assert!(loaded_workspace.is_card_excluded("Core 2k", 102));
        assert_eq!(
            loaded_workspace.excluded_entries_for_deck("Core 2k"),
            vec![(102, "靴 (くつ)".to_string())]
        );

        let loaded_report = reopened.load_active_deck_audio_report()?;
        assert_eq!(loaded_report, Some(report));

        card1.last_pitch_error_percent = None;
        let loaded_cards = reopened.load_imported_cards("Core 2k")?;
        assert_eq!(loaded_cards, vec![card1, card2]);
        Ok(())
    }

    #[test]
    fn incremental_sync_merges_cards_while_preserving_fsrs_history_and_exclusions() -> Result<()> {
        let mut db = KotodamaDb::open_in_memory()?;
        let config = sample_deck_config("Core 2k");
        let card1 = sample_card("Core 2k", 1, "水", "みず");
        let card2 = sample_card("Core 2k", 2, "靴", "くつ");
        let initial_report = DeckAudioReport {
            total_cards: 2,
            total_clips_checked: 4,
            ..DeckAudioReport::default()
        };
        db.sync_imported_deck(&config, &[card1.clone(), card2.clone()], &initial_report)?;

        let mut workspace = db.load_deck_workspace_metadata()?;
        workspace.exclude_card("Core 2k", 2, Some(card2.display_label()));
        db.save_deck_workspace_metadata(&workspace)?;

        let review_time = ts(2026, 11, 28, 10);
        let fsrs_state = FsrsCardState {
            card_id: 1,
            stability: 5.5,
            stability_fast: 4.8,
            difficulty: 4.2,
            elapsed_days: 1,
            scheduled_days: 6,
            reps: 2,
            lapses: 0,
            due_at: review_time + Duration::days(6),
            last_reviewed_at: Some(review_time),
            last_rating: Some(FsrsRating::Good),
        };
        let review = ReviewLogEntry {
            id: None,
            event_id: None,
            device_id: None,
            card_id: 1,
            deck_name: "Core 2k".to_string(),
            word: "水".to_string(),
            kana: "みず".to_string(),
            practice_mode: PracticeMode::CombinedShadowing,
            mora_accuracy_percent: Some(92.0),
            pitch_error_percent: Some(9.5),
            dtw_distance: Some(0.55),
            combined_score_percent: 91.25,
            recommended_rating: FsrsRating::Easy,
            applied_rating: FsrsRating::Good,
            was_manual_override: true,
            duration_ms: 1800,
            reviewed_at: review_time,
        };
        let attempts = vec![MoraAttempt {
            event_id: None,
            device_id: None,
            card_id: 1,
            expected_kana: "み".to_string(),
            heard_kana: Some("み".to_string()),
            confidence: 0.94,
            recorded_at: review_time,
        }];
        db.commit_review_transaction(
            &review,
            &attempts,
            &fsrs_state,
            review_time.date_naive(),
            1,
            DailyGoal::Cards(10),
        )?;

        let mut updated_card1 = card1;
        updated_card1.word_audio = "mizu_v2.mp3".to_string();
        updated_card1.word_audio_sha256 = Some("hash_v2".to_string());
        let new_card3 = sample_card("Core 2k", 3, "橋", "はし");
        let sync_config = DeckConfig {
            last_synced_at: Some(ts(2026, 11, 29, 8)),
            flagged_audio_count: 0,
            ..config
        };
        let sync_report = db.sync_imported_deck(
            &sync_config,
            &[updated_card1, card2, new_card3],
            &DeckAudioReport {
                total_cards: 3,
                total_clips_checked: 6,
                ..DeckAudioReport::default()
            },
        )?;

        assert_eq!(sync_report.added_cards, 1);
        assert_eq!(sync_report.updated_cards, 1);
        assert_eq!(sync_report.removed_cards, 0);
        assert_eq!(sync_report.total_cards, 3);
        assert_eq!(sync_report.preserved_exclusions, 1);
        assert_eq!(sync_report.preserved_fsrs_states, 1);

        assert_eq!(db.get_fsrs_state(1)?, Some(fsrs_state.clone()));
        assert_eq!(db.list_review_logs(None)?.len(), 1);
        assert!(db.get_kana_stats("み")?.is_some());
        assert!(db.load_deck_workspace_metadata()?.is_card_excluded("Core 2k", 2));

        let cards_after_first_sync = db.load_imported_cards("Core 2k")?;
        assert_eq!(cards_after_first_sync.len(), 3);
        assert_eq!(cards_after_first_sync[0].word_audio, "mizu_v2.mp3");
        assert_eq!(cards_after_first_sync[0].word_audio_sha256.as_deref(), Some("hash_v2"));
        assert_eq!(cards_after_first_sync[0].last_pitch_error_percent, Some(9.5));

        let second_sync = db.sync_imported_deck(
            &sync_config,
            &[cards_after_first_sync[0].clone(), cards_after_first_sync[1].clone()],
            &initial_report,
        )?;
        assert_eq!(second_sync.removed_cards, 1);
        assert_eq!(second_sync.total_cards, 2);
        assert_eq!(db.get_fsrs_state(1)?, Some(fsrs_state));
        Ok(())
    }

    #[test]
    fn audio_sha256_changes_trigger_card_update_even_with_same_filename() -> Result<()> {
        let mut db = KotodamaDb::open_in_memory()?;
        let config = sample_deck_config("Core 2k");
        let mut card = sample_card("Core 2k", 1, "水", "みず");
        card.word_audio_sha256 = Some("sha_old".to_string());
        db.sync_imported_deck(&config, &[card.clone()], &DeckAudioReport::default())?;

        let no_change = db.sync_imported_deck(&config, &[card.clone()], &DeckAudioReport::default())?;
        assert_eq!(no_change.updated_cards, 0);

        card.word_audio_sha256 = Some("sha_new".to_string());
        let hash_changed = db.sync_imported_deck(&config, &[card], &DeckAudioReport::default())?;
        assert_eq!(hash_changed.updated_cards, 1);
        let reloaded = db.load_imported_cards("Core 2k")?;
        assert_eq!(reloaded[0].word_audio_sha256.as_deref(), Some("sha_new"));
        Ok(())
    }

    #[test]
    fn tombstones_soft_delete_and_revive_imported_and_excluded_cards() -> Result<()> {
        let mut db = KotodamaDb::open_in_memory()?;
        let config = sample_deck_config("Core 2k");
        let card1 = sample_card("Core 2k", 1, "水", "みず");
        let card2 = sample_card("Core 2k", 2, "靴", "くつ");
        db.sync_imported_deck(&config, &[card1.clone(), card2.clone()], &DeckAudioReport::default())?;

        let mut workspace = db.load_deck_workspace_metadata()?;
        workspace.exclude_card("Core 2k", 2, Some("靴 (くつ)".to_string()));
        db.save_deck_workspace_metadata(&workspace)?;

        // Restoring card 2 creates a deleted=1 tombstone instead of hard deleting the row.
        workspace.restore_card("Core 2k", 2);
        db.save_deck_workspace_metadata(&workspace)?;
        assert!(!db.load_deck_workspace_metadata()?.is_card_excluded("Core 2k", 2));
        let deleted_excl_flag: i64 = db.conn.query_row(
            "SELECT deleted FROM excluded_cards WHERE deck_name = 'Core 2k' AND card_id = 2",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(deleted_excl_flag, 1);

        // Re-excluding card 2 revives the tombstone cleanly.
        workspace.exclude_card("Core 2k", 2, Some("靴 (くつ)".to_string()));
        db.save_deck_workspace_metadata(&workspace)?;
        assert!(db.load_deck_workspace_metadata()?.is_card_excluded("Core 2k", 2));

        // Removing card 2 from Anki sync soft-deletes it and re-adding revives it.
        let remove_report = db.sync_imported_deck(&config, std::slice::from_ref(&card1), &DeckAudioReport::default())?;
        assert_eq!(remove_report.removed_cards, 1);
        assert_eq!(db.load_imported_cards("Core 2k")?.len(), 1);
        let deleted_card_flag: i64 = db.conn.query_row(
            "SELECT deleted FROM imported_cards WHERE deck_name = 'Core 2k' AND card_id = 2",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(deleted_card_flag, 1);

        let revive_report = db.sync_imported_deck(&config, &[card1, card2], &DeckAudioReport::default())?;
        assert_eq!(revive_report.added_cards, 1);
        assert_eq!(db.load_imported_cards("Core 2k")?.len(), 2);
        Ok(())
    }

    #[test]
    fn reconcile_daily_streak_resets_goal_at_midnight_and_breaks_streak_on_missed_day() -> Result<()> {
        let db = KotodamaDb::open_in_memory()?;
        let day1 = NaiveDate::from_ymd_opt(2026, 11, 24).unwrap_or(NaiveDate::MIN);
        let day2 = NaiveDate::from_ymd_opt(2026, 11, 25).unwrap_or(NaiveDate::MIN);
        let day3 = NaiveDate::from_ymd_opt(2026, 11, 26).unwrap_or(NaiveDate::MIN);
        let day4 = NaiveDate::from_ymd_opt(2026, 11, 27).unwrap_or(NaiveDate::MIN);

        db.record_practice_activity(day1, 5, 3, DailyGoal::Cards(10))?;
        let day2_streak = db.record_practice_activity(day2, 10, 4, DailyGoal::Cards(10))?;
        assert_eq!(day2_streak.current_streak_days, 2);
        assert_eq!(day2_streak.cards_practiced_today, 10);

        let rolled_day3 = db.reconcile_daily_streak_for_date(day3)?;
        assert_eq!(rolled_day3.cards_practiced_today, 0);
        assert_eq!(rolled_day3.minutes_practiced_today, 0);
        assert_eq!(rolled_day3.current_streak_days, 2);
        assert_eq!(db.load_daily_streak()?.cards_practiced_today, 0);
        assert_eq!(db.load_daily_streak()?.current_streak_days, 2);

        let broken_day4 = db.reconcile_daily_streak_for_date(day4)?;
        assert_eq!(broken_day4.cards_practiced_today, 0);
        assert_eq!(broken_day4.minutes_practiced_today, 0);
        assert_eq!(broken_day4.current_streak_days, 0);
        assert_eq!(broken_day4.longest_streak_days, 2);

        let snap_day4 = db.load_dashboard_snapshot_for_date(day4)?;
        assert_eq!(snap_day4.streak.current_streak_days, 0);
        assert_eq!(snap_day4.streak.longest_streak_days, 2);
        assert_eq!(snap_day4.streak.cards_practiced_today, 0);
        Ok(())
    }

    #[test]
    fn sentence_kana_migrates_older_schema_and_syncs_changes() -> Result<()> {
        let dir = tempdir()?;
        let db_path = dir.path().join("legacy.db");

        {
            let conn = Connection::open(&db_path)?;
            conn.execute_batch(
                "CREATE TABLE imported_cards (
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
                    deck_name, card_id, note_id, word, kana, sentence, word_audio
                ) VALUES ('Core 2k', 1, 10, '水', 'みず', '水を飲む。', 'mizu.mp3');",
            )?;
        }

        let mut db = KotodamaDb::open(&db_path)?;
        let migrated = db.load_imported_cards("Core 2k")?;
        assert_eq!(migrated.len(), 1);
        assert_eq!(migrated[0].sentence_kana, None);

        let mut updated = migrated[0].clone();
        updated.sentence_kana = Some("みずをのむ。".to_string());
        let config = sample_deck_config("Core 2k");
        let report = db.sync_imported_deck(&config, &[updated], &DeckAudioReport::default())?;
        assert_eq!(report.updated_cards, 1);

        let reloaded = db.load_imported_cards("Core 2k")?;
        assert_eq!(reloaded[0].sentence_kana.as_deref(), Some("みずをのむ。"));
        Ok(())
    }

    #[test]
    fn reset_all_progress_clears_analytics_and_fsrs_while_preserving_deck_and_exclusions()
    -> Result<()> {
        let mut db = KotodamaDb::open_in_memory()?;
        let config = sample_deck_config("Core 2k");
        let card1 = sample_card("Core 2k", 1, "水", "みず");
        let card2 = sample_card("Core 2k", 2, "靴", "くつ");
        db.sync_imported_deck(
            &config,
            &[card1, card2.clone()],
            &DeckAudioReport {
                total_cards: 2,
                total_clips_checked: 4,
                ..DeckAudioReport::default()
            },
        )?;

        let mut workspace = db.load_deck_workspace_metadata()?;
        workspace.exclude_card("Core 2k", 2, Some(card2.display_label()));
        db.save_deck_workspace_metadata(&workspace)?;

        let now = ts(2026, 11, 29, 10);
        let review = ReviewLogEntry {
            id: None,
            event_id: None,
            device_id: None,
            card_id: 1,
            deck_name: "Core 2k".to_string(),
            word: "水".to_string(),
            kana: "みず".to_string(),
            practice_mode: PracticeMode::CombinedShadowing,
            mora_accuracy_percent: Some(50.0),
            pitch_error_percent: Some(15.0),
            dtw_distance: Some(0.9),
            combined_score_percent: 67.5,
            recommended_rating: FsrsRating::Hard,
            applied_rating: FsrsRating::Hard,
            was_manual_override: false,
            duration_ms: 2_000,
            reviewed_at: now,
        };
        let state = FsrsCardState {
            card_id: 1,
            stability: 3.0,
            stability_fast: 2.5,
            difficulty: 5.0,
            elapsed_days: 0,
            scheduled_days: 3,
            reps: 1,
            lapses: 0,
            due_at: now + Duration::days(3),
            last_reviewed_at: Some(now),
            last_rating: Some(FsrsRating::Hard),
        };
        let attempts = vec![MoraAttempt {
            event_id: None,
            device_id: None,
            card_id: 1,
            expected_kana: "み".to_string(),
            heard_kana: Some("に".to_string()),
            confidence: 0.4,
            recorded_at: now,
        }];
        db.commit_review_transaction(
            &review,
            &attempts,
            &state,
            now.date_naive(),
            2,
            DailyGoal::Minutes(15),
        )?;

        let fresh = db.reset_all_progress(DailyGoal::Minutes(15))?;
        assert_eq!(fresh.current_streak_days, 0);
        assert_eq!(fresh.longest_streak_days, 0);
        assert_eq!(fresh.total_sessions, 0);
        assert_eq!(fresh.cards_practiced_today, 0);
        assert_eq!(fresh.minutes_practiced_today, 0);
        assert_eq!(fresh.last_practice_date, None);
        assert_eq!(fresh.daily_goal, DailyGoal::Minutes(15));

        let snap = db.load_dashboard_snapshot()?;
        assert!(snap.is_empty());
        assert_eq!(snap.total_reviews, 0);
        assert!(snap.kana_stats.is_empty());
        assert!(snap.card_pitch_summaries.is_empty());
        assert!(db.get_fsrs_state(1)?.is_none());

        let loaded_workspace = db.load_deck_workspace_metadata()?;
        assert_eq!(loaded_workspace.active_deck, Some(config));
        assert!(loaded_workspace.is_card_excluded("Core 2k", 2));
        assert_eq!(db.load_imported_cards("Core 2k")?.len(), 2);
        Ok(())
    }

    #[test]
    fn reference_verification_cache_and_auto_exclusions_respect_manual_restores() -> Result<()> {
        let mut db = KotodamaDb::open_in_memory()?;
        let now = ts(2026, 12, 8, 12);
        let record = ReferenceVerificationRecord {
            audio_sha256: "deadbeef".to_string(),
            canonical_target_key: "くつ:LH".to_string(),
            passed: false,
            mora_accuracy_percent: Some(25.0),
            pitch_matched: Some(false),
            issues: vec![AudioQualityIssue::CanonicalMoraMismatch {
                mora_accuracy_percent: 25.0,
                expected_kana: "くつ".to_string(),
                recognized_summary: "a r i".to_string(),
            }],
            reference_realization: Some(ReferenceRealization {
                reference_kana: "あり".to_string(),
                mora_units: Vec::new(),
                pitch_levels: Vec::new(),
            }),
            pitch_contrast_st: Some(4.5),
            verified_at: now,
        };
        assert!(db.get_reference_verification("deadbeef", "くつ:LH")?.is_none());
        db.upsert_reference_verification(&record)?;
        assert_eq!(
            db.get_reference_verification("deadbeef", "くつ:LH")?,
            Some(record)
        );

        let failure = vec![(
            42_i64,
            "靴 (くつ)".to_string(),
            "Reading/audio mismatch (25% match for 'くつ')".to_string(),
        )];
        let empty_recheck = HashSet::new();
        assert_eq!(
            db.apply_canonical_auto_exclusions("Core 2k", &failure, &empty_recheck)?,
            1
        );
        let ws = db.load_deck_workspace_metadata()?;
        assert!(ws.is_card_excluded("Core 2k", 42));
        assert_eq!(
            ws.excluded_entries_with_reasons_for_deck("Core 2k"),
            vec![(
                42,
                "靴 (くつ)".to_string(),
                Some("Reading/audio mismatch (25% match for 'くつ')".to_string())
            )]
        );

        // User manually restores card 42 -> tombstone (deleted = 1) must block re-exclusion on unchanged audio.
        let mut restored_ws = ws;
        assert!(restored_ws.restore_card("Core 2k", 42));
        db.save_deck_workspace_metadata(&restored_ws)?;
        assert_eq!(
            db.apply_canonical_auto_exclusions("Core 2k", &failure, &empty_recheck)?,
            0
        );
        assert!(!db.load_deck_workspace_metadata()?.is_card_excluded("Core 2k", 42));

        // If the audio/content changes (in force_recheck_card_ids), auto-exclusion re-applies.
        let recheck = HashSet::from([42_i64]);
        assert_eq!(
            db.apply_canonical_auto_exclusions("Core 2k", &failure, &recheck)?,
            1
        );
        assert!(db.load_deck_workspace_metadata()?.is_card_excluded("Core 2k", 42));
        Ok(())
    }

    #[test]
    fn batched_sync_and_audio_file_cache_persist_atomically_in_single_transaction() -> Result<()> {
        let mut db = KotodamaDb::open_in_memory()?;
        let config = sample_deck_config("Core 2k");
        let cards: Vec<AnkiCard> = (1..=50_i64)
            .map(|id| {
                let mut c = sample_card("Core 2k", id, "水", "みず");
                c.word_audio_sha256 = Some(format!("sha_{id}"));
                c
            })
            .collect();
        let cache_entries: Vec<CachedAudioFileValidation> = (1..=50_i64)
            .map(|id| CachedAudioFileValidation {
                file_path: format!("/media/clip_{id}.wav"),
                file_size: 4096 + id as u64,
                modified_secs: 1_700_000_000 + id,
                modified_nanos: 123,
                audio_sha256: format!("sha_{id}"),
                issues: Vec::new(),
            })
            .collect();
        let report = DeckAudioReport {
            total_cards: cards.len(),
            total_clips_checked: cards.len(),
            ..DeckAudioReport::default()
        };

        let sync_report = db.sync_imported_deck_with_audio_cache(
            &config,
            &cards,
            &report,
            &cache_entries,
        )?;
        assert_eq!(sync_report.added_cards, 50);
        assert_eq!(db.load_imported_cards("Core 2k")?.len(), 50);
        let loaded_cache = db.load_audio_file_cache()?;
        assert_eq!(loaded_cache.len(), 50);
        assert_eq!(
            loaded_cache["/media/clip_10.wav"].audio_sha256,
            "sha_10"
        );

        let bad_config = DeckConfig {
            deck_name: String::new(),
            ..config
        };
        assert!(
            db.sync_imported_deck_with_audio_cache(&bad_config, &[], &report, &[])
                .is_err()
        );
        assert_eq!(db.load_imported_cards("Core 2k")?.len(), 50);
        Ok(())
    }
}
