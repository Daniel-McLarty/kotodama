// SPDX-License-Identifier: MPL-2.0

use std::collections::{BTreeMap, HashSet};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use chrono::{Local, Utc};
use iced::Task;

use kotodama_core::anki::{reader, validator};
use crate::audio::capture::RecordingSession;
use crate::audio::playback;
use kotodama_core::audio::dsp;
use kotodama_core::models::{
    AnkiCard, CombinedScoreBreakdown, DailyGoal, DecodedAudio, DeckAudioReport, DeckConfig,
    FsrsCardState, FsrsRating, LessonBlockKind, LessonGradingState, MicLevelSnapshot, MoraAttempt,
    MoraTargetResolution, NavTab, PhonemeModelStatus, PitchExtractionConfig,
    PracticeEvaluationResult, PracticeMode, PracticeShortcutAction, PracticeTargetClip,
    ReferenceContourPreview, ReferenceMoraAlignment, ReferenceRealization,
    ReferenceVerificationRecord, ScoreThresholds, VadConfig,
};
use kotodama_core::scoring::card_targets;
use kotodama_core::scoring::fsrs_bridge::FsrsScheduler;
use kotodama_core::scoring::model_manager::OrtPhonemeCtcBackend;
use kotodama_core::scoring::mora::{MoraScorer, PhonemeCtcMoraScorer};
use kotodama_core::scoring::pitch;
use kotodama_core::scoring::practice as scoring_practice;
use kotodama_core::scoring::verifier;
use kotodama_core::storage::db::KotodamaDb;
use crate::ui::handlers::resolve_media_dir_for_source;
use crate::ui::messages::{Message, PreparedPracticeDeck};
use crate::ui::practice::{self, PracticePhase};
use crate::ui::state::{KotodamaApp, run_blocking};

/// Input bundle for background pronunciation evaluation of a recorded take.
pub(crate) struct PracticeEvaluationInput<'a> {
    pub card: &'a AnkiCard,
    pub mode: PracticeMode,
    pub target_clip: PracticeTargetClip,
    pub scored_audio: DecodedAudio,
    pub reference_audio: Option<DecodedAudio>,
    pub reference_path: Option<PathBuf>,
    pub reference_realization: Option<ReferenceRealization>,
    pub thresholds: &'a ScoreThresholds,
    pub duration_ms: u64,
    pub mora_scorer: Option<&'a dyn MoraScorer>,
}

impl KotodamaApp {
    pub(crate) fn handle_practice_message(
        &mut self,
        message: Message,
    ) -> ControlFlow<Task<Message>, Message> {
        match message {
            Message::LoadDailyLesson => {
                return ControlFlow::Break(self.launch_daily_lesson_refresh());
            }
            Message::DailyLessonLoaded(result) => match result {
                Ok((profile, plan)) => {
                    self.skill_profile = profile.clone();
                    self.dashboard_state.snapshot.skill_profile = profile;
                    self.daily_lesson = plan;
                }
                Err(err_msg) => {
                    self.report_error_message("Failed to Load Daily Lesson", err_msg, None);
                }
            },
            Message::StartDailyLesson => {
                if let Some(plan) = self.daily_lesson.clone() {
                    self.stop_practice_audio_and_countdown();
                    self.practice_state
                        .begin_daily_lesson(&plan, self.settings.blind_mode);
                    return ControlFlow::Break(self.launch_active_card_background_tasks());
                }
                return ControlFlow::Break(self.launch_daily_lesson_refresh());
            }
            Message::StartPlacementCheck => {
                let cards = self.loaded_cards.clone();
                let mut corpus = Vec::new();
                for card in cards.iter().take(60) {
                    let word_utt = card_targets::resolve_canonical_card_target(
                        card,
                        PracticeTargetClip::Word,
                    )
                    .ok()
                    .flatten();
                    let sentence_utt = card
                        .sentence_audio
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .and_then(|_| {
                            card_targets::resolve_canonical_card_target(
                                card,
                                PracticeTargetClip::Sentence,
                            )
                            .ok()
                            .flatten()
                        });
                    if let Some(entry) = kotodama_core::models::ByorCorpusEntry::from_card_and_targets(
                        card,
                        word_utt.as_ref(),
                        sentence_utt.as_ref(),
                    ) {
                        corpus.push(entry);
                    }
                }
                let items = kotodama_core::learn::generate_placement_check(&corpus, &cards);
                if items.is_empty() {
                    self.report_warning(
                        "Placement Check Unavailable",
                        "No multi-mora BYOR recordings are available in the active deck yet.",
                        None,
                    );
                } else {
                    self.stop_practice_audio_and_countdown();
                    self.practice_state.begin_placement_check(items);
                    return ControlFlow::Break(self.launch_active_card_background_tasks());
                }
            }
            Message::AnswerPerceptionOption(opt_idx) => {
                if !self.practice_state.lesson_active
                    || self.practice_state.perception_selected_option.is_some()
                {
                    return ControlFlow::Break(Task::none());
                }
                let Some(item) = self.practice_state.current_lesson_item().cloned() else {
                    return ControlFlow::Break(Task::none());
                };
                let Some(question) = &item.perception else {
                    return ControlFlow::Break(Task::none());
                };
                let Some(opt) = question.options.get(opt_idx) else {
                    return ControlFlow::Break(Task::none());
                };
                let is_correct = opt.is_correct;
                self.practice_state.perception_selected_option = Some(opt_idx);
                if self.practice_state.is_placement_check {
                    if is_correct {
                        self.practice_state.placement_correct_count += 1;
                    }
                    return ControlFlow::Break(Task::none());
                }

                let score = if is_correct { 100.0 } else { 0.0 };
                let skill = question.target_skill;
                let db_path = match self.resolve_db_path() {
                    Ok(path) => path,
                    Err(_) => return ControlFlow::Break(Task::none()),
                };
                return ControlFlow::Break(Task::perform(
                    run_blocking(move || {
                        let mut db = KotodamaDb::open(&db_path)?;
                        db.record_skill_attempt(skill, score, is_correct)
                    }),
                    Message::SkillProfileUpdated,
                ));
            }
            Message::AdvanceLessonItem => {
                if !self.practice_state.lesson_active {
                    return ControlFlow::Break(Task::none());
                }
                self.stop_practice_audio_and_countdown();
                let is_placement = self.practice_state.is_placement_check;
                let placement_passed = self.practice_state.placement_correct_count >= 3;
                let minutes_spent = (self.practice_state.session_elapsed_ms / 60_000) as u32;
                let has_next = self
                    .practice_state
                    .advance_lesson_item(self.settings.blind_mode);
                if has_next {
                    return ControlFlow::Break(self.launch_active_card_background_tasks());
                }
                let db_path = match self.resolve_db_path() {
                    Ok(path) => path,
                    Err(_) => return ControlFlow::Break(Task::none()),
                };
                if is_placement {
                    if placement_passed {
                        return ControlFlow::Break(Task::perform(
                            run_blocking(move || {
                                let mut db = KotodamaDb::open(&db_path)?;
                                db.set_placement_tested_out(true)
                            }),
                            Message::SkillProfileUpdated,
                        ));
                    }
                    return ControlFlow::Break(self.launch_daily_lesson_refresh());
                }
                let today = Local::now().date_naive();
                return ControlFlow::Break(Task::perform(
                    run_blocking(move || {
                        let mut db = KotodamaDb::open(&db_path)?;
                        let streak = db.record_completed_daily_lesson(today, minutes_spent)?;
                        Ok(streak)
                    }),
                    |res: Result<kotodama_core::models::DailyStreak, String>| match res {
                        Ok(streak) => Message::DailyStreakRefreshed(streak),
                        Err(_) => Message::LoadDailyLesson,
                    },
                ));
            }
            Message::DailyStreakRefreshed(streak) => {
                self.streak = streak.clone();
                self.dashboard_state.snapshot.streak = streak;
                return ControlFlow::Break(self.launch_daily_lesson_refresh());
            }
            Message::OpenLessonGuide(lesson_id) => {
                self.stop_practice_audio_and_countdown();
                self.active_tab = NavTab::Learn;
                self.learn_sub_tab = crate::ui::learn::LearnSubTab::MicroLessons;
                if let Some(lesson) = kotodama_core::learn::find_micro_lesson(&lesson_id) {
                    self.selected_lesson_id = lesson.id;
                }
            }
            Message::AbPlaybackFinished(res) => {
                self.practice_state.ab_playback_active = false;
                if let Err(err_msg) = res {
                    self.report_error_message("A/B Playback Failed", err_msg, None);
                }
            }
            Message::SelectPracticeFocus(focus) => {
                self.active_practice_focus = focus;
            }
            Message::PracticeStartFocusChallenge(focus) => {
                self.active_practice_focus = focus;
                return ControlFlow::Break(self.handle_practice_start_session(false));
            }
            Message::PracticeStartSession { extra_study } => {
                return ControlFlow::Break(self.handle_practice_start_session(extra_study));
            }
            Message::PracticeDeckPrepared(result) => {
                return ControlFlow::Break(self.handle_practice_deck_prepared(result));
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
                    return ControlFlow::Break(self.launch_active_card_background_tasks());
                }
                return ControlFlow::Break(self.handle_practice_start_session(true));
            }
            Message::PracticeSelectTargetClip(clip) => {
                if self.practice_state.phase == PracticePhase::ActiveCard
                    && self.practice_state.target_clip != clip
                {
                    self.stop_practice_audio_and_countdown();
                    self.practice_state.switch_target_clip(clip);
                    return ControlFlow::Break(self.launch_reference_decode_task());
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
                    return ControlFlow::Break(self.handle_practice_play_reference());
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
                    return ControlFlow::Break(self.handle_practice_play_reference());
                }
            }
            Message::PracticeReferenceDecoded { generation, result } => {
                if generation != self.practice_state.card_generation {
                    return ControlFlow::Break(Task::none());
                }
                self.practice_state.is_decoding_reference = false;
                match result {
                    Ok((decoded, contour, verification)) => {
                        self.practice_state.reference_audio = Some(decoded);
                        self.practice_state.reference_contour = contour;
                        self.practice_state.reference_verification = verification;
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
                    return ControlFlow::Break(Task::none());
                }
                if let Err(err_msg) = result {
                    self.practice_state.awaiting_shadow_countdown = false;
                    self.report_error_message(
                        "Reference Playback Failed",
                        err_msg,
                        Some("Verify your media directory and audio output device are connected.".to_string()),
                    );
                } else if self.practice_state.awaiting_shadow_countdown
                    && self.active_tab == kotodama_core::models::NavTab::Practice
                    && self.practice_state.phase == PracticePhase::ActiveCard
                {
                    self.practice_state.start_countdown(Instant::now());
                }
            }
            Message::PracticeToggleRecording => {
                if self.practice_state.phase != PracticePhase::ActiveCard {
                    return ControlFlow::Break(Task::none());
                }
                if let Some(session) = self.practice_recording.take() {
                    return ControlFlow::Break(self.finalize_practice_recording(session));
                }
                self.practice_state.cancel_countdown();
                self.start_practice_recording();
            }
            Message::PracticeTakeEvaluated {
                take_generation,
                result,
            } => {
                if take_generation != self.practice_state.take_generation {
                    return ControlFlow::Break(Task::none());
                }
                self.practice_state.is_scoring = false;
                match result {
                    Ok(evaluation) => {
                        if self.practice_state.selected_mora_index.is_none()
                            && evaluation
                                .mora_evaluation
                                .as_ref()
                                .is_some_and(|m| !m.attempts.is_empty())
                        {
                            self.practice_state.selected_mora_index = Some(0);
                        }
                        let score_pct = evaluation.breakdown.combined_score_percent;
                        self.practice_state.last_evaluation = Some(evaluation);

                        if self.practice_state.lesson_active
                            && let Some(block) = self.practice_state.current_lesson_block().cloned()
                            && let Some(item) = self.practice_state.current_lesson_item().cloned()
                            && block.grading_state == LessonGradingState::Graded
                        {
                            let mut tasks = Vec::new();
                            if let Ok(db_path) = self.resolve_db_path() {
                                let skill = item.target_skill;
                                let is_sentence = block.kind == LessonBlockKind::SentenceShadowing;
                                let deck_name = item.card.deck_name.clone();
                                let card_id = item.card.card_id;
                                tasks.push(Task::perform(
                                    run_blocking(move || {
                                        let mut db = KotodamaDb::open(&db_path)?;
                                        let mut profile =
                                            db.record_skill_attempt(skill, score_pct, score_pct >= 70.0)?;
                                        if is_sentence {
                                            profile = db.record_sentence_ceiling_score(score_pct)?;
                                        }
                                        let _ = db.mark_byor_exemplars_practiced(
                                            &deck_name,
                                            &[card_id],
                                        );
                                        Ok(profile)
                                    }),
                                    Message::SkillProfileUpdated,
                                ));
                            }
                            if score_pct < 70.0
                                && let Some(native) = self.practice_state.reference_audio.clone()
                                && let Some(take) = self.practice_state.last_take.as_ref()
                            {
                                let user_audio = take.playable_audio().clone();
                                let speed = self.settings.playback_speed;
                                self.practice_state.ab_playback_active = true;
                                tasks.push(Task::perform(
                                    run_blocking(move || {
                                        playback::play_ab_comparison(native, user_audio, speed)
                                    }),
                                    Message::AbPlaybackFinished,
                                ));
                            }
                            if !tasks.is_empty() {
                                return ControlFlow::Break(Task::batch(tasks));
                            }
                        }
                    }
                    Err(err_msg) => {
                        self.report_error_message(
                            "Pronunciation Scoring Failed",
                            err_msg,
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
                    return ControlFlow::Break(Task::none());
                }
                let Some(take) = self.practice_state.last_take.as_ref() else {
                    self.report_warning(
                        "No Recorded Take Yet",
                        "Press R to record your pronunciation first, then press T to play it back.",
                        None,
                    );
                    return ControlFlow::Break(Task::none());
                };
                let audio = take.playable_audio().clone();
                if audio.samples.is_empty() {
                    self.report_warning(
                        "Empty Recording",
                        "The recorded take contained zero playable samples.",
                        Some("Check your microphone input level in Settings and try again.".to_string()),
                    );
                    return ControlFlow::Break(Task::none());
                }
                self.practice_state.is_playing_user_take = true;
                let speed = self.settings.playback_speed;
                return ControlFlow::Break(Task::perform(
                    run_blocking(move || playback::play_decoded_audio(audio, speed)),
                    Message::PracticeUserTakePlaybackFinished,
                ));
            }
            Message::PracticeUserTakePlaybackFinished(result) => {
                self.practice_state.is_playing_user_take = false;
                if let Err(err_msg) = result {
                    self.report_error_message(
                        "Take Playback Failed",
                        err_msg,
                        Some("Verify your audio output device is connected.".to_string()),
                    );
                }
            }
            Message::PracticeSubmitRating { rating, is_manual } => {
                return ControlFlow::Break(self.handle_practice_submit_rating(rating, is_manual));
            }
            Message::PracticeReviewCommitted {
                card_generation,
                was_manual_override,
                result,
            } => {
                if card_generation != self.practice_state.card_generation {
                    return ControlFlow::Break(Task::none());
                }
                self.practice_state.is_committing = false;
                match result {
                    Ok((outcome, streak, latest_pitch)) => {
                        self.sync_streak_state(streak);
                        self.total_review_count = self.total_review_count.saturating_add(1);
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

                        let eval_snapshot = self.practice_state.last_evaluation.take();
                        self.practice_state.record_committed_card(
                            eval_snapshot.as_ref(),
                            was_manual_override,
                            outcome.applied_rating,
                        );
                        self.practice_state.last_evaluation = eval_snapshot;
                        return ControlFlow::Break(self.advance_or_finish_practice_queue(true));
                    }
                    Err(err_msg) => {
                        self.report_error_message(
                            "Could Not Save Review",
                            err_msg,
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
                    return ControlFlow::Break(Task::none());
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
                    return ControlFlow::Break(Task::none());
                }
                self.stop_practice_audio_and_countdown();
                return ControlFlow::Break(self.advance_or_finish_practice_queue(false));
            }
            Message::PracticeKeyShortcut(action) => {
                return ControlFlow::Break(self.handle_practice_shortcut(action));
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
            other => return ControlFlow::Continue(other),
        }
        ControlFlow::Break(Task::none())
    }

    pub(crate) fn stop_practice_audio_and_countdown(&mut self) {
        if let Some(session) = self.practice_recording.take() {
            drop(session);
        }
        self.practice_mic_level = MicLevelSnapshot::default();
        self.practice_state.cancel_countdown();
        self.practice_state.is_playing_reference = false;
        self.practice_state.is_playing_user_take = false;
    }

    pub(crate) fn resolve_practice_card_audio_path(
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
        validator::resolve_media_path(&media_dir, filename).ok_or_else(|| {
            anyhow::anyhow!(
                "Card '{}' has no valid audio filename for {}.",
                card.display_label(),
                clip.label()
            )
        })
    }

    fn advance_or_finish_practice_queue(&mut self, check_daily_cap: bool) -> Task<Message> {
        self.practice_state.current_index = self.practice_state.current_index.saturating_add(1);

        if check_daily_cap
            && !self.practice_state.cap_override_active
            && self.streak.is_daily_goal_met()
        {
            self.practice_state.summary.daily_cap_reached = true;
            self.practice_state.phase = PracticePhase::SessionComplete { cap_reached: true };
            self.practice_state.card_started_at = None;
            return Task::none();
        }

        if self.practice_state.current_index >= self.practice_state.queue.len() {
            self.practice_state.phase = PracticePhase::SessionComplete { cap_reached: false };
            self.practice_state.card_started_at = None;
            return Task::none();
        }

        self.practice_state
            .prepare_current_card(self.active_mode, self.settings.blind_mode);
        self.launch_active_card_background_tasks()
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
        let db_path = self.resolve_db_path_opt();
        let include_basic_short = self.settings.include_basic_short_words;
        let focus = self.active_practice_focus;
        let custom_weights = self.settings.fsrs_custom_weights.clone();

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
                        .or_else(|| resolve_media_dir_for_source(&deck.source));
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
                        discovered_media = resolve_media_dir_for_source(&deck.source);
                    }
                }

                if cards.iter().any(|c| c.phonetic_profile.is_none()) {
                    kotodama_core::scoring::card_targets::annotate_deck_phonetic_profiles(
                        &mut cards,
                    );
                }

                let active_cards: Vec<&AnkiCard> = workspace
                    .filter_active_cards(&deck_name, &cards)
                    .into_iter()
                    .filter(|card| {
                        focus != kotodama_core::models::PracticeFocus::AllDue
                            || include_basic_short
                            || !kotodama_core::scoring::practice::is_basic_short_word_card(card)
                    })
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
                    let weakest_kana = if focus == kotodama_core::models::PracticeFocus::WeakestKana
                    {
                        let stats = db.list_all_kana_stats()?;
                        kotodama_core::scoring::practice::weakest_kana_from_stats(&stats, 5)
                    } else {
                        Vec::new()
                    };
                    let active_ids = kotodama_core::scoring::practice::filter_cards_for_focus(
                        &active_cards,
                        focus,
                        &weakest_kana,
                    );
                    let latest_pitch = db.latest_pitch_errors_by_card()?;
                    let ordered_ids = if focus != kotodama_core::models::PracticeFocus::AllDue {
                        let due_first =
                            db.list_due_card_ids_curriculum(&cards, &active_ids, Utc::now())?;
                        let mut combined = due_first;
                        for id in active_ids {
                            if !combined.contains(&id) {
                                combined.push(id);
                            }
                        }
                        combined
                    } else if extra_study {
                        active_ids
                    } else {
                        db.list_due_card_ids_curriculum(&cards, &active_ids, Utc::now())?
                    };
                    let (first_fsrs, first_previews) = if let Some(&first_id) = ordered_ids.first() {
                        load_card_fsrs_context(&db_path, first_id, custom_weights.as_deref())?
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
                    let ordered_ids = kotodama_core::scoring::practice::filter_cards_for_focus(
                        &active_cards,
                        focus,
                        &[],
                    );
                    Ok(PreparedPracticeDeck {
                        cards,
                        ordered_ids,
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

                let mut by_id: BTreeMap<i64, AnkiCard> = active_cards
                    .into_iter()
                    .map(|card| (card.card_id, card.clone()))
                    .collect();
                let queue: Vec<AnkiCard> = ordered_ids
                    .into_iter()
                    .filter_map(|id| by_id.remove(&id))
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
                self.report_error_message(
                    "Could Not Start Practice Session",
                    err_msg,
                    Some("Check your Anki source and database settings in Setup.".to_string()),
                );
                Task::none()
            }
        }
    }

    pub(super) fn launch_active_card_background_tasks(&mut self) -> Task<Message> {
        let decode_task = self.launch_reference_decode_task();
        let Some(card) = self.practice_state.current_card() else {
            return decode_task;
        };
        let card_id = card.card_id;
        let card_generation = self.practice_state.card_generation;
        let Some(db_path) = self.resolve_db_path_opt() else {
            return decode_task;
        };

        let custom_weights = self.settings.fsrs_custom_weights.clone();
        let fsrs_task = Task::perform(
            run_blocking(move || load_card_fsrs_context(&db_path, card_id, custom_weights.as_deref())),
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
        let media_dir = self.resolve_active_media_dir();
        let db_path = self.resolve_db_path_opt();
        let scorer = self.phoneme_scorer.clone();
        let path_result = self.resolve_practice_card_audio_path(&card, clip);

        match path_result {
            Ok(audio_path) => {
                self.practice_state.is_decoding_reference = true;
                self.practice_state.reference_audio_error = None;
                Task::perform(
                    run_blocking(move || {
                        decode_reference_with_contour_and_verify(
                            &audio_path,
                            card,
                            clip,
                            media_dir,
                            db_path,
                            scorer,
                        )
                    }),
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
        let Some(card) = self.practice_state.current_card() else {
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

        let path_result =
            self.resolve_practice_card_audio_path(card, self.practice_state.target_clip);
        match path_result {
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

    pub(super) fn start_practice_recording(&mut self) {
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

    pub(crate) fn finalize_practice_recording(
        &mut self,
        session: RecordingSession,
    ) -> Task<Message> {
        self.practice_mic_level = MicLevelSnapshot::default();
        match session.finish() {
            Ok(take) => {
                self.practice_state.text_revealed = true;
                self.practice_state.take_generation =
                    self.practice_state.take_generation.saturating_add(1);
                let take_generation = self.practice_state.take_generation;

                let speech_detected = take.speech_detected;
                let scored_audio = take.playable_audio().clone();
                self.practice_state.last_take = Some(take);

                if !speech_detected || scored_audio.samples.is_empty() {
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
                let ref_realization = self
                    .practice_state
                    .reference_verification
                    .as_ref()
                    .and_then(|v| v.reference_realization.clone());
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
                        let fallback_scorer = if scorer_arc.is_none() {
                            match ready_cache_dir {
                                Some(dir) if needs_mora_scorer => Some(PhonemeCtcMoraScorer::new(
                                    OrtPhonemeCtcBackend::load_from_dir(&dir)?,
                                )),
                                Some(dir) => OrtPhonemeCtcBackend::load_from_dir(&dir)
                                    .ok()
                                    .map(PhonemeCtcMoraScorer::new),
                                None => None,
                            }
                        } else {
                            None
                        };
                        let scorer_ref: Option<&dyn MoraScorer> = scorer_arc
                            .as_deref()
                            .map(|s| s as &dyn MoraScorer)
                            .or_else(|| fallback_scorer.as_ref().map(|s| s as &dyn MoraScorer));
                        evaluate_practice_take(PracticeEvaluationInput {
                            card: &card,
                            mode,
                            target_clip,
                            scored_audio,
                            reference_audio: ref_audio,
                            reference_path: ref_path,
                            reference_realization: ref_realization,
                            thresholds: &thresholds,
                            duration_ms,
                            mora_scorer: scorer_ref,
                        })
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
                        .map(|m| {
                            m.attempts
                                .iter()
                                .map(|j| {
                                    MoraAttempt::from_judgement(j, card.card_id, eval.evaluated_at)
                                })
                                .collect()
                        })
                        .unwrap_or_default(),
                    eval.pitch_analysis.as_ref().map(|p| p.dtw_distance),
                    eval.duration_ms,
                    eval.pitch_analysis.as_ref().map(|p| p.pitch_error_percent),
                )
            } else {
                let score_percent = manual_rating_score_percent(rating, &thresholds);
                let mode = self.active_mode;
                let fallback_breakdown = CombinedScoreBreakdown {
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

        let db_path = match self.resolve_db_path() {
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
        let custom_weights = self.settings.fsrs_custom_weights.clone();
        self.practice_state.is_committing = true;
        Task::perform(
            run_blocking(move || {
                let mut db = KotodamaDb::open(&db_path)?;
                let scheduler = FsrsScheduler::with_weights(0.90, custom_weights.as_deref())?;
                let (_review_id, outcome, streak) = scheduler
                    .record_review_with_streak_minutes_on_date(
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
            PracticeShortcutAction::RateCard(rating) => {
                if self.practice_state.lesson_active
                    && self
                        .practice_state
                        .current_lesson_block()
                        .is_some_and(|b| b.kind == LessonBlockKind::PerceptionDrill)
                {
                    let idx = match rating {
                        FsrsRating::Again => 0,
                        FsrsRating::Hard => 1,
                        FsrsRating::Good => 2,
                        FsrsRating::Easy => 3,
                    };
                    return self.update(Message::AnswerPerceptionOption(idx));
                }
                self.update(Message::PracticeSubmitRating {
                    rating,
                    is_manual: true,
                })
            }
            PracticeShortcutAction::AcceptRecommended => {
                if self.practice_state.lesson_active {
                    return self.update(Message::AdvanceLessonItem);
                }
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
            PracticeShortcutAction::ToggleBlindMode
            | PracticeShortcutAction::TogglePlaybackSpeed => Task::none(),
        }
    }
}

pub(crate) fn practice_keyboard_event(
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

fn decode_reference_with_contour_and_verify(
    audio_path: &Path,
    mut card: AnkiCard,
    clip: PracticeTargetClip,
    media_dir: Option<PathBuf>,
    db_path: Option<PathBuf>,
    scorer: Option<Arc<PhonemeCtcMoraScorer<OrtPhonemeCtcBackend>>>,
) -> anyhow::Result<(
    DecodedAudio,
    Option<ReferenceContourPreview>,
    Option<ReferenceVerificationRecord>,
)> {
    let decoded = playback::decode_audio_file(audio_path)?;
    let contour = dsp::extract_f0_contour(&decoded, &PitchExtractionConfig::default())
        .ok()
        .and_then(|f0| dsp::normalize_to_semitones(&f0).ok())
        .map(|(semitones, median_hz)| ReferenceContourPreview {
            semitones,
            median_hz,
        });

    let verification = match (media_dir.as_deref(), scorer.as_deref()) {
        (Some(dir), Some(active_scorer)) => {
            let mut db = db_path.as_deref().and_then(|p| KotodamaDb::open(p).ok());
            let record = verifier::verify_card_clip_cached(
                &mut card,
                clip,
                dir,
                active_scorer,
                db.as_ref(),
                Some(&decoded),
            );
            if let (Some(rec), Some(conn)) = (record.as_ref(), db.as_mut())
                && !rec.passed
            {
                let excludable = verifier::filter_auto_excludable_issues(&card, clip, &rec.issues);
                if !excludable.is_empty() {
                    let reason = excludable
                        .iter()
                        .map(|issue| issue.summary())
                        .collect::<Vec<_>>()
                        .join("; ");
                    let _ = conn.apply_canonical_auto_exclusions(
                        &card.deck_name,
                        &[(card.card_id, card.display_label(), reason)],
                        &HashSet::new(),
                    );
                }
            }
            record
        }
        _ => None,
    };

    Ok((decoded, contour, verification))
}

fn load_card_fsrs_context(
    db_path: &Path,
    card_id: i64,
    custom_weights: Option<&[f32]>,
) -> anyhow::Result<(Option<FsrsCardState>, [u32; 4])> {
    let db = KotodamaDb::open(db_path)?;
    let existing = db.get_fsrs_state(card_id)?;
    let scheduler = FsrsScheduler::with_weights(0.90, custom_weights)?;
    let previews = scheduler.preview_next_intervals(existing.as_ref(), Utc::now())?;
    Ok((existing, previews))
}

pub(crate) fn evaluate_practice_take(
    input: PracticeEvaluationInput<'_>,
) -> anyhow::Result<PracticeEvaluationResult> {
    let now = Utc::now();
    let reference = match input.reference_audio {
        Some(audio) => Some(audio),
        None => match input.reference_path {
            Some(path) if path.is_file() => Some(playback::decode_audio_file(&path)?),
            _ => None,
        },
    };

    let resolution = card_targets::resolve_card_mora_target(input.card, input.target_clip);
    let mut ref_alignment = match (&resolution, input.mora_scorer, reference.as_ref()) {
        (MoraTargetResolution::Ready { kana, is_sentence, canonical }, Some(scorer), Some(ref_buf)) => {
            let spans = if let Some(c) = canonical.as_ref() {
                scorer.align_canonical_morae(c, ref_buf, *is_sentence)
            } else {
                scorer.align_morae(kana, ref_buf, *is_sentence)
            };
            spans.ok().flatten().map(|mora_spans| ReferenceMoraAlignment {
                mora_spans,
                derived_mora_units: None,
            })
        }
        _ => None,
    };

    if matches!(
        resolution,
        MoraTargetResolution::DeriveFromReferenceAudio { .. }
    ) && let Some(scorer) = input.mora_scorer
    {
        match reference.as_ref() {
            Some(ref_buf) => match input.mode {
                PracticeMode::MoraPurity | PracticeMode::CombinedShadowing => {
                    ref_alignment = scorer.derive_reference_mora_target(ref_buf)?;
                    if ref_alignment
                        .as_ref()
                        .and_then(|a| a.derived_mora_units.as_ref())
                        .is_none_or(Vec::is_empty)
                    {
                        anyhow::bail!(
                            "Could not decode Japanese phonemes from the reference sentence audio for '{}'.",
                            input.card.display_label()
                        );
                    }
                }
                PracticeMode::PitchAccent => {
                    ref_alignment = scorer
                        .derive_reference_mora_target(ref_buf)
                        .ok()
                        .flatten();
                }
            },
            None if input.mode != PracticeMode::PitchAccent => {
                anyhow::bail!(
                    "Reference sentence audio is unavailable for '{}'; check collection.media.",
                    input.card.display_label()
                );
            }
            None => {}
        }
    }

    let reference_units = input
        .reference_realization
        .as_ref()
        .map(|r| r.mora_units.clone())
        .filter(|units| !units.is_empty())
        .or_else(|| {
            ref_alignment
                .as_ref()
                .and_then(|a| a.derived_mora_units.clone())
                .filter(|units| !units.is_empty())
        });

    let mora_evaluation = match input.mode {
        PracticeMode::MoraPurity | PracticeMode::CombinedShadowing => {
            let scorer = input.mora_scorer.ok_or_else(|| {
                anyhow::anyhow!(
                    "Japanese phoneme model is not ready yet. Download it in Settings or wait for the first-run download to finish."
                )
            })?;
            match &resolution {
                MoraTargetResolution::Ready {
                    kana,
                    is_sentence,
                    canonical,
                } => {
                    let req = kotodama_core::models::MoraScoreRequest {
                        target_kana_sequence: kana.clone(),
                        is_sentence: *is_sentence,
                        target_mora_units: None,
                        canonical_utterance: canonical.clone(),
                        user_audio: input.scored_audio.clone(),
                    };
                    Some(scorer.score_morae_dual_target(&req, reference_units.as_deref())?)
                }
                MoraTargetResolution::DeriveFromReferenceAudio { .. } => {
                    let align = ref_alignment.as_ref().ok_or_else(|| {
                        anyhow::anyhow!(
                            "Could not derive sentence morae from reference audio for '{}'.",
                            input.card.display_label()
                        )
                    })?;
                    let derived_units = align.derived_mora_units.as_ref().ok_or_else(|| {
                        anyhow::anyhow!(
                            "Could not derive sentence morae from reference audio for '{}'.",
                            input.card.display_label()
                        )
                    })?;
                    let target_kana_sequence: String =
                        derived_units.iter().map(|u| u.label.as_str()).collect();
                    Some(scorer.score_morae(&kotodama_core::models::MoraScoreRequest {
                        target_kana_sequence,
                        is_sentence: true,
                        target_mora_units: Some(derived_units.clone()),
                        canonical_utterance: None,
                        user_audio: input.scored_audio.clone(),
                    })?)
                }
            }
        }
        PracticeMode::PitchAccent => None,
    };

    let pitch_analysis = match input.mode {
        PracticeMode::PitchAccent | PracticeMode::CombinedShadowing => {
            let ref_buf = reference.as_ref().ok_or_else(|| {
                anyhow::anyhow!(
                    "Reference audio is unavailable for '{}'; check collection.media.",
                    input.card.display_label()
                )
            })?;
            let pitch_cfg = PitchExtractionConfig::default();
            if let (Some(scorer), Some(ref_align)) = (input.mora_scorer, ref_alignment.as_ref()) {
                let user_spans = mora_evaluation
                    .as_ref()
                    .map(|m| m.mora_spans.clone())
                    .filter(|s| !s.is_empty())
                    .or_else(|| match &resolution {
                        MoraTargetResolution::Ready { kana, is_sentence, canonical } => {
                            if let Some(c) = canonical.as_ref() {
                                scorer.align_canonical_morae(c, &input.scored_audio, *is_sentence)
                            } else {
                                scorer.align_morae(kana, &input.scored_audio, *is_sentence)
                            }
                            .ok()
                            .flatten()
                        }
                        MoraTargetResolution::DeriveFromReferenceAudio { .. } => ref_align
                            .derived_mora_units
                            .as_deref()
                            .and_then(|units| {
                                scorer
                                    .align_derived_morae(units, &input.scored_audio, true)
                                    .ok()
                                    .flatten()
                            }),
                    });

                let mut active_ref_spans = ref_align.mora_spans.clone();
                let mut canonical_ref = match &resolution {
                    MoraTargetResolution::Ready { canonical, .. } => canonical.as_ref(),
                    MoraTargetResolution::DeriveFromReferenceAudio { .. } => None,
                };
                if let (Some(u_spans), Some(ref_units)) =
                    (user_spans.as_ref(), reference_units.as_deref())
                    && u_spans.len() != active_ref_spans.len()
                    && u_spans.len() == ref_units.len()
                    && let Ok(Some(realigned_ref)) = scorer.align_derived_morae(
                        ref_units,
                        ref_buf,
                        input.target_clip == PracticeTargetClip::Sentence,
                    )
                {
                    active_ref_spans = realigned_ref;
                    canonical_ref = None;
                }

                Some(pitch::score_pitch_with_canonical_mora_alignment(
                    ref_buf,
                    &input.scored_audio,
                    &pitch_cfg,
                    Some(&active_ref_spans),
                    user_spans.as_deref(),
                    canonical_ref,
                )?)
            } else {
                Some(pitch::score_pitch(
                    ref_buf,
                    &input.scored_audio,
                    &pitch_cfg,
                )?)
            }
        }
        PracticeMode::MoraPurity => None,
    };

    let breakdown = scoring_practice::combine_practice_score(
        input.mode,
        mora_evaluation
            .as_ref()
            .map(|m| m.mora_accuracy_percent),
        pitch_analysis.as_ref().map(|p| p.pitch_error_percent),
        input.thresholds,
    )?;

    let canonical_for_cues = match &resolution {
        MoraTargetResolution::Ready { canonical, .. } => canonical.as_ref(),
        MoraTargetResolution::DeriveFromReferenceAudio { .. } => None,
    };
    let coaching_cues = if let Some(canon) = canonical_for_cues {
        let spans = mora_evaluation
            .as_ref()
            .map(|m| m.mora_spans.as_slice())
            .unwrap_or(&[]);
        let rhythm = (!spans.is_empty()).then(|| {
            kotodama_core::kotodama_scoring::coaching::evaluate_mora_rhythm(spans, Some(canon))
        });
        let loudness = pitch_analysis
            .as_ref()
            .and_then(|p| p.mora_pitch.as_ref())
            .filter(|_| spans.len() == canon.morae.len())
            .map(|mp| {
                kotodama_core::kotodama_scoring::coaching::detect_rms_loudness_spikes(
                    &input.scored_audio,
                    spans,
                    &mp.morae,
                )
            });
        kotodama_core::kotodama_scoring::coaching::generate_pattern_coaching_cues(
            canon,
            pitch_analysis.as_ref().and_then(|p| p.mora_pitch.as_ref()),
            rhythm.as_ref(),
            loudness.as_ref(),
        )
    } else {
        Vec::new()
    };

    Ok(PracticeEvaluationResult {
        card_id: input.card.card_id,
        mode: input.mode,
        mora_evaluation,
        pitch_analysis,
        breakdown,
        duration_ms: input.duration_ms,
        evaluated_at: now,
        coaching_cues,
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

impl KotodamaApp {
    /// Loads the Learner Skill Profile, indexes the BYOR corpus if needed, and generates Today's Lesson.
    pub(crate) fn launch_daily_lesson_refresh(&mut self) -> Task<Message> {
        let db_path = match self.resolve_db_path() {
            Ok(path) => path,
            Err(_) => return Task::none(),
        };
        let deck_name = self
            .deck_workspace
            .active_deck
            .as_ref()
            .map(|d| d.deck_name.clone());
        let workspace_cards = self.loaded_cards.clone();
        let today = Local::now().date_naive();

        Task::perform(
            run_blocking(move || {
                let mut db = KotodamaDb::open(&db_path)?;
                let profile = db.load_skill_profile()?;
                let Some(deck_name) = deck_name else {
                    return Ok((profile, None));
                };
                let cards = if workspace_cards.is_empty() {
                    db.load_imported_cards(&deck_name)?
                } else {
                    workspace_cards
                };
                if cards.is_empty() {
                    return Ok((profile, None));
                }
                let mut corpus = db.load_byor_corpus(&deck_name)?;
                if corpus.is_empty() {
                    let _ = db.index_byor_corpus_for_deck(&deck_name, &cards)?;
                    corpus = db.load_byor_corpus(&deck_name)?;
                }
                let plan = kotodama_core::learn::generate_daily_lesson(
                    today, &profile, &corpus, &cards,
                );
                Ok((profile, Some(plan)))
            }),
            Message::DailyLessonLoaded,
        )
    }
}
