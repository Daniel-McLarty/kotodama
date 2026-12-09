// SPDX-License-Identifier: MPL-2.0

use std::collections::BTreeMap;

use anyhow::{Result, bail};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use fsrs::{ComputeParametersInput, ComputeParametersVersion, FSRS, FSRSItem, FSRSReview, MemoryState};

use crate::models::{
    AnkiCard, CombinedScoreBreakdown, DailyGoal, DailyStreak, FsrsCardState, FsrsRating,
    FsrsSchedulingOutcome, MoraAttempt, ReviewLogEntry, ScoreThresholds,
};
use crate::storage::db::KotodamaDb;

const DEFAULT_DESIRED_RETENTION: f32 = 0.90;
/// Minimum local review count required before unlocking personalized FSRS parameter optimization.
pub const MIN_REVIEWS_FOR_FSRS_OPTIMIZATION: usize = 400;

/// Independent FSRS scheduler translating pronunciation scores into local spaced-repetition intervals.
#[derive(Debug, Clone)]
pub struct FsrsScheduler {
    engine: FSRS,
    desired_retention: f32,
}

impl FsrsScheduler {
    /// Creates an [`FsrsScheduler`] configured with `desired_retention` in `0.70..=0.99`.
    pub fn new(desired_retention: f32) -> Result<Self> {
        Self::with_weights(desired_retention, None)
    }

    /// Creates an [`FsrsScheduler`] with optional personalized FSRS weights.
    pub fn with_weights(desired_retention: f32, custom_weights: Option<&[f32]>) -> Result<Self> {
        if !desired_retention.is_finite() || !(0.70..=0.99).contains(&desired_retention) {
            bail!("Desired FSRS retention must be finite and within 0.70..=0.99");
        }
        let engine = match custom_weights {
            Some(weights) if !weights.is_empty() => FSRS::new(weights)
                .map_err(|err| anyhow::anyhow!("Invalid custom FSRS weights: {err}"))?,
            _ => FSRS::default(),
        };
        Ok(Self {
            engine,
            desired_retention,
        })
    }

    /// Creates an [`FsrsScheduler`] with the default desired retention (`0.90`).
    pub fn default_scheduler() -> Result<Self> {
        Self::new(DEFAULT_DESIRED_RETENTION)
    }

    /// Computes prospective review intervals in days for `[Again, Hard, Good, Easy]`.
    pub fn preview_next_intervals(
        &self,
        current: Option<&FsrsCardState>,
        now: DateTime<Utc>,
    ) -> Result<[u32; 4]> {
        let memory = current.and_then(to_memory_state);
        let elapsed_days = current.map_or(0, |state| compute_elapsed_days(state, now));
        let next_states = self
            .engine
            .next_states(memory, self.desired_retention, elapsed_days)
            .map_err(|err| anyhow::anyhow!("FSRS interval preview failed: {err}"))?;

        Ok([
            scheduled_days_for_item(FsrsRating::Again, next_states.again.interval),
            scheduled_days_for_item(FsrsRating::Hard, next_states.hard.interval),
            scheduled_days_for_item(FsrsRating::Good, next_states.good.interval),
            scheduled_days_for_item(FsrsRating::Easy, next_states.easy.interval),
        ])
    }

    /// Applies `applied_rating` to `current` at `now` and returns the deterministic next [`FsrsCardState`].
    pub fn apply_rating(
        &self,
        card_id: i64,
        current: Option<&FsrsCardState>,
        applied_rating: FsrsRating,
        now: DateTime<Utc>,
    ) -> Result<FsrsCardState> {
        let previous_state = current
            .cloned()
            .unwrap_or_else(|| FsrsCardState::new_unseen(card_id, now));
        let memory = to_memory_state(&previous_state);
        let elapsed_days = compute_elapsed_days(&previous_state, now);

        let next_states = self
            .engine
            .next_states(memory, self.desired_retention, elapsed_days)
            .map_err(|err| anyhow::anyhow!("FSRS state transition failed: {err}"))?;

        Ok(transition_from_next_states(
            card_id,
            &previous_state,
            elapsed_days,
            &next_states,
            applied_rating,
            now,
        ))
    }

    /// Deterministically replays a card's full FSRS state from its append-only `reviews` log.
    pub fn replay_card_history(
        &self,
        card_id: i64,
        reviews: &[ReviewLogEntry],
    ) -> Result<Option<FsrsCardState>> {
        let mut card_reviews: Vec<&ReviewLogEntry> = reviews
            .iter()
            .filter(|review| review.card_id == card_id)
            .collect();
        if card_reviews.is_empty() {
            return Ok(None);
        }

        card_reviews.sort_by(|left, right| {
            left.reviewed_at
                .cmp(&right.reviewed_at)
                .then_with(|| {
                    left.event_id
                        .as_deref()
                        .unwrap_or("")
                        .cmp(right.event_id.as_deref().unwrap_or(""))
                })
                .then_with(|| left.id.unwrap_or(0).cmp(&right.id.unwrap_or(0)))
        });

        let mut state: Option<FsrsCardState> = None;
        for review in card_reviews {
            state = Some(self.apply_rating(
                card_id,
                state.as_ref(),
                review.applied_rating,
                review.reviewed_at,
            )?);
        }
        Ok(state)
    }

    /// Deterministically replays every card present in `reviews` into a map keyed by `card_id`.
    pub fn replay_all_cards(
        &self,
        reviews: &[ReviewLogEntry],
    ) -> Result<BTreeMap<i64, FsrsCardState>> {
        let mut by_card: BTreeMap<i64, Vec<&ReviewLogEntry>> = BTreeMap::new();
        for review in reviews {
            by_card.entry(review.card_id).or_default().push(review);
        }

        let mut replayed = BTreeMap::new();
        for (card_id, mut card_reviews) in by_card {
            card_reviews.sort_by(|left, right| {
                left.reviewed_at
                    .cmp(&right.reviewed_at)
                    .then_with(|| {
                        left.event_id
                            .as_deref()
                            .unwrap_or("")
                            .cmp(right.event_id.as_deref().unwrap_or(""))
                    })
                    .then_with(|| left.id.unwrap_or(0).cmp(&right.id.unwrap_or(0)))
            });

            let mut state: Option<FsrsCardState> = None;
            for review in card_reviews {
                state = Some(self.apply_rating(
                    card_id,
                    state.as_ref(),
                    review.applied_rating,
                    review.reviewed_at,
                )?);
            }
            if let Some(final_state) = state {
                replayed.insert(card_id, final_state);
            }
        }
        Ok(replayed)
    }

    /// Advances a card's FSRS memory state using `score_percent`, `thresholds`, and optional `manual_override`.
    pub fn schedule_card(
        &self,
        card_id: i64,
        current: Option<&FsrsCardState>,
        score_percent: f32,
        thresholds: &ScoreThresholds,
        manual_override: Option<FsrsRating>,
        now: DateTime<Utc>,
    ) -> Result<FsrsSchedulingOutcome> {
        if !score_percent.is_finite() || !(0.0..=100.0).contains(&score_percent) {
            bail!("Practice score percentage must be finite and within 0.0..=100.0");
        }
        thresholds.validate()?;

        let previous_state = current
            .cloned()
            .unwrap_or_else(|| FsrsCardState::new_unseen(card_id, now));
        let memory = to_memory_state(&previous_state);
        let elapsed_days = compute_elapsed_days(&previous_state, now);

        let next_states = self
            .engine
            .next_states(memory, self.desired_retention, elapsed_days)
            .map_err(|err| anyhow::anyhow!("FSRS state transition failed: {err}"))?;

        let preview_intervals_days = [
            scheduled_days_for_item(FsrsRating::Again, next_states.again.interval),
            scheduled_days_for_item(FsrsRating::Hard, next_states.hard.interval),
            scheduled_days_for_item(FsrsRating::Good, next_states.good.interval),
            scheduled_days_for_item(FsrsRating::Easy, next_states.easy.interval),
        ];

        let recommended_rating = thresholds.rate_score(score_percent);
        let applied_rating = manual_override.unwrap_or(recommended_rating);
        let was_manual_override =
            manual_override.is_some_and(|override_rating| override_rating != recommended_rating);

        let next_state = transition_from_next_states(
            card_id,
            &previous_state,
            elapsed_days,
            &next_states,
            applied_rating,
            now,
        );

        Ok(FsrsSchedulingOutcome {
            previous_state,
            next_state,
            recommended_rating,
            applied_rating,
            was_manual_override,
            preview_intervals_days,
        })
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    fn record_review_and_update_fsrs(
        &self,
        db: &mut KotodamaDb,
        card: &AnkiCard,
        breakdown: &CombinedScoreBreakdown,
        mora_attempts: &[MoraAttempt],
        thresholds: &ScoreThresholds,
        manual_override: Option<FsrsRating>,
        dtw_distance: Option<f32>,
        duration_ms: u64,
        daily_goal: DailyGoal,
        now: DateTime<Utc>,
    ) -> Result<(i64, FsrsSchedulingOutcome, DailyStreak)> {
        let streak_minutes_to_add = (duration_ms / 60_000) as u32;
        self.record_review_with_streak_minutes(
            db,
            card,
            breakdown,
            mora_attempts,
            thresholds,
            manual_override,
            dtw_distance,
            duration_ms,
            streak_minutes_to_add,
            daily_goal,
            now,
        )
    }

    /// Evaluates FSRS scheduling for `card` and commits the review using the local calendar date of `now`.
    #[allow(clippy::too_many_arguments)]
    pub fn record_review_with_streak_minutes(
        &self,
        db: &mut KotodamaDb,
        card: &AnkiCard,
        breakdown: &CombinedScoreBreakdown,
        mora_attempts: &[MoraAttempt],
        thresholds: &ScoreThresholds,
        manual_override: Option<FsrsRating>,
        dtw_distance: Option<f32>,
        duration_ms: u64,
        streak_minutes_to_add: u32,
        daily_goal: DailyGoal,
        now: DateTime<Utc>,
    ) -> Result<(i64, FsrsSchedulingOutcome, DailyStreak)> {
        let local_date = now.with_timezone(&chrono::Local).date_naive();
        self.record_review_with_streak_minutes_on_date(
            db,
            card,
            breakdown,
            mora_attempts,
            thresholds,
            manual_override,
            dtw_distance,
            duration_ms,
            streak_minutes_to_add,
            daily_goal,
            now,
            local_date,
        )
    }

    /// Evaluates FSRS scheduling for `card` and commits the review against explicit calendar date `streak_date`.
    #[allow(clippy::too_many_arguments)]
    pub fn record_review_with_streak_minutes_on_date(
        &self,
        db: &mut KotodamaDb,
        card: &AnkiCard,
        breakdown: &CombinedScoreBreakdown,
        mora_attempts: &[MoraAttempt],
        thresholds: &ScoreThresholds,
        manual_override: Option<FsrsRating>,
        dtw_distance: Option<f32>,
        duration_ms: u64,
        streak_minutes_to_add: u32,
        daily_goal: DailyGoal,
        now: DateTime<Utc>,
        streak_date: NaiveDate,
    ) -> Result<(i64, FsrsSchedulingOutcome, DailyStreak)> {
        let existing = db.get_fsrs_state(card.card_id)?;
        let outcome = self.schedule_card(
            card.card_id,
            existing.as_ref(),
            breakdown.combined_score_percent,
            thresholds,
            manual_override,
            now,
        )?;

        let review = ReviewLogEntry {
            id: None,
            event_id: None,
            device_id: None,
            card_id: card.card_id,
            deck_name: card.deck_name.clone(),
            word: card.word.clone(),
            kana: card.kana.clone(),
            practice_mode: breakdown.mode,
            mora_accuracy_percent: breakdown.mora_accuracy_percent,
            pitch_error_percent: breakdown.pitch_error_percent,
            dtw_distance,
            combined_score_percent: breakdown.combined_score_percent,
            recommended_rating: outcome.recommended_rating,
            applied_rating: outcome.applied_rating,
            was_manual_override: outcome.was_manual_override,
            duration_ms,
            reviewed_at: now,
        };

        let (review_id, streak) = db.commit_review_transaction(
            &review,
            mora_attempts,
            &outcome.next_state,
            streak_date,
            streak_minutes_to_add,
            daily_goal,
        )?;

        Ok((review_id, outcome, streak))
    }
}

fn transition_from_next_states(
    card_id: i64,
    previous_state: &FsrsCardState,
    elapsed_days: u32,
    next_states: &fsrs::NextStates,
    applied_rating: FsrsRating,
    now: DateTime<Utc>,
) -> FsrsCardState {
    let chosen = match applied_rating {
        FsrsRating::Again => &next_states.again,
        FsrsRating::Hard => &next_states.hard,
        FsrsRating::Good => &next_states.good,
        FsrsRating::Easy => &next_states.easy,
    };

    let scheduled_days = scheduled_days_for_item(applied_rating, chosen.interval);
    let due_at = if applied_rating == FsrsRating::Again && chosen.interval < 1.0 {
        now + Duration::minutes(10)
    } else {
        now + Duration::days(i64::from(scheduled_days))
    };

    let next_lapses = if applied_rating == FsrsRating::Again && previous_state.reps > 0 {
        previous_state.lapses.saturating_add(1)
    } else {
        previous_state.lapses
    };

    FsrsCardState {
        card_id,
        stability: f64::from(chosen.memory.stability),
        stability_fast: f64::from(chosen.memory.stability_fast),
        difficulty: f64::from(chosen.memory.difficulty),
        elapsed_days,
        scheduled_days,
        reps: previous_state.reps.saturating_add(1),
        lapses: next_lapses,
        due_at,
        last_reviewed_at: Some(now),
        last_rating: Some(applied_rating),
    }
}

fn to_memory_state(state: &FsrsCardState) -> Option<MemoryState> {
    if state.reps == 0 || state.stability <= 0.0 || state.difficulty <= 0.0 {
        return None;
    }
    let stability = state.stability as f32;
    let stability_fast = if state.stability_fast > 0.0 {
        state.stability_fast as f32
    } else {
        stability
    };
    Some(MemoryState {
        stability,
        stability_fast,
        difficulty: state.difficulty as f32,
    })
}

fn compute_elapsed_days(state: &FsrsCardState, now: DateTime<Utc>) -> u32 {
    if state.reps == 0 {
        return 0;
    }
    state
        .last_reviewed_at
        .map(|prev| now.signed_duration_since(prev).num_days().max(0) as u32)
        .unwrap_or(0)
}

fn scheduled_days_for_item(rating: FsrsRating, interval: f32) -> u32 {
    if !interval.is_finite() || interval <= 0.0 {
        return usize::from(rating != FsrsRating::Again) as u32;
    }
    if rating == FsrsRating::Again && interval < 1.0 {
        0
    } else {
        interval.round().max(1.0) as u32
    }
}

/// Optimizes personalized FSRS parameters from local `reviews` once at least
/// [`MIN_REVIEWS_FOR_FSRS_OPTIMIZATION`] reviews have been logged.
pub fn optimize_fsrs_parameters(reviews: &[ReviewLogEntry]) -> Result<Vec<f32>> {
    if reviews.len() < MIN_REVIEWS_FOR_FSRS_OPTIMIZATION {
        bail!(
            "At least {MIN_REVIEWS_FOR_FSRS_OPTIMIZATION} reviews are required for FSRS optimization (currently {}).",
            reviews.len()
        );
    }

    let mut by_card: BTreeMap<i64, Vec<&ReviewLogEntry>> = BTreeMap::new();
    for review in reviews {
        by_card.entry(review.card_id).or_default().push(review);
    }

    let mut train_set = Vec::new();
    let mut card_ids = Vec::new();

    for (card_id, mut card_reviews) in by_card {
        card_reviews.sort_by(|left, right| {
            left.reviewed_at
                .cmp(&right.reviewed_at)
                .then_with(|| {
                    left.event_id
                        .as_deref()
                        .unwrap_or("")
                        .cmp(right.event_id.as_deref().unwrap_or(""))
                })
                .then_with(|| left.id.unwrap_or(0).cmp(&right.id.unwrap_or(0)))
        });

        let mut fsrs_reviews = Vec::with_capacity(card_reviews.len());
        let mut prev_ts: Option<DateTime<Utc>> = None;
        for review in card_reviews {
            let delta_t = match prev_ts {
                None => 0.0,
                Some(prev) => {
                    let secs = (review.reviewed_at - prev).num_seconds().max(0) as f32;
                    (secs / 86_400.0).max(0.0)
                }
            };
            prev_ts = Some(review.reviewed_at);
            fsrs_reviews.push(FSRSReview {
                rating: review.applied_rating.as_u32(),
                delta_t,
            });
        }

        if fsrs_reviews.len() >= 2 {
            train_set.push(FSRSItem {
                reviews: fsrs_reviews,
            });
            card_ids.push(card_id);
        }
    }

    if train_set.is_empty() {
        bail!("No multi-review card histories found in review log for FSRS optimization.");
    }

    fsrs::compute_parameters(ComputeParametersInput {
        train_set,
        card_ids: Some(card_ids),
        progress: None,
        enable_short_term: true,
        enable_sched_penalties: false,
        model_version: ComputeParametersVersion::Fsrs7,
        num_relearning_steps: None,
        training_config: None,
    })
    .map_err(|err| anyhow::anyhow!("FSRS parameter optimization failed: {err}"))
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;

    use chrono::TimeZone;

    use super::*;
    use crate::models::{CtcLogitsMatrix, DecodedAudio, MoraAttempt, PitchExtractionConfig, PracticeMode};
    use crate::scoring::mora::{MoraScorer, PhonemeCtcBackend, PhonemeCtcMoraScorer};
    use crate::scoring::pitch::score_pitch;
    use crate::scoring::practice::combine_practice_score;

    struct TestMizuCtcBackend;

    impl PhonemeCtcBackend for TestMizuCtcBackend {
        fn name(&self) -> &'static str {
            "test-mizu-ctc-backend"
        }

        fn infer_logits(&self, _mono_16khz: &[f32]) -> Result<CtcLogitsMatrix> {
            let vocab = vec![
                "PAD".to_string(),
                "a".to_string(),
                "i".to_string(),
                "u".to_string(),
                "m".to_string(),
                "z".to_string(),
            ];
            let vocab_size = vocab.len();
            let seq = [0_usize, 4, 4, 0, 2, 2, 0, 5, 5, 0, 3, 3, 0];
            let mut logits = vec![-6.0_f32; seq.len() * vocab_size];
            for (t, &tok) in seq.iter().enumerate() {
                logits[t * vocab_size + tok] = 6.0;
            }
            CtcLogitsMatrix::new(seq.len(), vocab_size, logits, vocab, 0)
        }
    }

    fn ts(year: i32, month: u32, day: u32, hour: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(year, month, day, hour, 0, 0)
            .single()
            .unwrap_or_else(Utc::now)
    }

    fn sine_audio(freq_hz: f32, duration_ms: u64) -> DecodedAudio {
        let sample_rate = 16_000_u32;
        let len = (u64::from(sample_rate) * duration_ms / 1000) as usize;
        let samples = (0..len)
            .map(|i| (TAU * freq_hz * i as f32 / sample_rate as f32).sin() * 0.45)
            .collect();
        DecodedAudio {
            samples,
            sample_rate,
            channels: 1,
        }
    }

    #[test]
    fn score_mapping_and_manual_override_preserve_recommended_rating() -> Result<()> {
        let scheduler = FsrsScheduler::default_scheduler()?;
        let thresholds = ScoreThresholds::strict();
        let now = ts(2026, 11, 26, 10);

        let auto_hard = scheduler.schedule_card(1, None, 65.0, &thresholds, None, now)?;
        assert_eq!(auto_hard.recommended_rating, FsrsRating::Hard);
        assert_eq!(auto_hard.applied_rating, FsrsRating::Hard);
        assert!(!auto_hard.was_manual_override);
        assert_eq!(auto_hard.next_state.reps, 1);

        let overridden = scheduler.schedule_card(
            2,
            None,
            95.0,
            &thresholds,
            Some(FsrsRating::Again),
            now,
        )?;
        assert_eq!(overridden.recommended_rating, FsrsRating::Easy);
        assert_eq!(overridden.applied_rating, FsrsRating::Again);
        assert!(overridden.was_manual_override);
        assert_eq!(overridden.next_state.lapses, 0);
        assert!(overridden.next_state.due_at >= now);
        Ok(())
    }

    #[test]
    fn multi_review_progression_grows_intervals_and_tracks_lapses() -> Result<()> {
        let scheduler = FsrsScheduler::default_scheduler()?;
        let thresholds = ScoreThresholds::default();
        let t0 = ts(2026, 11, 20, 9);

        let previews = scheduler.preview_next_intervals(None, t0)?;
        assert!(previews[3] >= previews[2]);

        let first = scheduler.schedule_card(10, None, 80.0, &thresholds, None, t0)?;
        assert_eq!(first.applied_rating, FsrsRating::Good);
        assert!(first.next_state.stability > 0.0);

        let t1 = t0 + Duration::days(i64::from(first.next_state.scheduled_days.max(1)));
        let second = scheduler.schedule_card(
            10,
            Some(&first.next_state),
            96.0,
            &thresholds,
            None,
            t1,
        )?;
        assert_eq!(second.applied_rating, FsrsRating::Easy);
        assert_eq!(second.next_state.reps, 2);
        assert!(second.next_state.scheduled_days >= first.next_state.scheduled_days);

        let t2 = t1 + Duration::days(i64::from(second.next_state.scheduled_days.max(1)));
        let lapsed = scheduler.schedule_card(
            10,
            Some(&second.next_state),
            20.0,
            &thresholds,
            None,
            t2,
        )?;
        assert_eq!(lapsed.applied_rating, FsrsRating::Again);
        assert_eq!(lapsed.next_state.reps, 3);
        assert_eq!(lapsed.next_state.lapses, 1);
        Ok(())
    }

    #[test]
    fn end_to_end_scoring_updates_local_db_and_fsrs_without_anki_mutation() -> Result<()> {
        let mut db = KotodamaDb::open_in_memory()?;
        let scheduler = FsrsScheduler::default_scheduler()?;
        let thresholds = ScoreThresholds::default();
        let now = ts(2026, 11, 26, 14);

        let card = AnkiCard {
            card_id: 501,
            note_id: 601,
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

        let ref_audio = sine_audio(180.0, 500);
        let user_audio = sine_audio(220.0, 500);

        let mora_eval =
            PhonemeCtcMoraScorer::new(TestMizuCtcBackend).score_morae(&crate::models::MoraScoreRequest {
            target_kana_sequence: card.kana.clone(),
            is_sentence: false,
            target_mora_units: None,
            canonical_utterance: None,
            user_audio: user_audio.clone(),
        })?;

        let mora_attempts: Vec<MoraAttempt> = mora_eval
            .attempts
            .iter()
            .map(|j| MoraAttempt::from_judgement(j, card.card_id, now))
            .collect();

        let pitch = score_pitch(&ref_audio, &user_audio, &PitchExtractionConfig::default())?;
        let breakdown = combine_practice_score(
            PracticeMode::CombinedShadowing,
            Some(mora_eval.mora_accuracy_percent),
            Some(pitch.pitch_error_percent),
            &thresholds,
        )?;

        let (review_id, outcome, streak) = scheduler.record_review_and_update_fsrs(
            &mut db,
            &card,
            &breakdown,
            &mora_attempts,
            &thresholds,
            None,
            Some(pitch.dtw_distance),
            62_000,
            DailyGoal::Cards(10),
            now,
        )?;

        assert!(review_id > 0);
        assert_eq!(outcome.next_state.reps, 1);
        assert_eq!(streak.cards_practiced_today, 1);
        assert_eq!(streak.minutes_practiced_today, 1);

        let persisted_fsrs = db
            .get_fsrs_state(card.card_id)?
            .expect("FSRS state should be saved");
        assert_eq!(persisted_fsrs, outcome.next_state);
        assert_eq!(db.list_review_logs(None)?.len(), 1);
        assert!(db.get_kana_stats("み")?.is_some());
        assert!(db.get_kana_stats("ず")?.is_some());
        Ok(())
    }

    #[test]
    fn record_review_with_streak_minutes_separates_card_duration_from_accumulated_minutes() -> Result<()> {
        let mut db = KotodamaDb::open_in_memory()?;
        let scheduler = FsrsScheduler::default_scheduler()?;
        let thresholds = ScoreThresholds::default();
        let now = ts(2026, 11, 26, 16);

        let card = AnkiCard {
            card_id: 777,
            note_id: 888,
            deck_name: "Core 2k".to_string(),
            word: "猫".to_string(),
            kana: "ねこ".to_string(),
            sentence: None,
            sentence_kana: None,
            word_audio: "neko.mp3".to_string(),
            word_audio_sha256: None,
            sentence_audio: None,
            sentence_audio_sha256: None,
            anki_queue: AnkiCard::LEARNED_QUEUE,
            audio_issues: Vec::new(),
            last_pitch_error_percent: None,
            phonetic_profile: None,
        };
        let breakdown = combine_practice_score(
            PracticeMode::MoraPurity,
            Some(92.0),
            None,
            &thresholds,
        )?;

        let (review_id, _outcome, streak) = scheduler.record_review_with_streak_minutes(
            &mut db,
            &card,
            &breakdown,
            &[],
            &thresholds,
            None,
            None,
            12_500,
            2,
            DailyGoal::Minutes(5),
            now,
        )?;

        assert_eq!(streak.minutes_practiced_today, 2);
        let logs = db.list_review_logs(None)?;
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].id, Some(review_id));
        assert_eq!(logs[0].duration_ms, 12_500);
        Ok(())
    }

    #[test]
    fn record_review_on_explicit_local_date_handles_midnight_rollover_and_missed_day() -> Result<()> {
        let mut db = KotodamaDb::open_in_memory()?;
        let scheduler = FsrsScheduler::default_scheduler()?;
        let thresholds = ScoreThresholds::default();
        let card = AnkiCard {
            card_id: 801,
            note_id: 901,
            deck_name: "Core 2k".to_string(),
            word: "空".to_string(),
            kana: "そら".to_string(),
            sentence: None,
            sentence_kana: None,
            word_audio: "sora.mp3".to_string(),
            word_audio_sha256: None,
            sentence_audio: None,
            sentence_audio_sha256: None,
            anki_queue: AnkiCard::LEARNED_QUEUE,
            audio_issues: Vec::new(),
            last_pitch_error_percent: None,
            phonetic_profile: None,
        };
        let breakdown = combine_practice_score(
            PracticeMode::MoraPurity,
            Some(90.0),
            None,
            &thresholds,
        )?;

        let day1 = NaiveDate::from_ymd_opt(2026, 11, 25).unwrap_or(NaiveDate::MIN);
        let day2 = NaiveDate::from_ymd_opt(2026, 11, 26).unwrap_or(NaiveDate::MIN);
        let day4 = NaiveDate::from_ymd_opt(2026, 11, 28).unwrap_or(NaiveDate::MIN);

        let (_id1, _out1, s1) = scheduler.record_review_with_streak_minutes_on_date(
            &mut db,
            &card,
            &breakdown,
            &[],
            &thresholds,
            None,
            None,
            4_000,
            1,
            DailyGoal::Cards(10),
            ts(2026, 11, 26, 2),
            day1,
        )?;
        assert_eq!(s1.current_streak_days, 1);
        assert_eq!(s1.cards_practiced_today, 1);
        assert_eq!(s1.last_practice_date, Some(day1));

        let (_id2, _out2, s2) = scheduler.record_review_with_streak_minutes_on_date(
            &mut db,
            &card,
            &breakdown,
            &[],
            &thresholds,
            None,
            None,
            4_000,
            1,
            DailyGoal::Cards(10),
            ts(2026, 11, 26, 15),
            day2,
        )?;
        assert_eq!(s2.current_streak_days, 2);
        assert_eq!(s2.cards_practiced_today, 1);
        assert_eq!(s2.last_practice_date, Some(day2));

        let (_id3, _out3, s4) = scheduler.record_review_with_streak_minutes_on_date(
            &mut db,
            &card,
            &breakdown,
            &[],
            &thresholds,
            None,
            None,
            4_000,
            0,
            DailyGoal::Cards(10),
            ts(2026, 11, 28, 12),
            day4,
        )?;
        assert_eq!(s4.current_streak_days, 1);
        assert_eq!(s4.longest_streak_days, 2);
        assert_eq!(s4.cards_practiced_today, 1);
        assert_eq!(s4.last_practice_date, Some(day4));
        Ok(())
    }

    fn make_review(
        card_id: i64,
        event_id: &str,
        applied_rating: FsrsRating,
        reviewed_at: DateTime<Utc>,
    ) -> ReviewLogEntry {
        ReviewLogEntry {
            id: None,
            event_id: Some(event_id.to_string()),
            device_id: Some("dev-a".to_string()),
            card_id,
            deck_name: "Core 2k".to_string(),
            word: "橋".to_string(),
            kana: "はし".to_string(),
            practice_mode: PracticeMode::CombinedShadowing,
            mora_accuracy_percent: Some(85.0),
            pitch_error_percent: Some(12.0),
            dtw_distance: Some(0.6),
            combined_score_percent: 86.5,
            recommended_rating: FsrsRating::Good,
            applied_rating,
            was_manual_override: applied_rating != FsrsRating::Good,
            duration_ms: 1200,
            reviewed_at,
        }
    }

    #[test]
    fn replay_card_history_matches_live_schedule_card_regardless_of_input_order() -> Result<()> {
        let scheduler = FsrsScheduler::default_scheduler()?;
        let thresholds = ScoreThresholds::default();
        let t0 = ts(2026, 12, 1, 9);
        let t1 = t0 + Duration::days(1);
        let t2 = t1 + Duration::days(3);
        let t3 = t2 + Duration::days(2);

        let o0 = scheduler.schedule_card(42, None, 80.0, &thresholds, None, t0)?;
        let o1 = scheduler.schedule_card(
            42,
            Some(&o0.next_state),
            95.0,
            &thresholds,
            Some(FsrsRating::Good),
            t1,
        )?;
        let o2 = scheduler.schedule_card(42, Some(&o1.next_state), 20.0, &thresholds, None, t2)?;
        let o3 = scheduler.schedule_card(42, Some(&o2.next_state), 97.0, &thresholds, None, t3)?;

        let r0 = make_review(42, "ev-0", o0.applied_rating, t0);
        let r1 = make_review(42, "ev-1", o1.applied_rating, t1);
        let r2 = make_review(42, "ev-2", o2.applied_rating, t2);
        let r3 = make_review(42, "ev-3", o3.applied_rating, t3);

        // Shuffled order must replay bit-for-bit identically to live scheduling.
        let replayed = scheduler
            .replay_card_history(42, &[r3.clone(), r1.clone(), r0.clone(), r2.clone()])?
            .expect("replayed state should exist");
        assert_eq!(replayed, o3.next_state);
        assert!(scheduler.replay_card_history(999, std::slice::from_ref(&r0))?.is_none());

        // Equal timestamps tie-break deterministically by event_id regardless of order.
        let same_ts = ts(2026, 12, 5, 12);
        let tie_a = make_review(77, "aaa-event", FsrsRating::Good, same_ts);
        let tie_b = make_review(77, "bbb-event", FsrsRating::Again, same_ts);
        let forward = scheduler.replay_all_cards(&[tie_a.clone(), tie_b.clone()])?;
        let reversed = scheduler.replay_all_cards(&[tie_b, tie_a])?;
        assert_eq!(forward, reversed);
        assert_eq!(forward[&77].last_rating, Some(FsrsRating::Again));
        Ok(())
    }

    #[test]
    fn optimize_fsrs_parameters_requires_threshold_and_produces_valid_weights() -> Result<()> {
        let base_ts = ts(2026, 1, 1, 10);
        let few = vec![make_review(1, "e0", FsrsRating::Good, base_ts)];
        assert!(optimize_fsrs_parameters(&few).is_err());

        let mut reviews = Vec::with_capacity(420);
        for card_idx in 0..70_i64 {
            let mut t = base_ts;
            for step in 0..6_i64 {
                t += Duration::days(1 + step * 2);
                let rating = if step == 2 && card_idx % 5 == 0 {
                    FsrsRating::Again
                } else if step % 3 == 0 {
                    FsrsRating::Easy
                } else {
                    FsrsRating::Good
                };
                reviews.push(make_review(
                    card_idx + 1,
                    &format!("ev-{card_idx}-{step}"),
                    rating,
                    t,
                ));
            }
        }

        let weights = optimize_fsrs_parameters(&reviews)?;
        assert!(!weights.is_empty());
        let custom_scheduler = FsrsScheduler::with_weights(0.90, Some(&weights))?;
        let preview = custom_scheduler.preview_next_intervals(None, base_ts)?;
        assert!(preview[2] >= 1);
        Ok(())
    }
}
