// SPDX-License-Identifier: MPL-2.0

use anyhow::{Context, Result};
use chrono::NaiveDate;
use rusqlite::{Connection, params};

use crate::models::{
    DailyStreak, LearnerSkillProfile, SkillKey, SkillMasteryEntry,
};

use super::{KotodamaDb, load_daily_streak_conn, now_millis, save_daily_streak_conn};

impl KotodamaDb {
    /// Loads the persisted [`LearnerSkillProfile`] from SQLite, populating any newly added skills.
    pub fn load_skill_profile(&self) -> Result<LearnerSkillProfile> {
        let mut profile = LearnerSkillProfile::new();

        let state_row = self.conn.query_row(
            "SELECT sentence_length_ceiling, recent_sentence_scores_json, placement_tested_out, updated_at_ms
             FROM learner_profile_state
             WHERE id = 1",
            [],
            |row| {
                let ceiling = usize::try_from(row.get::<_, i64>(0)?).unwrap_or(8);
                let scores_json: String = row.get(1)?;
                let tested_out = row.get::<_, i64>(2)? != 0;
                let updated_at_ms: i64 = row.get(3)?;
                Ok((ceiling, scores_json, tested_out, updated_at_ms))
            },
        );

        if let Ok((ceiling, scores_json, tested_out, updated_at_ms)) = state_row {
            profile.sentence_length_ceiling = ceiling.clamp(
                LearnerSkillProfile::MIN_SENTENCE_CEILING,
                LearnerSkillProfile::MAX_SENTENCE_CEILING,
            );
            profile.recent_sentence_scores =
                serde_json::from_str(&scores_json).unwrap_or_default();
            profile.placement_tested_out = tested_out;
            profile.updated_at_ms = updated_at_ms;
        }

        let mut stmt = self
            .conn
            .prepare(
                "SELECT skill_key, mastery_percent, attempts, correct_count, updated_at_ms
                 FROM skill_mastery",
            )
            .context("Failed to prepare skill_mastery query")?;

        let rows = stmt
            .query_map([], |row| {
                let key_str: String = row.get(0)?;
                let mastery_percent: f32 = row.get::<_, f64>(1)? as f32;
                let attempts = u32::try_from(row.get::<_, i64>(2)?).unwrap_or(0);
                let correct_count = u32::try_from(row.get::<_, i64>(3)?).unwrap_or(0);
                let updated_at_ms: i64 = row.get(4)?;
                Ok((key_str, mastery_percent, attempts, correct_count, updated_at_ms))
            })
            .context("Failed to query skill_mastery rows")?;

        for row in rows {
            let (key_str, mastery_percent, attempts, correct_count, updated_at_ms) =
                row.context("Failed to decode skill_mastery row")?;
            if let Some(skill) = SkillKey::from_db_key(&key_str) {
                profile.skills.insert(
                    key_str,
                    SkillMasteryEntry {
                        skill,
                        mastery_percent: mastery_percent.clamp(0.0, 100.0),
                        attempts,
                        correct_count,
                        updated_at_ms,
                    },
                );
            }
        }

        Ok(profile)
    }

    /// Persists the full [`LearnerSkillProfile`] atomically in SQLite.
    pub fn save_skill_profile(&mut self, profile: &LearnerSkillProfile) -> Result<()> {
        let tx = self
            .conn
            .transaction()
            .context("Failed to start transaction for saving skill profile")?;

        save_skill_profile_conn(&tx, profile)?;

        tx.commit()
            .context("Failed to commit skill profile transaction")?;
        Ok(())
    }

    /// Records a graded skill attempt in SQLite and returns the updated [`LearnerSkillProfile`].
    pub fn record_skill_attempt(
        &mut self,
        skill: SkillKey,
        score_percent: f32,
        passed: bool,
    ) -> Result<LearnerSkillProfile> {
        let mut profile = self.load_skill_profile()?;
        profile.record_skill_attempt(skill, score_percent, passed, now_millis());
        self.save_skill_profile(&profile)?;
        Ok(profile)
    }

    /// Records a graded sentence shadowing score, scaling the Sentence Length Ceiling if needed.
    pub fn record_sentence_ceiling_score(
        &mut self,
        score_percent: f32,
    ) -> Result<LearnerSkillProfile> {
        let mut profile = self.load_skill_profile()?;
        profile.record_sentence_score(score_percent, now_millis());
        self.save_skill_profile(&profile)?;
        Ok(profile)
    }

    /// Marks the optional Placement / Test-Out Check as passed (or reset), unlocking Production.
    pub fn set_placement_tested_out(&mut self, tested_out: bool) -> Result<LearnerSkillProfile> {
        let mut profile = self.load_skill_profile()?;
        profile.placement_tested_out = tested_out;
        profile.updated_at_ms = now_millis();
        self.save_skill_profile(&profile)?;
        Ok(profile)
    }

    /// Records a completed adaptive Daily Lesson for `today` and updates the Daily Streak.
    pub fn record_completed_daily_lesson(
        &mut self,
        today: NaiveDate,
        minutes_spent: u32,
    ) -> Result<DailyStreak> {
        let mut streak = load_daily_streak_conn(&self.conn)?;
        streak.refresh_for_date(today);
        streak.record_lesson_completed(today, minutes_spent);
        save_daily_streak_conn(&self.conn, &streak)?;
        Ok(streak)
    }

    /// Merges an incoming [`LearnerSkillProfile`] into SQLite using per-skill LWW timestamps.
    pub fn merge_skill_profile(
        &mut self,
        incoming: &LearnerSkillProfile,
    ) -> Result<LearnerSkillProfile> {
        let mut local = self.load_skill_profile()?;
        let mut changed = false;

        for (key, inc_entry) in &incoming.skills {
            let should_take = match local.skills.get(key) {
                None => true,
                Some(loc_entry) => {
                    inc_entry.updated_at_ms > loc_entry.updated_at_ms
                        || (inc_entry.updated_at_ms == loc_entry.updated_at_ms
                            && inc_entry.attempts > loc_entry.attempts)
                }
            };
            if should_take {
                local.skills.insert(key.clone(), inc_entry.clone());
                changed = true;
            }
        }

        if incoming.placement_tested_out && !local.placement_tested_out {
            local.placement_tested_out = true;
            changed = true;
        }

        if incoming.updated_at_ms > local.updated_at_ms {
            local.sentence_length_ceiling = incoming.sentence_length_ceiling.clamp(
                LearnerSkillProfile::MIN_SENTENCE_CEILING,
                LearnerSkillProfile::MAX_SENTENCE_CEILING,
            );
            local.recent_sentence_scores = incoming.recent_sentence_scores.clone();
            local.updated_at_ms = incoming.updated_at_ms;
            changed = true;
        }

        if changed {
            self.save_skill_profile(&local)?;
        }
        Ok(local)
    }
}

pub(super) fn save_skill_profile_conn(
    conn: &Connection,
    profile: &LearnerSkillProfile,
) -> Result<()> {
    let scores_json = serde_json::to_string(&profile.recent_sentence_scores)
        .context("Failed to serialize recent_sentence_scores")?;
    conn.execute(
        "INSERT INTO learner_profile_state (
             id, sentence_length_ceiling, recent_sentence_scores_json, placement_tested_out, updated_at_ms
         ) VALUES (1, ?1, ?2, ?3, ?4)
         ON CONFLICT(id) DO UPDATE SET
             sentence_length_ceiling = excluded.sentence_length_ceiling,
             recent_sentence_scores_json = excluded.recent_sentence_scores_json,
             placement_tested_out = excluded.placement_tested_out,
             updated_at_ms = excluded.updated_at_ms",
        params![
            i64::try_from(profile.sentence_length_ceiling).unwrap_or(8),
            scores_json,
            i64::from(profile.placement_tested_out),
            profile.updated_at_ms,
        ],
    )
    .context("Failed to upsert learner_profile_state")?;

    for (key, entry) in &profile.skills {
        conn.execute(
            "INSERT INTO skill_mastery (
                 skill_key, mastery_percent, attempts, correct_count, updated_at_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(skill_key) DO UPDATE SET
                 mastery_percent = excluded.mastery_percent,
                 attempts = excluded.attempts,
                 correct_count = excluded.correct_count,
                 updated_at_ms = excluded.updated_at_ms",
            params![
                key,
                f64::from(entry.mastery_percent),
                i64::from(entry.attempts),
                i64::from(entry.correct_count),
                entry.updated_at_ms,
            ],
        )
        .with_context(|| format!("Failed to upsert skill_mastery for {key}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use crate::models::{DailyGoal, LearnerSkillProfile, SkillCategory, SkillKey};

    use super::*;

    #[test]
    fn skill_profile_persists_mastery_ceiling_and_placement_test_out() -> Result<()> {
        let mut db = KotodamaDb::open_in_memory()?;
        let initial = db.load_skill_profile()?;
        assert_eq!(
            initial.sentence_length_ceiling,
            LearnerSkillProfile::INITIAL_SENTENCE_CEILING
        );
        assert!(!initial.is_production_unlocked());

        db.record_skill_attempt(SkillKey::PerceptionAtamadaka, 92.0, true)?;
        let after_attempt = db.load_skill_profile()?;
        assert!((after_attempt.mastery_of(SkillKey::PerceptionAtamadaka) - 92.0).abs() < 0.01);

        let after_test_out = db.set_placement_tested_out(true)?;
        assert!(after_test_out.is_production_unlocked());

        for _ in 0..3 {
            db.record_sentence_ceiling_score(90.0)?;
        }
        let scaled = db.load_skill_profile()?;
        assert_eq!(scaled.sentence_length_ceiling, 10);
        assert!(scaled.category_mastery(SkillCategory::Perception) > 0.0);

        let today = NaiveDate::from_ymd_opt(2026, 12, 9).expect("valid date");
        let streak = db.record_completed_daily_lesson(today, 7)?;
        assert_eq!(streak.current_streak_days, 1);
        assert_eq!(streak.lessons_completed_today, 1);
        assert_eq!(streak.daily_goal, DailyGoal::Lessons(1));
        assert!(streak.is_daily_goal_met());
        Ok(())
    }

    #[test]
    fn merge_skill_profile_converges_lww_per_skill_and_placement() -> Result<()> {
        let mut db = KotodamaDb::open_in_memory()?;
        let local_after_attempt =
            db.record_skill_attempt(SkillKey::ProductionHeiban, 84.0, true)?;
        let newer_ts = local_after_attempt.updated_at_ms + 5_000;

        let mut remote = LearnerSkillProfile::new();
        remote.record_skill_attempt(SkillKey::PerceptionAtamadaka, 91.0, true, newer_ts);
        remote.placement_tested_out = true;
        remote.sentence_length_ceiling = 12;
        remote.recent_sentence_scores = vec![88.0, 90.0];
        remote.updated_at_ms = newer_ts;

        let merged = db.merge_skill_profile(&remote)?;
        assert!(merged.placement_tested_out);
        assert_eq!(merged.sentence_length_ceiling, 12);
        assert!((merged.mastery_of(SkillKey::PerceptionAtamadaka) - 91.0).abs() < 0.01);
        assert!((merged.mastery_of(SkillKey::ProductionHeiban) - 84.0).abs() < 0.01);

        // Stale update with older timestamp must not overwrite newer mastery.
        let mut stale = LearnerSkillProfile::new();
        stale.record_skill_attempt(SkillKey::PerceptionAtamadaka, 20.0, false, 1_000);
        stale.sentence_length_ceiling = 6;
        stale.updated_at_ms = 1_000;
        let after_stale = db.merge_skill_profile(&stale)?;
        assert!((after_stale.mastery_of(SkillKey::PerceptionAtamadaka) - 91.0).abs() < 0.01);
        assert_eq!(after_stale.sentence_length_ceiling, 12);
        Ok(())
    }
}
