// SPDX-License-Identifier: MPL-2.0

use std::collections::{BTreeSet, HashMap};

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, params};

use super::migrations::read_device_id_conn;
use super::{
    KotodamaDb, format_utc, insert_review_log_conn, now_millis, parse_utc, row_to_review_log,
    upsert_fsrs_state_conn,
};
use crate::models::{
    LwwExclusionRecord, LwwFieldMappingRecord, LwwMergeOutcome, LwwSettingRecord, MoraAttempt,
    ReviewLogEntry, ReviewMergeReport, SyncReviewEvent,
};
use crate::scoring::fsrs_bridge::FsrsScheduler;

impl KotodamaDb {
    /// Recomputes every card's [`FsrsCardState`](crate::models::FsrsCardState) deterministically from `review_logs`.
    pub fn rebuild_fsrs_states_from_review_logs(
        &mut self,
        scheduler: &FsrsScheduler,
    ) -> Result<usize> {
        let reviews = self.list_review_logs(None)?;
        let replayed = scheduler.replay_all_cards(&reviews)?;

        let tx = self
            .conn
            .transaction()
            .context("Failed to start FSRS state rebuild transaction")?;
        tx.execute("DELETE FROM fsrs_card_states", [])
            .context("Failed to clear fsrs_card_states before replay")?;
        for state in replayed.values() {
            upsert_fsrs_state_conn(&tx, state)?;
        }
        tx.commit()
            .context("Failed to commit FSRS state rebuild transaction")?;
        Ok(replayed.len())
    }

    /// Recomputes `kana_confusion_counts` deterministically from `mora_attempts`.
    pub fn rebuild_kana_confusion_counts(&mut self) -> Result<usize> {
        let tx = self
            .conn
            .transaction()
            .context("Failed to start kana_confusion_counts rebuild transaction")?;
        tx.execute("DELETE FROM kana_confusion_counts", [])
            .context("Failed to clear kana_confusion_counts before rebuild")?;
        tx.execute(
            "INSERT INTO kana_confusion_counts (expected_kana, heard_label, count)
             SELECT expected_kana,
                    CASE
                        WHEN is_correct != 0 THEN expected_kana
                        ELSE COALESCE(NULLIF(TRIM(heard_kana), ''), 'unknown')
                    END AS heard_label,
                    COUNT(*)
             FROM mora_attempts
             GROUP BY expected_kana, heard_label",
            [],
        )
        .context("Failed to rebuild kana_confusion_counts from mora_attempts")?;

        let count = usize::try_from(
            tx.query_row("SELECT COUNT(*) FROM kana_confusion_counts", [], |row| {
                row.get::<_, i64>(0)
            })
            .context("Failed to count rebuilt kana_confusion_counts rows")?,
        )
        .unwrap_or(0);
        tx.commit()
            .context("Failed to commit kana_confusion_counts rebuild transaction")?;
        Ok(count)
    }

    /// Exports all persisted review log events and their child mora attempts for sync.
    pub fn export_review_events(&self) -> Result<Vec<SyncReviewEvent>> {
        let mut reviews = self.list_review_logs(None)?;
        reviews.sort_by(|left, right| {
            left.reviewed_at
                .cmp(&right.reviewed_at)
                .then_with(|| left.event_id.cmp(&right.event_id))
                .then_with(|| left.id.cmp(&right.id))
        });

        let mut attempts_by_review_id: HashMap<i64, Vec<MoraAttempt>> = HashMap::new();
        let mut attempts_by_event_id: HashMap<String, Vec<MoraAttempt>> = HashMap::new();
        {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT event_id, device_id, review_id, review_event_id, card_id,
                            expected_kana, heard_kana, confidence, recorded_at
                     FROM mora_attempts
                     ORDER BY recorded_at ASC, id ASC",
                )
                .context("Failed to prepare mora_attempts export query")?;
            let rows = stmt
                .query_map([], |row| {
                    let event_id: Option<String> = row.get(0)?;
                    let device_id: Option<String> = row.get(1)?;
                    let review_id: Option<i64> = row.get(2)?;
                    let review_event_id: Option<String> = row.get(3)?;
                    let card_id: i64 = row.get(4)?;
                    let expected_kana: String = row.get(5)?;
                    let heard_kana: Option<String> = row.get(6)?;
                    let confidence = row.get::<_, f64>(7)? as f32;
                    let recorded_raw: String = row.get(8)?;
                    Ok((
                        review_id,
                        review_event_id,
                        event_id,
                        device_id,
                        card_id,
                        expected_kana,
                        heard_kana,
                        confidence,
                        recorded_raw,
                    ))
                })
                .context("Failed to query mora_attempts for export")?;

            for row in rows {
                let (
                    review_id,
                    review_event_id,
                    event_id,
                    device_id,
                    card_id,
                    expected_kana,
                    heard_kana,
                    confidence,
                    recorded_raw,
                ) = row.context("Failed to read mora_attempts export row")?;
                let attempt = MoraAttempt {
                    event_id,
                    device_id,
                    card_id,
                    expected_kana,
                    heard_kana,
                    confidence,
                    recorded_at: parse_utc(&recorded_raw)?,
                };
                if let Some(ev_id) = review_event_id {
                    attempts_by_event_id.entry(ev_id).or_default().push(attempt);
                } else if let Some(rev_id) = review_id {
                    attempts_by_review_id
                        .entry(rev_id)
                        .or_default()
                        .push(attempt);
                }
            }
        }

        let mut events = Vec::with_capacity(reviews.len());
        for review in reviews {
            let mora_attempts = review
                .event_id
                .as_deref()
                .and_then(|eid| attempts_by_event_id.remove(eid))
                .or_else(|| review.id.and_then(|id| attempts_by_review_id.remove(&id)))
                .unwrap_or_default();
            events.push(SyncReviewEvent {
                review,
                mora_attempts,
            });
        }
        Ok(events)
    }

    /// Idempotently merges remote [`SyncReviewEvent`] records by `event_id` and replays FSRS state for affected cards.
    pub fn merge_review_events(
        &mut self,
        events: &[SyncReviewEvent],
        scheduler: &FsrsScheduler,
    ) -> Result<ReviewMergeReport> {
        for event in events {
            let Some(review_eid) = event.review.event_id.as_deref().map(str::trim) else {
                bail!("Incoming SyncReviewEvent is missing required review.event_id");
            };
            if review_eid.is_empty() {
                bail!("Incoming SyncReviewEvent review.event_id cannot be blank");
            }
            for attempt in &event.mora_attempts {
                let Some(attempt_eid) = attempt.event_id.as_deref().map(str::trim) else {
                    bail!("Incoming MoraAttempt is missing required event_id");
                };
                if attempt_eid.is_empty() {
                    bail!("Incoming MoraAttempt event_id cannot be blank");
                }
            }
        }

        let local_device_id = read_device_id_conn(&self.conn)?;
        let tx = self
            .conn
            .transaction()
            .context("Failed to start review merge transaction")?;

        let mut report = ReviewMergeReport::default();
        let mut touched_cards: BTreeSet<i64> = BTreeSet::new();

        {
            let mut lookup_review = tx
                .prepare("SELECT id FROM review_logs WHERE event_id = ?1")
                .context("Failed to prepare review event_id lookup")?;
            let mut lookup_attempt = tx
                .prepare("SELECT 1 FROM mora_attempts WHERE event_id = ?1")
                .context("Failed to prepare mora_attempt event_id lookup")?;
            let mut insert_attempt = tx
                .prepare(
                    "INSERT INTO mora_attempts (
                         event_id, device_id, review_id, review_event_id, card_id,
                         expected_kana, heard_kana, is_correct, confidence, recorded_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                )
                .context("Failed to prepare merged mora_attempt insert")?;
            let mut upsert_confusion = tx
                .prepare(
                    "INSERT INTO kana_confusion_counts (expected_kana, heard_label, count)
                     VALUES (?1, ?2, 1)
                     ON CONFLICT(expected_kana, heard_label) DO UPDATE SET
                         count = kana_confusion_counts.count + 1",
                )
                .context("Failed to prepare merged kana_confusion_counts upsert")?;

            for event in events {
                let review_event_id = event
                    .review
                    .event_id
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("");
                let existing_review_id: Option<i64> = lookup_review
                    .query_row(params![review_event_id], |row| row.get(0))
                    .optional()
                    .with_context(|| format!("Failed to check review event_id '{review_event_id}'"))?;

                let parent_review_id = match existing_review_id {
                    Some(existing_id) => {
                        report.duplicate_reviews_skipped =
                            report.duplicate_reviews_skipped.saturating_add(1);
                        existing_id
                    }
                    None => {
                        let (new_id, _) =
                            insert_review_log_conn(&tx, &event.review, &local_device_id)?;
                        report.inserted_reviews = report.inserted_reviews.saturating_add(1);
                        touched_cards.insert(event.review.card_id);
                        new_id
                    }
                };

                for attempt in &event.mora_attempts {
                    let attempt_event_id =
                        attempt.event_id.as_deref().map(str::trim).unwrap_or("");
                    let attempt_exists: bool = lookup_attempt
                        .query_row(params![attempt_event_id], |row| row.get::<_, i64>(0))
                        .optional()
                        .with_context(|| {
                            format!("Failed to check mora_attempt event_id '{attempt_event_id}'")
                        })?
                        .is_some();

                    if attempt_exists {
                        report.duplicate_attempts_skipped =
                            report.duplicate_attempts_skipped.saturating_add(1);
                        continue;
                    }

                    let is_correct = attempt.is_correct();
                    let heard_label = if is_correct {
                        attempt.expected_kana.as_str()
                    } else {
                        attempt.heard_label()
                    };
                    let attempt_device_id = super::resolve_device_id(
                        attempt.device_id.as_deref(),
                        event
                            .review
                            .device_id
                            .as_deref()
                            .unwrap_or(&local_device_id),
                    );

                    insert_attempt
                        .execute(params![
                            attempt_event_id,
                            attempt_device_id,
                            parent_review_id,
                            review_event_id,
                            attempt.card_id,
                            attempt.expected_kana,
                            attempt.heard_kana.as_deref(),
                            i64::from(is_correct),
                            f64::from(attempt.confidence),
                            format_utc(attempt.recorded_at),
                        ])
                        .with_context(|| {
                            format!("Failed to insert merged mora_attempt '{attempt_event_id}'")
                        })?;

                    upsert_confusion
                        .execute(params![attempt.expected_kana, heard_label])
                        .with_context(|| {
                            format!(
                                "Failed to increment kana confusion count for '{}' -> '{}'",
                                attempt.expected_kana, heard_label
                            )
                        })?;

                    report.inserted_mora_attempts = report.inserted_mora_attempts.saturating_add(1);
                }
            }
        }

        for &card_id in &touched_cards {
            let card_reviews = load_card_reviews_conn(&tx, card_id)?;
            if let Some(replayed_state) = scheduler.replay_card_history(card_id, &card_reviews)? {
                upsert_fsrs_state_conn(&tx, &replayed_state)?;
                report.replayed_cards = report.replayed_cards.saturating_add(1);
            }
        }

        tx.commit()
            .context("Failed to commit review merge transaction")?;
        Ok(report)
    }

    /// Merges remote per-deck card exclusions and tombstones using Last-Write-Wins timestamps.
    pub fn merge_excluded_cards_lww(
        &mut self,
        records: &[LwwExclusionRecord],
    ) -> Result<LwwMergeOutcome> {
        let tx = self
            .conn
            .transaction()
            .context("Failed to start excluded_cards LWW merge transaction")?;
        let mut outcome = LwwMergeOutcome::default();

        {
            let mut select_stmt = tx
                .prepare(
                    "SELECT updated_at_ms, deleted
                     FROM excluded_cards
                     WHERE deck_name = ?1 AND card_id = ?2",
                )
                .context("Failed to prepare excluded_cards LWW lookup")?;
            let mut upsert_stmt = tx
                .prepare(
                    "INSERT INTO excluded_cards (deck_name, card_id, display_label, updated_at_ms, deleted)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(deck_name, card_id) DO UPDATE SET
                         display_label = excluded.display_label,
                         updated_at_ms = excluded.updated_at_ms,
                         deleted = excluded.deleted",
                )
                .context("Failed to prepare excluded_cards LWW upsert")?;

            for rec in records {
                let existing = select_stmt
                    .query_row(params![rec.deck_name, rec.card_id], |row| {
                        Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)? != 0))
                    })
                    .optional()
                    .context("Failed to read existing excluded_cards LWW state")?;

                if should_apply_lww(existing, rec.updated_at_ms, rec.deleted) {
                    upsert_stmt
                        .execute(params![
                            rec.deck_name,
                            rec.card_id,
                            rec.display_label,
                            rec.updated_at_ms,
                            i64::from(rec.deleted),
                        ])
                        .context("Failed to apply excluded_cards LWW record")?;
                    outcome.applied = outcome.applied.saturating_add(1);
                } else {
                    outcome.skipped_stale = outcome.skipped_stale.saturating_add(1);
                }
            }
        }

        tx.commit()
            .context("Failed to commit excluded_cards LWW merge transaction")?;
        Ok(outcome)
    }

    /// Merges remote per-deck field mappings and tombstones using Last-Write-Wins timestamps.
    pub fn merge_field_mappings_lww(
        &mut self,
        records: &[LwwFieldMappingRecord],
    ) -> Result<LwwMergeOutcome> {
        let tx = self
            .conn
            .transaction()
            .context("Failed to start deck_field_mappings LWW merge transaction")?;
        let mut outcome = LwwMergeOutcome::default();

        {
            let mut select_stmt = tx
                .prepare(
                    "SELECT updated_at_ms, deleted
                     FROM deck_field_mappings
                     WHERE deck_name = ?1",
                )
                .context("Failed to prepare deck_field_mappings LWW lookup")?;
            let mut upsert_stmt = tx
                .prepare(
                    "INSERT INTO deck_field_mappings (deck_name, field_mapping_json, updated_at_ms, deleted)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(deck_name) DO UPDATE SET
                         field_mapping_json = excluded.field_mapping_json,
                         updated_at_ms = excluded.updated_at_ms,
                         deleted = excluded.deleted",
                )
                .context("Failed to prepare deck_field_mappings LWW upsert")?;

            for rec in records {
                let existing = select_stmt
                    .query_row(params![rec.deck_name], |row| {
                        Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)? != 0))
                    })
                    .optional()
                    .context("Failed to read existing deck_field_mappings LWW state")?;

                if should_apply_lww(existing, rec.updated_at_ms, rec.deleted) {
                    let mapping_json = serde_json::to_string(&rec.field_mapping).with_context(|| {
                        format!("Failed to serialize FieldMapping for '{}'", rec.deck_name)
                    })?;
                    upsert_stmt
                        .execute(params![
                            rec.deck_name,
                            mapping_json,
                            rec.updated_at_ms,
                            i64::from(rec.deleted),
                        ])
                        .context("Failed to apply deck_field_mappings LWW record")?;
                    outcome.applied = outcome.applied.saturating_add(1);
                } else {
                    outcome.skipped_stale = outcome.skipped_stale.saturating_add(1);
                }
            }
        }

        tx.commit()
            .context("Failed to commit deck_field_mappings LWW merge transaction")?;
        Ok(outcome)
    }

    /// Merges remote key-value `app_settings` records and tombstones using Last-Write-Wins timestamps.
    pub fn merge_app_settings_lww(
        &mut self,
        records: &[LwwSettingRecord],
    ) -> Result<LwwMergeOutcome> {
        let tx = self
            .conn
            .transaction()
            .context("Failed to start app_settings LWW merge transaction")?;
        let mut outcome = LwwMergeOutcome::default();

        {
            let mut select_stmt = tx
                .prepare(
                    "SELECT updated_at_ms, deleted
                     FROM app_settings
                     WHERE setting_key = ?1",
                )
                .context("Failed to prepare app_settings LWW lookup")?;
            let mut upsert_stmt = tx
                .prepare(
                    "INSERT INTO app_settings (setting_key, value_json, updated_at_ms, deleted)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(setting_key) DO UPDATE SET
                         value_json = excluded.value_json,
                         updated_at_ms = excluded.updated_at_ms,
                         deleted = excluded.deleted",
                )
                .context("Failed to prepare app_settings LWW upsert")?;

            for rec in records {
                let existing = select_stmt
                    .query_row(params![rec.setting_key], |row| {
                        Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)? != 0))
                    })
                    .optional()
                    .context("Failed to read existing app_settings LWW state")?;

                if should_apply_lww(existing, rec.updated_at_ms, rec.deleted) {
                    upsert_stmt
                        .execute(params![
                            rec.setting_key,
                            rec.value_json,
                            rec.updated_at_ms,
                            i64::from(rec.deleted),
                        ])
                        .context("Failed to apply app_settings LWW record")?;
                    outcome.applied = outcome.applied.saturating_add(1);
                } else {
                    outcome.skipped_stale = outcome.skipped_stale.saturating_add(1);
                }
            }
        }

        tx.commit()
            .context("Failed to commit app_settings LWW merge transaction")?;
        Ok(outcome)
    }

    /// Loads a non-deleted sync-safe setting entry from `app_settings` by `setting_key`.
    pub fn load_app_setting(&self, setting_key: &str) -> Result<Option<LwwSettingRecord>> {
        self.conn
            .query_row(
                "SELECT setting_key, value_json, updated_at_ms, deleted
                 FROM app_settings
                 WHERE setting_key = ?1 AND deleted = 0",
                params![setting_key],
                |row| {
                    Ok(LwwSettingRecord {
                        setting_key: row.get(0)?,
                        value_json: row.get(1)?,
                        updated_at_ms: row.get(2)?,
                        deleted: row.get::<_, i64>(3)? != 0,
                    })
                },
            )
            .optional()
            .with_context(|| format!("Failed to load app_setting '{setting_key}'"))
    }

    /// Saves or updates a sync-safe setting entry in `app_settings` stamped with the current UTC time.
    pub fn save_app_setting(
        &mut self,
        setting_key: &str,
        value_json: &str,
    ) -> Result<LwwSettingRecord> {
        let updated_at_ms = now_millis();
        self.conn
            .execute(
                "INSERT INTO app_settings (setting_key, value_json, updated_at_ms, deleted)
                 VALUES (?1, ?2, ?3, 0)
                 ON CONFLICT(setting_key) DO UPDATE SET
                     value_json = excluded.value_json,
                     updated_at_ms = excluded.updated_at_ms,
                     deleted = 0",
                params![setting_key, value_json, updated_at_ms],
            )
            .with_context(|| format!("Failed to save app_setting '{setting_key}'"))?;

        Ok(LwwSettingRecord {
            setting_key: setting_key.to_string(),
            value_json: value_json.to_string(),
            updated_at_ms,
            deleted: false,
        })
    }
}

fn should_apply_lww(
    existing: Option<(i64, bool)>,
    incoming_updated_at_ms: i64,
    incoming_deleted: bool,
) -> bool {
    match existing {
        None => true,
        Some((existing_ts, existing_deleted)) => {
            incoming_updated_at_ms > existing_ts
                || (incoming_updated_at_ms == existing_ts && incoming_deleted && !existing_deleted)
        }
    }
}

fn load_card_reviews_conn(conn: &Connection, card_id: i64) -> Result<Vec<ReviewLogEntry>> {
    let mut stmt = conn
        .prepare(
            "SELECT id, event_id, device_id, card_id, deck_name, word, kana, practice_mode,
                    mora_accuracy_percent, pitch_error_percent, dtw_distance,
                    combined_score_percent, recommended_rating, applied_rating,
                    was_manual_override, duration_ms, reviewed_at
             FROM review_logs
             WHERE card_id = ?1
             ORDER BY reviewed_at ASC, event_id ASC, id ASC",
        )
        .with_context(|| format!("Failed to prepare review_logs query for card {card_id}"))?;

    stmt.query_map(params![card_id], row_to_review_log)
        .with_context(|| format!("Failed to query review_logs for card {card_id}"))?
        .map(|res| {
            res.context("Failed to read card review log row")?
                .context("Failed to parse card review log row")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, Duration, TimeZone, Utc};

    use super::*;
    use crate::models::{
        AnkiCard, CombinedScoreBreakdown, DailyGoal, FieldMapping, FsrsRating, PracticeMode,
        ScoreThresholds,
    };
    use crate::scoring::pitch::combine_practice_score;

    fn build_lww_field_mapping_record(
        deck_name: &str,
        field_mapping: FieldMapping,
        updated_at_ms: i64,
        deleted: bool,
    ) -> LwwFieldMappingRecord {
        LwwFieldMappingRecord {
            deck_name: deck_name.to_string(),
            field_mapping,
            updated_at_ms,
            deleted,
        }
    }

    fn ts(year: i32, month: u32, day: u32, hour: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(year, month, day, hour, 0, 0)
            .single()
            .unwrap_or_else(Utc::now)
    }

    fn test_card(card_id: i64) -> AnkiCard {
        AnkiCard {
            card_id,
            note_id: card_id * 10,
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
            audio_issues: Vec::new(),
            last_pitch_error_percent: None,
        }
    }

    fn make_sync_event(
        event_id: &str,
        device_id: &str,
        card_id: i64,
        rating: FsrsRating,
        reviewed_at: DateTime<Utc>,
        attempts: Vec<(&str, Option<&str>)>,
    ) -> SyncReviewEvent {
        let mut mora_attempts = Vec::with_capacity(attempts.len());
        for (idx, (expected, heard)) in attempts.into_iter().enumerate() {
            mora_attempts.push(MoraAttempt {
                event_id: Some(format!("{event_id}-m{idx}")),
                device_id: Some(device_id.to_string()),
                card_id,
                expected_kana: expected.to_string(),
                heard_kana: heard.map(str::to_string),
                confidence: if heard == Some(expected) { 0.94 } else { 0.41 },
                recorded_at: reviewed_at,
            });
        }
        SyncReviewEvent {
            review: ReviewLogEntry {
                id: None,
                event_id: Some(event_id.to_string()),
                device_id: Some(device_id.to_string()),
                card_id,
                deck_name: "Core 2k".to_string(),
                word: "橋".to_string(),
                kana: "はし".to_string(),
                practice_mode: PracticeMode::CombinedShadowing,
                mora_accuracy_percent: Some(85.0),
                pitch_error_percent: Some(12.0),
                dtw_distance: Some(0.65),
                combined_score_percent: 86.5,
                recommended_rating: rating,
                applied_rating: rating,
                was_manual_override: false,
                duration_ms: 1400,
                reviewed_at,
            },
            mora_attempts,
        }
    }

    #[test]
    fn rebuild_fsrs_states_and_kana_confusion_reproduce_live_db_after_wipe() -> Result<()> {
        let mut db = KotodamaDb::open_in_memory()?;
        let scheduler = FsrsScheduler::default_scheduler()?;
        let thresholds = ScoreThresholds::default();
        let card = test_card(301);
        let t1 = ts(2026, 12, 1, 9);
        let t2 = t1 + Duration::days(2);

        let b_good = combine_practice_score(
            PracticeMode::CombinedShadowing,
            Some(85.0),
            Some(15.0),
            &thresholds,
        )?;
        let b_again: CombinedScoreBreakdown = combine_practice_score(
            PracticeMode::CombinedShadowing,
            Some(25.0),
            Some(70.0),
            &thresholds,
        )?;

        let attempts_1 = vec![
            MoraAttempt {
                event_id: None,
                device_id: None,
                card_id: card.card_id,
                expected_kana: "は".to_string(),
                heard_kana: Some("は".to_string()),
                confidence: 0.92,
                recorded_at: t1,
            },
            MoraAttempt {
                event_id: None,
                device_id: None,
                card_id: card.card_id,
                expected_kana: "し".to_string(),
                heard_kana: Some("ち".to_string()),
                confidence: 0.45,
                recorded_at: t1,
            },
        ];

        let (_, _, _) = scheduler.record_review_with_streak_minutes_on_date(
            &mut db,
            &card,
            &b_good,
            &attempts_1,
            &thresholds,
            None,
            Some(0.7),
            1500,
            1,
            DailyGoal::Cards(10),
            t1,
            t1.date_naive(),
        )?;
        let (_, outcome_2, _) = scheduler.record_review_with_streak_minutes_on_date(
            &mut db,
            &card,
            &b_again,
            &[],
            &thresholds,
            None,
            Some(2.1),
            1200,
            1,
            DailyGoal::Cards(10),
            t2,
            t2.date_naive(),
        )?;

        // Wipe derived tables and verify deterministic replay & rebuild restore identical state.
        db.conn.execute("DELETE FROM fsrs_card_states", [])?;
        db.conn.execute("DELETE FROM kana_confusion_counts", [])?;

        assert_eq!(db.rebuild_fsrs_states_from_review_logs(&scheduler)?, 1);
        assert_eq!(db.get_fsrs_state(301)?, Some(outcome_2.next_state));

        assert_eq!(db.rebuild_kana_confusion_counts()?, 2);
        let shi = db.get_kana_stats("し")?.expect("し stats should exist");
        assert_eq!(shi.total_attempts, 1);
        assert_eq!(shi.correct_attempts, 0);
        assert_eq!(shi.mistake_counts.get("ち"), Some(&1));
        Ok(())
    }

    #[test]
    fn two_device_split_brain_merge_converges_identically_and_is_idempotent() -> Result<()> {
        let mut dev_a = KotodamaDb::open_in_memory()?;
        let mut dev_b = KotodamaDb::open_in_memory()?;
        let scheduler = FsrsScheduler::default_scheduler()?;

        let t0 = ts(2026, 12, 1, 8);
        let t1 = ts(2026, 12, 2, 10);
        let t2 = ts(2026, 12, 3, 12);
        let t_tie = ts(2026, 12, 4, 15);

        let a1 = make_sync_event(
            "a-1",
            "dev-a",
            55,
            FsrsRating::Good,
            t0,
            vec![("は", Some("は")), ("し", Some("す"))],
        );
        let b1 = make_sync_event(
            "b-1",
            "dev-b",
            55,
            FsrsRating::Easy,
            t1,
            vec![("は", Some("は")), ("し", Some("し"))],
        );
        let a2 = make_sync_event(
            "a-2",
            "dev-a",
            55,
            FsrsRating::Again,
            t2,
            vec![("し", None)],
        );
        let b_tie = make_sync_event(
            "b-tie-2",
            "dev-b",
            55,
            FsrsRating::Good,
            t_tie,
            vec![("は", Some("は"))],
        );
        let a_tie = make_sync_event(
            "a-tie-1",
            "dev-a",
            55,
            FsrsRating::Hard,
            t_tie,
            vec![("し", Some("し"))],
        );

        dev_a.merge_review_events(&[a1.clone(), a2.clone(), a_tie.clone()], &scheduler)?;
        dev_b.merge_review_events(&[b1.clone(), b_tie.clone()], &scheduler)?;

        let export_from_a = dev_a.export_review_events()?;
        let export_from_b = dev_b.export_review_events()?;

        // Merge in opposite orders across devices.
        let r_b_to_a = dev_a.merge_review_events(&export_from_b, &scheduler)?;
        assert_eq!(r_b_to_a.inserted_reviews, 2);
        assert_eq!(r_b_to_a.duplicate_reviews_skipped, 0);
        assert_eq!(r_b_to_a.inserted_mora_attempts, 3);
        assert_eq!(r_b_to_a.replayed_cards, 1);

        let r_a_to_b = dev_b.merge_review_events(&export_from_a, &scheduler)?;
        assert_eq!(r_a_to_b.inserted_reviews, 3);
        assert_eq!(r_a_to_b.duplicate_reviews_skipped, 0);
        assert_eq!(r_a_to_b.inserted_mora_attempts, 4);
        assert_eq!(r_a_to_b.replayed_cards, 1);

        assert_eq!(dev_a.get_fsrs_state(55)?, dev_b.get_fsrs_state(55)?);
        assert_eq!(dev_a.list_all_kana_stats()?, dev_b.list_all_kana_stats()?);
        assert_eq!(
            dev_a.list_review_logs(None)?.len(),
            dev_b.list_review_logs(None)?.len()
        );

        // Re-applying the same batch is strictly idempotent and never double-counts kana stats.
        let kana_before = dev_a.list_all_kana_stats()?;
        let state_before = dev_a.get_fsrs_state(55)?;
        let repeat = dev_a.merge_review_events(&export_from_b, &scheduler)?;
        assert_eq!(repeat.inserted_reviews, 0);
        assert_eq!(repeat.duplicate_reviews_skipped, 2);
        assert_eq!(repeat.inserted_mora_attempts, 0);
        assert_eq!(repeat.duplicate_attempts_skipped, 3);
        assert_eq!(repeat.replayed_cards, 0);
        assert_eq!(dev_a.list_all_kana_stats()?, kana_before);
        assert_eq!(dev_a.get_fsrs_state(55)?, state_before);

        // Missing event_id is rejected cleanly.
        let mut invalid = a1;
        invalid.review.event_id = None;
        assert!(dev_a.merge_review_events(&[invalid], &scheduler).is_err());
        Ok(())
    }

    #[test]
    fn lww_merges_handle_newer_stale_tombstone_revival_and_ties() -> Result<()> {
        let mut db = KotodamaDb::open_in_memory()?;

        // Exclusions LWW: insert -> stale ignored -> tombstone deletes -> newer revives -> tie tombstone wins.
        let o1 = db.merge_excluded_cards_lww(&[LwwExclusionRecord {
            deck_name: "Core 2k".to_string(),
            card_id: 10,
            display_label: "水 (みず)".to_string(),
            updated_at_ms: 100,
            deleted: false,
        }])?;
        assert_eq!(o1.applied, 1);
        assert!(db.load_deck_workspace_metadata()?.is_card_excluded("Core 2k", 10));

        let stale = db.merge_excluded_cards_lww(&[LwwExclusionRecord {
            deck_name: "Core 2k".to_string(),
            card_id: 10,
            display_label: "stale".to_string(),
            updated_at_ms: 90,
            deleted: true,
        }])?;
        assert_eq!(stale.skipped_stale, 1);
        assert!(db.load_deck_workspace_metadata()?.is_card_excluded("Core 2k", 10));

        let tombstoned = db.merge_excluded_cards_lww(&[LwwExclusionRecord {
            deck_name: "Core 2k".to_string(),
            card_id: 10,
            display_label: "水 (みず)".to_string(),
            updated_at_ms: 200,
            deleted: true,
        }])?;
        assert_eq!(tombstoned.applied, 1);
        assert!(!db.load_deck_workspace_metadata()?.is_card_excluded("Core 2k", 10));

        let revived = db.merge_excluded_cards_lww(&[LwwExclusionRecord {
            deck_name: "Core 2k".to_string(),
            card_id: 10,
            display_label: "水 (みず)".to_string(),
            updated_at_ms: 300,
            deleted: false,
        }])?;
        assert_eq!(revived.applied, 1);
        assert!(db.load_deck_workspace_metadata()?.is_card_excluded("Core 2k", 10));

        // Equal timestamp: tombstone beats active deterministically, and active does not beat tombstone.
        let tie_del = db.merge_excluded_cards_lww(&[LwwExclusionRecord {
            deck_name: "Core 2k".to_string(),
            card_id: 10,
            display_label: "水 (みず)".to_string(),
            updated_at_ms: 300,
            deleted: true,
        }])?;
        assert_eq!(tie_del.applied, 1);
        let tie_revive = db.merge_excluded_cards_lww(&[LwwExclusionRecord {
            deck_name: "Core 2k".to_string(),
            card_id: 10,
            display_label: "水 (みず)".to_string(),
            updated_at_ms: 300,
            deleted: false,
        }])?;
        assert_eq!(tie_revive.skipped_stale, 1);

        // Field mappings LWW.
        let mapping_v1 = FieldMapping {
            word_field: "Expression".to_string(),
            kana_field: "Reading".to_string(),
            sentence_field: None,
            sentence_kana_field: None,
            word_audio_field: "Audio".to_string(),
            sentence_audio_field: None,
        };
        let mut mapping_v2 = mapping_v1.clone();
        mapping_v2.sentence_field = Some("Sentence".to_string());

        db.merge_field_mappings_lww(&[build_lww_field_mapping_record(
            "Core 2k",
            mapping_v2.clone(),
            500,
            false,
        )])?;
        let map_res = db.merge_field_mappings_lww(&[build_lww_field_mapping_record(
            "Core 2k",
            mapping_v1,
            400,
            false,
        )])?;
        assert_eq!(map_res.skipped_stale, 1);
        assert_eq!(
            db.load_deck_workspace_metadata()?.saved_mappings.get("Core 2k"),
            Some(&mapping_v2)
        );

        // Settings LWW.
        let saved = db.save_app_setting("blind_mode", "true")?;
        assert_eq!(
            db.load_app_setting("blind_mode")?.map(|s| s.value_json),
            Some("true".to_string())
        );
        let s_res = db.merge_app_settings_lww(&[
            LwwSettingRecord {
                setting_key: "blind_mode".to_string(),
                value_json: "false".to_string(),
                updated_at_ms: saved.updated_at_ms - 1,
                deleted: false,
            },
            LwwSettingRecord {
                setting_key: "blind_mode".to_string(),
                value_json: "false".to_string(),
                updated_at_ms: saved.updated_at_ms + 10,
                deleted: false,
            },
        ])?;
        assert_eq!(s_res.skipped_stale, 1);
        assert_eq!(s_res.applied, 1);
        assert_eq!(
            db.load_app_setting("blind_mode")?.map(|s| s.value_json),
            Some("false".to_string())
        );
        Ok(())
    }
}
