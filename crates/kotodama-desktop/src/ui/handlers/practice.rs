// SPDX-License-Identifier: MPL-2.0

use std::collections::HashSet;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use chrono::Local;
use iced::Task;

use crate::audio::capture::RecordingSession;
use crate::audio::playback;
use crate::ui::messages::Message;
use crate::ui::practice::{self, LessonStep};
use crate::ui::state::{KotodamaApp, run_blocking};
use kotodama_core::anki::validator;
use kotodama_core::audio::dsp;
use kotodama_core::models::{
    AnkiCard, ByorCorpusEntry, DecodedAudio, FocusedPracticeKind, LessonBlockKind,
    LessonGradingState, MicLevelSnapshot, MoraAttempt, MoraTargetResolution, NavTab,
    PhonemeModelStatus, PitchExtractionConfig, PracticeEvaluationResult, PracticeMode,
    PracticeShortcutAction, PracticeTargetClip, ReferenceContourPreview, ReferenceMoraAlignment,
    ReferenceRealization, ReferenceVerificationRecord, ReviewLogEntry, ScoreThresholds, VadConfig,
};
use kotodama_core::scoring::card_targets;
use kotodama_core::scoring::model_manager::OrtPhonemeCtcBackend;
use kotodama_core::scoring::mora::{MoraScorer, PhonemeCtcMoraScorer};
use kotodama_core::scoring::pitch;
use kotodama_core::scoring::practice as scoring_practice;
use kotodama_core::scoring::verifier;
use kotodama_core::storage::db::KotodamaDb;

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
                    self.report_error_message("Could Not Prepare Today's Lesson", err_msg, None);
                }
            },
            Message::StartDailyLesson => {
                if self.is_deck_processing() {
                    return ControlFlow::Break(Task::none());
                }
                if let Some(plan) = self.daily_lesson.clone() {
                    self.stop_practice_audio_and_countdown();
                    self.practice_state
                        .begin_daily_lesson(&plan, self.settings.blind_mode);
                    return ControlFlow::Break(self.launch_reference_decode_task());
                }
                return ControlFlow::Break(self.launch_daily_lesson_refresh());
            }
            Message::StartFocusedPractice(kind) => {
                if self.is_deck_processing() {
                    return ControlFlow::Break(Task::none());
                }
                return ControlFlow::Break(self.handle_start_focused_practice(kind));
            }
            Message::StartPlacementCheck => {
                if self.is_deck_processing() {
                    return ControlFlow::Break(Task::none());
                }
                let active_cards: Vec<AnkiCard> = self
                    .active_practice_cards()
                    .into_iter()
                    .cloned()
                    .collect();
                let corpus = build_corpus_for_cards(&active_cards, 80);
                let items = kotodama_core::learn::generate_placement_check(&corpus, &active_cards);
                if items.is_empty() {
                    self.report_warning(
                        "Placement Check Unavailable",
                        "No multi-mora recordings are available in the active deck yet.",
                        None,
                    );
                } else {
                    self.stop_practice_audio_and_countdown();
                    self.practice_state.begin_placement_check(items);
                    return ControlFlow::Break(self.launch_reference_decode_task());
                }
            }
            Message::AnswerPerceptionOption(opt_idx) => {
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
                let Some(LessonStep::ListeningQuiz(quiz)) = self.practice_state.active_step_mut()
                else {
                    return ControlFlow::Break(Task::none());
                };
                if quiz.selected_option.is_some() {
                    return ControlFlow::Break(Task::none());
                }
                quiz.selected_option = Some(opt_idx);
                let pattern_label = question.correct_pattern.label().to_string();
                self.practice_state
                    .tracker
                    .record_listening(&pattern_label, is_correct);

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
                if !self.practice_state.is_active_lesson() {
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
                    return ControlFlow::Break(self.launch_reference_decode_task());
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
            Message::PracticeEndSession => {
                self.stop_practice_audio_and_countdown();
                self.practice_state.reset_to_lobby();
            }
            Message::PracticeSelectTargetClip(clip) => {
                if !self.practice_state.is_speaking_step() {
                    return ControlFlow::Break(Task::none());
                }
                let card = self.practice_state.current_card().cloned();
                let should_switch = self
                    .practice_state
                    .active_step()
                    .and_then(LessonStep::speaking)
                    .is_some_and(|s| !s.is_sentence_shadowing && s.target_clip != clip);
                if should_switch {
                    self.stop_practice_audio_and_countdown();
                    self.practice_state.card_generation =
                        self.practice_state.card_generation.saturating_add(1);
                    self.practice_state.take_generation =
                        self.practice_state.take_generation.saturating_add(1);
                    if let Some(speaking) = self
                        .practice_state
                        .active_step_mut()
                        .and_then(LessonStep::speaking_mut)
                    {
                        speaking.switch_target_clip(card.as_ref(), clip);
                    }
                    return ControlFlow::Break(self.launch_reference_decode_task());
                }
            }
            Message::PracticeSelectMora(index) => {
                if let Some(speaking) = self
                    .practice_state
                    .active_step_mut()
                    .and_then(LessonStep::speaking_mut)
                {
                    speaking.selected_mora_index = Some(index);
                }
            }
            Message::PracticeRevealText => {
                if let Some(speaking) = self
                    .practice_state
                    .active_step_mut()
                    .and_then(LessonStep::speaking_mut)
                {
                    speaking.text_revealed = true;
                }
            }
            Message::PracticeToggleShadowAutoRecord(enabled) => {
                self.practice_state.shadow_auto_record = enabled;
                if !enabled
                    && let Some(speaking) = self
                        .practice_state
                        .active_step_mut()
                        .and_then(LessonStep::speaking_mut)
                {
                    speaking.cancel_countdown();
                }
            }
            Message::PracticeStartShadowFlow => {
                if self.practice_state.is_speaking_step()
                    && self.practice_recording.is_none()
                    && self
                        .practice_state
                        .active_step()
                        .is_some_and(|s| !s.is_playing_reference())
                {
                    if let Some(speaking) = self
                        .practice_state
                        .active_step_mut()
                        .and_then(LessonStep::speaking_mut)
                    {
                        speaking.cancel_countdown();
                        speaking.awaiting_shadow_countdown = true;
                    }
                    return ControlFlow::Break(self.handle_practice_play_reference());
                }
            }
            Message::PracticePlayReference => {
                if self.practice_state.is_active_lesson()
                    && self.practice_recording.is_none()
                    && self
                        .practice_state
                        .active_step()
                        .is_some_and(|s| !s.is_playing_reference())
                {
                    let auto_shadow = self.practice_state.shadow_auto_record;
                    if let Some(speaking) = self
                        .practice_state
                        .active_step_mut()
                        .and_then(LessonStep::speaking_mut)
                        && speaking.is_sentence_shadowing
                        && auto_shadow
                    {
                        speaking.awaiting_shadow_countdown = true;
                    }
                    return ControlFlow::Break(self.handle_practice_play_reference());
                }
            }
            Message::PracticeReferenceDecoded { generation, result } => {
                if generation != self.practice_state.card_generation {
                    return ControlFlow::Break(Task::none());
                }
                if let Some(step) = self.practice_state.active_step_mut() {
                    match result {
                        Ok((decoded, contour, verification)) => {
                            step.set_reference_decoded(decoded, contour, verification);
                        }
                        Err(err_msg) => {
                            step.set_reference_error(err_msg);
                        }
                    }
                }
            }
            Message::PracticeReferencePlaybackFinished { generation, result } => {
                if let Some(step) = self.practice_state.active_step_mut() {
                    step.set_is_playing_reference(false);
                }
                if generation != self.practice_state.card_generation {
                    return ControlFlow::Break(Task::none());
                }
                if let Err(err_msg) = result {
                    if let Some(speaking) = self
                        .practice_state
                        .active_step_mut()
                        .and_then(LessonStep::speaking_mut)
                    {
                        speaking.awaiting_shadow_countdown = false;
                    }
                    self.report_error_message(
                        "Audio Playback Failed",
                        err_msg,
                        Some("Check your deck media folder and audio output device.".to_string()),
                    );
                } else if self.active_tab == NavTab::Practice
                    && let Some(speaking) = self
                        .practice_state
                        .active_step_mut()
                        .and_then(LessonStep::speaking_mut)
                    && speaking.awaiting_shadow_countdown
                {
                    speaking.start_countdown(Instant::now());
                }
            }
            Message::PracticeToggleRecording => {
                if !self.practice_state.is_speaking_step() {
                    if let Some(session) = self.practice_recording.take() {
                        drop(session);
                        self.practice_mic_level = MicLevelSnapshot::default();
                    }
                    return ControlFlow::Break(Task::none());
                }
                if let Some(session) = self.practice_recording.take() {
                    return ControlFlow::Break(self.finalize_practice_recording(session));
                }
                if let Some(speaking) = self
                    .practice_state
                    .active_step_mut()
                    .and_then(LessonStep::speaking_mut)
                {
                    speaking.cancel_countdown();
                }
                self.start_practice_recording();
            }
            Message::PracticeTakeEvaluated {
                take_generation,
                result,
            } => {
                if take_generation != self.practice_state.take_generation
                    || !self.practice_state.is_speaking_step()
                {
                    return ControlFlow::Break(Task::none());
                }

                match result {
                    Ok(evaluation) => {
                        let score_pct = evaluation.breakdown.combined_score_percent;
                        let first_eval_for_item;
                        let ref_audio_for_ab;
                        let user_audio_for_ab;

                        if let Some(speaking) = self
                            .practice_state
                            .active_step_mut()
                            .and_then(LessonStep::speaking_mut)
                        {
                            speaking.is_scoring = false;
                            if speaking.selected_mora_index.is_none()
                                && evaluation
                                    .mora_evaluation
                                    .as_ref()
                                    .is_some_and(|m| !m.attempts.is_empty())
                            {
                                speaking.selected_mora_index = Some(0);
                            }
                            first_eval_for_item = !speaking.graded_recorded;
                            speaking.graded_recorded = true;
                            ref_audio_for_ab = speaking.reference_audio.clone();
                            user_audio_for_ab =
                                speaking.last_take.as_ref().map(|t| t.playable_audio().clone());
                            speaking.last_evaluation = Some(evaluation.clone());
                        } else {
                            return ControlFlow::Break(Task::none());
                        }

                        let block = self.practice_state.current_lesson_block().cloned();
                        let item = self.practice_state.current_lesson_item().cloned();
                        let is_graded = block
                            .as_ref()
                            .is_some_and(|b| b.grading_state == LessonGradingState::Graded);

                        if first_eval_for_item && let Some(item_ref) = item.as_ref() {
                            self.practice_state.tracker.record_speaking(
                                item_ref.target_skill.label(),
                                &evaluation,
                                is_graded,
                            );
                        }

                        if let (Some(block), Some(item)) = (block, item)
                            && is_graded
                        {
                            let mut tasks = Vec::new();
                            if let Ok(db_path) = self.resolve_db_path() {
                                let skill = item.target_skill;
                                let is_sentence = block.kind == LessonBlockKind::SentenceShadowing;
                                let deck_name = item.card.deck_name.clone();
                                let card_id = item.card.card_id;
                                let mora_attempts: Vec<MoraAttempt> = evaluation
                                    .mora_evaluation
                                    .as_ref()
                                    .map(|m| {
                                        m.attempts
                                            .iter()
                                            .map(|j| {
                                                MoraAttempt::from_judgement(
                                                    j,
                                                    card_id,
                                                    evaluation.evaluated_at,
                                                )
                                            })
                                            .collect()
                                    })
                                    .unwrap_or_default();
                                let review_entry = ReviewLogEntry {
                                    id: None,
                                    event_id: None,
                                    device_id: None,
                                    card_id,
                                    deck_name: deck_name.clone(),
                                    word: item.card.word.clone(),
                                    kana: item.card.kana.clone(),
                                    practice_mode: evaluation.mode,
                                    mora_accuracy_percent: evaluation
                                        .breakdown
                                        .mora_accuracy_percent,
                                    pitch_error_percent: evaluation.breakdown.pitch_error_percent,
                                    dtw_distance: evaluation
                                        .pitch_analysis
                                        .as_ref()
                                        .map(|p| p.dtw_distance),
                                    combined_score_percent: evaluation
                                        .breakdown
                                        .combined_score_percent,
                                    recommended_rating: evaluation.breakdown.recommended_rating,
                                    applied_rating: evaluation.breakdown.recommended_rating,
                                    was_manual_override: false,
                                    duration_ms: evaluation.duration_ms,
                                    reviewed_at: evaluation.evaluated_at,
                                };
                                tasks.push(Task::perform(
                                    run_blocking(move || {
                                        let mut db = KotodamaDb::open(&db_path)?;
                                        let mut profile = db.record_skill_attempt(
                                            skill,
                                            score_pct,
                                            score_pct >= 70.0,
                                        )?;
                                        if is_sentence {
                                            profile = db.record_sentence_ceiling_score(score_pct)?;
                                        }
                                        let _ = db.mark_byor_exemplars_practiced(
                                            &deck_name,
                                            &[card_id],
                                        );
                                        let _ = db.record_speaking_drill_analytics(
                                            &review_entry,
                                            &mora_attempts,
                                        );
                                        Ok(profile)
                                    }),
                                    Message::SkillProfileUpdated,
                                ));
                            }
                            if score_pct < 70.0
                                && let (Some(native), Some(user_audio)) =
                                    (ref_audio_for_ab, user_audio_for_ab)
                            {
                                let speed = self.settings.playback_speed;
                                if let Some(speaking) = self
                                    .practice_state
                                    .active_step_mut()
                                    .and_then(LessonStep::speaking_mut)
                                {
                                    speaking.ab_playback_active = true;
                                }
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
                        if let Some(speaking) = self
                            .practice_state
                            .active_step_mut()
                            .and_then(LessonStep::speaking_mut)
                        {
                            speaking.is_scoring = false;
                        }
                        self.report_error_message(
                            "Pronunciation Check Failed",
                            err_msg,
                            Some("Speak clearly into the microphone and try another take.".to_string()),
                        );
                    }
                }
            }
            Message::PracticePlayUserTake => {
                let Some(speaking) = self
                    .practice_state
                    .active_step_mut()
                    .and_then(LessonStep::speaking_mut)
                else {
                    return ControlFlow::Break(Task::none());
                };
                if self.practice_recording.is_some() || speaking.is_playing_user_take {
                    return ControlFlow::Break(Task::none());
                }
                let Some(take) = speaking.last_take.as_ref() else {
                    self.report_warning(
                        "No Recorded Take Yet",
                        "Press R to record your take first, then press T to play it back.",
                        None,
                    );
                    return ControlFlow::Break(Task::none());
                };
                let audio = take.playable_audio().clone();
                if audio.samples.is_empty() {
                    self.report_warning(
                        "Empty Recording",
                        "The recorded take had no audio to play back.",
                        Some("Check your microphone input level in Settings and try again.".to_string()),
                    );
                    return ControlFlow::Break(Task::none());
                }
                speaking.is_playing_user_take = true;
                let speed = self.settings.playback_speed;
                return ControlFlow::Break(Task::perform(
                    run_blocking(move || playback::play_decoded_audio(audio, speed)),
                    Message::PracticeUserTakePlaybackFinished,
                ));
            }
            Message::PracticePlayAbComparison => {
                let Some(speaking) = self
                    .practice_state
                    .active_step_mut()
                    .and_then(LessonStep::speaking_mut)
                else {
                    return ControlFlow::Break(Task::none());
                };
                if self.practice_recording.is_some() || speaking.ab_playback_active {
                    return ControlFlow::Break(Task::none());
                }
                let (Some(native), Some(take)) =
                    (speaking.reference_audio.clone(), speaking.last_take.as_ref())
                else {
                    return ControlFlow::Break(Task::none());
                };
                let user_audio = take.playable_audio().clone();
                if user_audio.samples.is_empty() {
                    return ControlFlow::Break(Task::none());
                }
                speaking.ab_playback_active = true;
                let speed = self.settings.playback_speed;
                return ControlFlow::Break(Task::perform(
                    run_blocking(move || playback::play_ab_comparison(native, user_audio, speed)),
                    Message::AbPlaybackFinished,
                ));
            }
            Message::PracticeSetPitchContourTimingMode(mode) => {
                self.practice_state.pitch_contour_timing_mode = mode;
            }
            Message::PracticeUserTakePlaybackFinished(result) => {
                if let Some(speaking) = self
                    .practice_state
                    .active_step_mut()
                    .and_then(LessonStep::speaking_mut)
                {
                    speaking.is_playing_user_take = false;
                }
                if let Err(err_msg) = result {
                    self.report_error_message(
                        "Take Playback Failed",
                        err_msg,
                        Some("Verify your audio output device is connected.".to_string()),
                    );
                }
            }
            Message::AbPlaybackFinished(res) => {
                if let Some(speaking) = self
                    .practice_state
                    .active_step_mut()
                    .and_then(LessonStep::speaking_mut)
                {
                    speaking.ab_playback_active = false;
                }
                if let Err(err_msg) = res {
                    self.report_error_message("Comparison Playback Failed", err_msg, None);
                }
            }
            Message::PracticeKeyShortcut(action) => {
                return ControlFlow::Break(self.handle_practice_shortcut(action));
            }
            Message::PracticeSessionTick => {
                let today = Local::now().date_naive();
                self.reconcile_local_date_rollover(today);
                if self.practice_state.is_active_lesson() {
                    self.practice_state.session_elapsed_ms =
                        self.practice_state.session_elapsed_ms.saturating_add(1000);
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
        if let Some(step) = self.practice_state.active_step_mut() {
            step.set_is_playing_reference(false);
            if let Some(speaking) = step.speaking_mut() {
                speaking.cancel_countdown();
                speaking.is_playing_user_take = false;
                speaking.ab_playback_active = false;
            }
        }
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

    fn handle_start_focused_practice(&mut self, kind: FocusedPracticeKind) -> Task<Message> {
        if self.deck_workspace.active_deck.is_none() && self.loaded_cards.is_empty() {
            self.report_warning(
                "No Anki Deck Connected",
                "Connect an Anki deck before starting Focused Practice.",
                Some("Click Open Deck Setup to choose your deck.".to_string()),
            );
            return Task::none();
        }
        self.stop_practice_audio_and_countdown();

        let active_cards: Vec<AnkiCard> = self
            .active_practice_cards()
            .into_iter()
            .cloned()
            .collect();
        if active_cards.is_empty() {
            self.report_warning(
                "No Active Cards Available",
                "All cards in this deck are skipped or none are loaded yet.",
                None,
            );
            return Task::none();
        }

        let deck_name = self
            .active_or_selected_deck_name()
            .unwrap_or_default()
            .to_string();
        let corpus = if let Ok(db_path) = self.resolve_db_path()
            && let Ok(mut db) = KotodamaDb::open(&db_path)
        {
            let mut loaded = db.load_byor_corpus(&deck_name).unwrap_or_default();
            if loaded.is_empty() {
                let _ = db.index_byor_corpus_for_deck(&deck_name, &active_cards);
                loaded = db.load_byor_corpus(&deck_name).unwrap_or_default();
            }
            let active_ids: HashSet<i64> = active_cards.iter().map(|c| c.card_id).collect();
            loaded
                .into_iter()
                .filter(|e| active_ids.contains(&e.card_id))
                .collect()
        } else {
            build_corpus_for_cards(&active_cards, active_cards.len())
        };

        let weakest_kana = if kind == FocusedPracticeKind::WeakestKana
            && let Ok(db_path) = self.resolve_db_path()
            && let Ok(db) = KotodamaDb::open(&db_path)
            && let Ok(stats) = db.list_all_kana_stats()
        {
            scoring_practice::weakest_kana_from_stats(&stats, 5)
        } else {
            Vec::new()
        };

        let plan = kotodama_core::learn::generate_focused_practice_lesson(
            Local::now().date_naive(),
            kind,
            &self.skill_profile,
            &corpus,
            &active_cards,
            &weakest_kana,
        );
        if plan.blocks.is_empty() {
            self.report_warning(
                "No Matching Recordings",
                "Your active deck didn't have matching recordings for that drill yet.",
                None,
            );
            return Task::none();
        }

        self.practice_state
            .begin_focused_practice(&plan, self.settings.blind_mode);
        self.launch_reference_decode_task()
    }

    pub(super) fn launch_reference_decode_task(&mut self) -> Task<Message> {
        let Some(item) = self.practice_state.current_lesson_item().cloned() else {
            return Task::none();
        };
        let card = item.card;
        let generation = self.practice_state.card_generation;
        let clip = self.practice_state.target_clip();
        let media_dir = self.resolve_active_media_dir();
        let db_path = self.resolve_db_path_opt();
        let scorer = self.phoneme_scorer.clone();
        let audio_slice_ms = item.audio_slice_ms;
        let phrase_slice = item.phrase_slice;
        let path_result = self.resolve_practice_card_audio_path(&card, clip);

        match path_result {
            Ok(audio_path) => {
                if let Some(step) = self.practice_state.active_step_mut() {
                    step.set_is_decoding_reference(true);
                }
                Task::perform(
                    run_blocking(move || {
                        decode_reference_with_contour_and_verify(
                            &audio_path,
                            card,
                            clip,
                            media_dir,
                            db_path,
                            scorer,
                            audio_slice_ms,
                            phrase_slice,
                        )
                    }),
                    move |result| Message::PracticeReferenceDecoded { generation, result },
                )
            }
            Err(err) => {
                if let Some(step) = self.practice_state.active_step_mut() {
                    step.set_reference_error(format!("{err:#}"));
                }
                Task::none()
            }
        }
    }

    fn handle_practice_play_reference(&mut self) -> Task<Message> {
        let Some(item) = self.practice_state.current_lesson_item().cloned() else {
            return Task::none();
        };
        let card = item.card;
        let generation = self.practice_state.card_generation;
        let speed = self.settings.playback_speed;
        let clip = self.practice_state.target_clip();

        if let Some(decoded) = self
            .practice_state
            .active_step()
            .and_then(LessonStep::reference_audio)
            .cloned()
        {
            if let Some(step) = self.practice_state.active_step_mut() {
                step.set_is_playing_reference(true);
            }
            return Task::perform(
                run_blocking(move || playback::play_decoded_audio(decoded, speed)),
                move |result| Message::PracticeReferencePlaybackFinished { generation, result },
            );
        }

        let audio_slice_ms = (clip == PracticeTargetClip::Sentence)
            .then_some(item.audio_slice_ms)
            .flatten();
        let path_result = self.resolve_practice_card_audio_path(&card, clip);
        match path_result {
            Ok(audio_path) => {
                if let Some(step) = self.practice_state.active_step_mut() {
                    step.set_is_playing_reference(true);
                }
                Task::perform(
                    run_blocking(move || {
                        if let Some((start_ms, end_ms)) = audio_slice_ms {
                            let full = playback::decode_audio_file(&audio_path)?;
                            let sliced = kotodama_core::audio::decode::slice_decoded_audio_ms(
                                &full, start_ms, end_ms,
                            );
                            playback::play_decoded_audio(sliced, speed)
                        } else {
                            playback::play_audio_file_at_speed(&audio_path, speed)
                        }
                    }),
                    move |result| Message::PracticeReferencePlaybackFinished { generation, result },
                )
            }
            Err(err) => {
                if let Some(speaking) = self
                    .practice_state
                    .active_step_mut()
                    .and_then(LessonStep::speaking_mut)
                {
                    speaking.awaiting_shadow_countdown = false;
                }
                self.report_error(
                    "Audio Unavailable",
                    &err,
                    Some("Check your media folder in Settings → Manage / Re-import Deck.".to_string()),
                );
                Task::none()
            }
        }
    }

    pub(super) fn start_practice_recording(&mut self) {
        if !self.practice_state.is_speaking_step() || self.practice_recording.is_some() {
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
        if !self.practice_state.is_speaking_step() {
            drop(session);
            return Task::none();
        }
        match session.finish() {
            Ok(take) => {
                self.practice_state.take_generation =
                    self.practice_state.take_generation.saturating_add(1);
                let take_generation = self.practice_state.take_generation;

                let speech_detected = take.speech_detected;
                let scored_audio = take.playable_audio().clone();
                let target_clip;
                let ref_audio;
                let ref_realization;
                let duration_ms;

                if let Some(speaking) = self
                    .practice_state
                    .active_step_mut()
                    .and_then(LessonStep::speaking_mut)
                {
                    speaking.text_revealed = true;
                    target_clip = speaking.target_clip;
                    ref_audio = speaking.reference_audio.clone();
                    ref_realization = speaking
                        .reference_verification
                        .as_ref()
                        .and_then(|v| v.reference_realization.clone());
                    duration_ms = speaking
                        .item_started_at
                        .elapsed()
                        .as_millis()
                        .max(1) as u64;
                    speaking.last_take = Some(take);
                } else {
                    return Task::none();
                }

                if !speech_detected || scored_audio.samples.is_empty() {
                    self.report_warning(
                        "Couldn't Hear Speech",
                        "Couldn't hear speech — try speaking a little louder.",
                        Some("You can also adjust microphone sensitivity in Settings.".to_string()),
                    );
                    return Task::none();
                }

                let Some(card) = self.practice_state.current_card().cloned() else {
                    return Task::none();
                };

                let ready_cache_dir = match &self.phoneme_model_status {
                    PhonemeModelStatus::Ready { cache_dir, .. } => Some(cache_dir.clone()),
                    _ => None,
                };
                let has_scorer = self.phoneme_scorer.is_some() || ready_cache_dir.is_some();
                let mode = if has_scorer {
                    PracticeMode::CombinedShadowing
                } else {
                    PracticeMode::PitchAccent
                };

                let thresholds = self.settings.score_thresholds.clone();
                let ref_path = self.resolve_practice_card_audio_path(&card, target_clip).ok();
                let scorer_arc = self.phoneme_scorer.clone();

                if let Some(speaking) = self
                    .practice_state
                    .active_step_mut()
                    .and_then(LessonStep::speaking_mut)
                {
                    speaking.is_scoring = true;
                }

                Task::perform(
                    run_blocking(move || {
                        let fallback_scorer = if scorer_arc.is_none() {
                            ready_cache_dir.and_then(|dir| {
                                OrtPhonemeCtcBackend::load_from_dir(&dir)
                                    .ok()
                                    .map(PhonemeCtcMoraScorer::new)
                            })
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

        let Some(step) = self.practice_state.active_step() else {
            return Task::none();
        };

        match step {
            LessonStep::Teaching(_) => match action {
                PracticeShortcutAction::PlayReference => {
                    self.update(Message::PracticePlayReference)
                }
                PracticeShortcutAction::ContinueStep => self.update(Message::AdvanceLessonItem),
                _ => Task::none(),
            },
            LessonStep::ListeningQuiz(quiz) => match action {
                PracticeShortcutAction::PlayReference => {
                    self.update(Message::PracticePlayReference)
                }
                PracticeShortcutAction::SelectChoice(idx) => {
                    self.update(Message::AnswerPerceptionOption(idx))
                }
                PracticeShortcutAction::ContinueStep if quiz.selected_option.is_some() => {
                    self.update(Message::AdvanceLessonItem)
                }
                _ => Task::none(),
            },
            LessonStep::SpeakingWarmup(_) | LessonStep::SpeakingDrill(_) => match action {
                PracticeShortcutAction::PlayReference => {
                    self.update(Message::PracticePlayReference)
                }
                PracticeShortcutAction::ToggleRecord => {
                    self.update(Message::PracticeToggleRecording)
                }
                PracticeShortcutAction::PlayUserTake => self.update(Message::PracticePlayUserTake),
                PracticeShortcutAction::ContinueStep => self.update(Message::AdvanceLessonItem),
                PracticeShortcutAction::CancelActive => {
                    if let Some(session) = self.practice_recording.take() {
                        drop(session);
                        self.practice_mic_level = MicLevelSnapshot::default();
                    }
                    if let Some(speaking) = self
                        .practice_state
                        .active_step_mut()
                        .and_then(LessonStep::speaking_mut)
                    {
                        speaking.cancel_countdown();
                    }
                    Task::none()
                }
                _ => Task::none(),
            },
            LessonStep::LessonComplete(_) => Task::none(),
        }
    }

    /// Loads the Learner Skill Profile, indexes the deck corpus if needed, and generates Today's Lesson.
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
        let active_cards: Vec<AnkiCard> = self
            .active_practice_cards()
            .into_iter()
            .cloned()
            .collect();
        let workspace_excluded = self.deck_workspace.excluded_card_ids.clone();
        let today = Local::now().date_naive();

        Task::perform(
            run_blocking(move || {
                let mut db = KotodamaDb::open(&db_path)?;
                let profile = db.load_skill_profile()?;
                let Some(deck_name) = deck_name else {
                    return Ok((profile, None));
                };
                let cards = if active_cards.is_empty() {
                    let loaded = db.load_imported_cards(&deck_name)?;
                    let excluded = workspace_excluded.get(&deck_name);
                    loaded
                        .into_iter()
                        .filter(|c| !excluded.is_some_and(|set| set.contains(&c.card_id)))
                        .collect()
                } else {
                    active_cards
                };
                if cards.is_empty() {
                    return Ok((profile, None));
                }
                let mut corpus = db.load_byor_corpus(&deck_name)?;
                if corpus.is_empty() {
                    let _ = db.index_byor_corpus_for_deck(&deck_name, &cards)?;
                    corpus = db.load_byor_corpus(&deck_name)?;
                }
                let active_ids: HashSet<i64> = cards.iter().map(|c| c.card_id).collect();
                corpus.retain(|e| active_ids.contains(&e.card_id));
                let plan = kotodama_core::learn::generate_daily_lesson(
                    today, &profile, &corpus, &cards,
                );
                Ok((profile, Some(plan)))
            }),
            Message::DailyLessonLoaded,
        )
    }
}

fn build_corpus_for_cards(cards: &[AnkiCard], limit: usize) -> Vec<ByorCorpusEntry> {
    let mut corpus = Vec::new();
    for card in cards.iter().take(limit) {
        let word_utt = card_targets::resolve_canonical_card_target(card, PracticeTargetClip::Word)
            .ok()
            .flatten();
        let sentence_utt = card
            .sentence_audio
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .and_then(|_| {
                card_targets::resolve_canonical_card_target(card, PracticeTargetClip::Sentence)
                    .ok()
                    .flatten()
            });
        if let Some(entry) = ByorCorpusEntry::from_card_and_targets(
            card,
            word_utt.as_ref(),
            sentence_utt.as_ref(),
        ) {
            corpus.push(entry);
        }
    }
    corpus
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

#[allow(clippy::too_many_arguments)]
fn decode_reference_with_contour_and_verify(
    audio_path: &Path,
    mut card: AnkiCard,
    clip: PracticeTargetClip,
    media_dir: Option<PathBuf>,
    db_path: Option<PathBuf>,
    scorer: Option<Arc<PhonemeCtcMoraScorer<OrtPhonemeCtcBackend>>>,
    audio_slice_ms: Option<(f32, f32)>,
    phrase_slice: Option<kotodama_core::models::WordParticlePhrase>,
) -> anyhow::Result<(
    DecodedAudio,
    Option<ReferenceContourPreview>,
    Option<ReferenceVerificationRecord>,
)> {
    let full_decoded = playback::decode_audio_file(audio_path)?;
    let mut slice_bounds = (clip == PracticeTargetClip::Sentence)
        .then_some(audio_slice_ms)
        .flatten();

    if clip == PracticeTargetClip::Sentence
        && slice_bounds.is_none()
        && let Some(phrase) = phrase_slice.as_ref()
        && let Some(mora_range) = phrase.sentence_mora_range
        && let Some(active_scorer) = scorer.as_deref()
        && let Ok(Some(sentence_utt)) =
            card_targets::resolve_canonical_card_target(&card, PracticeTargetClip::Sentence)
        && let Ok(Some(spans)) =
            active_scorer.align_canonical_morae(&sentence_utt, &full_decoded, true)
        && spans.len() == sentence_utt.morae.len()
    {
        slice_bounds = kotodama_core::audio::decode::compute_mora_slice_window_ms(
            &spans,
            mora_range,
            full_decoded.duration_ms() as f32,
            kotodama_core::audio::decode::WORD_PARTICLE_PRE_PAD_MS,
            kotodama_core::audio::decode::WORD_PARTICLE_POST_PAD_MS,
        );
        if slice_bounds.is_some()
            && let Some(path) = db_path.as_deref()
            && let Ok(conn) = KotodamaDb::open(path)
        {
            let _ = conn.update_byor_corpus_acoustics(
                &card.deck_name,
                card.card_id,
                None,
                slice_bounds,
            );
        }
    }

    let decoded = match slice_bounds {
        Some((start_ms, end_ms)) => {
            kotodama_core::audio::decode::slice_decoded_audio_ms(&full_decoded, start_ms, end_ms)
        }
        None => full_decoded.clone(),
    };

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
                Some(&full_decoded),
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

pub(crate) fn evaluate_practice_take(
    input: PracticeEvaluationInput<'_>,
) -> anyhow::Result<PracticeEvaluationResult> {
    let now = chrono::Utc::now();
    let reference = match input.reference_audio {
        Some(audio) => Some(audio),
        None => match input.reference_path {
            Some(path) if path.is_file() => Some(playback::decode_audio_file(&path)?),
            _ => None,
        },
    };

    let resolution = card_targets::resolve_card_mora_target(input.card, input.target_clip);
    let mut ref_alignment = match (&resolution, input.mora_scorer, reference.as_ref()) {
        (
            MoraTargetResolution::Ready {
                kana,
                is_sentence,
                canonical,
            },
            Some(scorer),
            Some(ref_buf),
        ) => {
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
                    "Reference sentence audio is unavailable for '{}'; check your deck media folder.",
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
                    "Japanese speech model is not ready yet. Download it in Settings or wait for the download to finish."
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
                    "Reference audio is unavailable for '{}'; check your deck media folder.",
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
                        MoraTargetResolution::Ready {
                            kana,
                            is_sentence,
                            canonical,
                        } => {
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
