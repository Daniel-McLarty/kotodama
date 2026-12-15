// SPDX-License-Identifier: MPL-2.0

use std::collections::BTreeMap;
use std::time::Instant;

use kotodama_core::models::{
    AnkiCard, DailyLessonPlan, DecodedAudio, LessonBlock, LessonBlockKind, LessonGradingState,
    LessonItem, MoraTargetResolution, PracticeEvaluationResult, PracticeTargetClip,
    ReferenceContourPreview, ReferenceVerificationRecord, ShadowingCountdownState, RecordedTake,
};
use kotodama_core::scoring::card_targets::resolve_card_mora_target;
use kotodama_core::scoring::mora::segment_kana_into_morae;

use super::contour::PitchContourTimingMode;

pub(crate) const COUNTDOWN_TOTAL_BEATS: u8 = 3;
pub(crate) const COUNTDOWN_BEAT_MS: u64 = 500;

/// High-level screen phase within the Practice tab.
#[derive(Debug, Clone)]
pub enum PracticePhase {
    /// Today's Lesson overview, 3-stage Learning Path, and Focused Practice launcher.
    Lobby,
    /// Active lesson or completion summary governed by [`LessonStep`].
    InLesson(Box<LessonStep>),
}

/// Strict state machine for an active lesson — mic capture and VAD exist only in Speaking variants.
#[derive(Debug, Clone)]
pub enum LessonStep {
    /// Ungraded Lesson Guide step showing pitch diagram, pattern name, listening tip, and audio.
    Teaching(TeachingStepState),
    /// Graded multiple-choice pitch-shape listening discrimination step (`1`–`4`).
    ListeningQuiz(ListeningQuizStepState),
    /// Ungraded calibration take before graded speaking drills.
    SpeakingWarmup(SpeakingStepState),
    /// Graded word pronunciation or sentence shadowing step with full contour/mora feedback.
    SpeakingDrill(SpeakingStepState),
    /// Dedicated end-of-lesson summary screen.
    LessonComplete(LessonCompleteSummary),
}

impl LessonStep {
    /// Returns `true` when microphone recording, VAD auto-stop, and `R` hotkeys are permitted.
    pub fn is_speaking(&self) -> bool {
        matches!(self, Self::SpeakingWarmup(_) | Self::SpeakingDrill(_))
    }

    /// Returns `true` when the lesson has reached [`LessonStep::LessonComplete`].
    pub fn is_complete(&self) -> bool {
        matches!(self, Self::LessonComplete(_))
    }

    /// Returns shared speaking-step state when in `SpeakingWarmup` or `SpeakingDrill`.
    pub fn speaking(&self) -> Option<&SpeakingStepState> {
        match self {
            Self::SpeakingWarmup(s) | Self::SpeakingDrill(s) => Some(s),
            Self::Teaching(_) | Self::ListeningQuiz(_) | Self::LessonComplete(_) => None,
        }
    }

    /// Returns mutable speaking-step state when in `SpeakingWarmup` or `SpeakingDrill`.
    pub fn speaking_mut(&mut self) -> Option<&mut SpeakingStepState> {
        match self {
            Self::SpeakingWarmup(s) | Self::SpeakingDrill(s) => Some(s),
            Self::Teaching(_) | Self::ListeningQuiz(_) | Self::LessonComplete(_) => None,
        }
    }

    /// Returns decoded reference audio for the active step, if already loaded.
    pub fn reference_audio(&self) -> Option<&DecodedAudio> {
        match self {
            Self::Teaching(s) => s.reference_audio.as_ref(),
            Self::ListeningQuiz(s) => s.reference_audio.as_ref(),
            Self::SpeakingWarmup(s) | Self::SpeakingDrill(s) => s.reference_audio.as_ref(),
            Self::LessonComplete(_) => None,
        }
    }

    /// Returns `true` when reference audio is currently playing for the active step.
    pub fn is_playing_reference(&self) -> bool {
        match self {
            Self::Teaching(s) => s.is_playing_reference,
            Self::ListeningQuiz(s) => s.is_playing_reference,
            Self::SpeakingWarmup(s) | Self::SpeakingDrill(s) => s.is_playing_reference,
            Self::LessonComplete(_) => false,
        }
    }

    /// Updates reference playback state on the active step.
    pub fn set_is_playing_reference(&mut self, playing: bool) {
        match self {
            Self::Teaching(s) => s.is_playing_reference = playing,
            Self::ListeningQuiz(s) => s.is_playing_reference = playing,
            Self::SpeakingWarmup(s) | Self::SpeakingDrill(s) => s.is_playing_reference = playing,
            Self::LessonComplete(_) => {}
        }
    }

    /// Marks whether reference audio decoding is in flight for the active step.
    pub fn set_is_decoding_reference(&mut self, decoding: bool) {
        match self {
            Self::Teaching(s) => {
                s.is_decoding_reference = decoding;
                if decoding {
                    s.reference_audio_error = None;
                }
            }
            Self::ListeningQuiz(s) => {
                s.is_decoding_reference = decoding;
                if decoding {
                    s.reference_audio_error = None;
                }
            }
            Self::SpeakingWarmup(s) | Self::SpeakingDrill(s) => {
                s.is_decoding_reference = decoding;
                if decoding {
                    s.reference_audio_error = None;
                }
            }
            Self::LessonComplete(_) => {}
        }
    }

    /// Stores decoded reference audio, pitch contour, and verification record for the active step.
    pub fn set_reference_decoded(
        &mut self,
        decoded: DecodedAudio,
        contour: Option<ReferenceContourPreview>,
        verification: Option<ReferenceVerificationRecord>,
    ) {
        match self {
            Self::Teaching(s) => {
                s.is_decoding_reference = false;
                s.reference_audio = Some(decoded);
                s.reference_audio_error = None;
            }
            Self::ListeningQuiz(s) => {
                s.is_decoding_reference = false;
                s.reference_audio = Some(decoded);
                s.reference_audio_error = None;
            }
            Self::SpeakingWarmup(s) | Self::SpeakingDrill(s) => {
                s.is_decoding_reference = false;
                s.reference_audio = Some(decoded);
                s.reference_contour = contour;
                s.reference_verification = verification;
                s.reference_audio_error = None;
            }
            Self::LessonComplete(_) => {}
        }
    }

    /// Records a non-fatal reference audio decode error on the active step.
    pub fn set_reference_error(&mut self, err: String) {
        match self {
            Self::Teaching(s) => {
                s.is_decoding_reference = false;
                s.reference_audio_error = Some(err);
            }
            Self::ListeningQuiz(s) => {
                s.is_decoding_reference = false;
                s.reference_audio_error = Some(err);
            }
            Self::SpeakingWarmup(s) | Self::SpeakingDrill(s) => {
                s.is_decoding_reference = false;
                s.reference_audio_error = Some(err);
            }
            Self::LessonComplete(_) => {}
        }
    }
}

/// State for an ungraded Lesson Guide step (no mic/VAD fields).
#[derive(Debug, Clone, Default)]
pub struct TeachingStepState {
    pub reference_audio: Option<DecodedAudio>,
    pub is_decoding_reference: bool,
    pub reference_audio_error: Option<String>,
    pub is_playing_reference: bool,
}

/// State for a graded multiple-choice Listening Practice step (no mic/VAD fields).
#[derive(Debug, Clone, Default)]
pub struct ListeningQuizStepState {
    pub selected_option: Option<usize>,
    pub reference_audio: Option<DecodedAudio>,
    pub is_decoding_reference: bool,
    pub reference_audio_error: Option<String>,
    pub is_playing_reference: bool,
}

/// State for Speaking Warmup and Speaking Drill steps (mic, contours, mora clarity, A/B playback).
#[derive(Debug, Clone)]
pub struct SpeakingStepState {
    pub target_clip: PracticeTargetClip,
    pub is_sentence_shadowing: bool,
    pub graded_recorded: bool,
    pub text_revealed: bool,
    pub selected_mora_index: Option<usize>,
    pub awaiting_shadow_countdown: bool,
    pub countdown: Option<ShadowingCountdownState>,
    pub countdown_started_at: Option<Instant>,
    pub reference_audio: Option<DecodedAudio>,
    pub reference_contour: Option<ReferenceContourPreview>,
    pub reference_verification: Option<ReferenceVerificationRecord>,
    pub is_decoding_reference: bool,
    pub reference_audio_error: Option<String>,
    pub is_playing_reference: bool,
    pub is_playing_user_take: bool,
    pub is_scoring: bool,
    pub ab_playback_active: bool,
    pub last_take: Option<RecordedTake>,
    pub last_evaluation: Option<PracticeEvaluationResult>,
    pub item_started_at: Instant,
}

impl SpeakingStepState {
    pub(crate) fn from_item(item: &LessonItem, block_kind: LessonBlockKind, blind_mode: bool) -> Self {
        let clip = item.target_clip;
        let selected_mora_index = match resolve_card_mora_target(&item.card, clip) {
            MoraTargetResolution::Ready { kana, .. }
                if !segment_kana_into_morae(&kana).is_empty() =>
            {
                Some(0)
            }
            _ => None,
        };
        Self {
            target_clip: clip,
            is_sentence_shadowing: block_kind == LessonBlockKind::SentenceShadowing,
            graded_recorded: false,
            text_revealed: !blind_mode,
            selected_mora_index,
            awaiting_shadow_countdown: false,
            countdown: None,
            countdown_started_at: None,
            reference_audio: None,
            reference_contour: None,
            reference_verification: None,
            is_decoding_reference: false,
            reference_audio_error: None,
            is_playing_reference: false,
            is_playing_user_take: false,
            is_scoring: false,
            ab_playback_active: false,
            last_take: None,
            last_evaluation: None,
            item_started_at: Instant::now(),
        }
    }

    /// Switches target clip (`Word` vs `Sentence`) and clears stale buffers and takes.
    pub fn switch_target_clip(&mut self, card: Option<&AnkiCard>, clip: PracticeTargetClip) {
        self.target_clip = clip;
        self.selected_mora_index = card.and_then(|c| match resolve_card_mora_target(c, clip) {
            MoraTargetResolution::Ready { kana, .. }
                if !segment_kana_into_morae(&kana).is_empty() =>
            {
                Some(0)
            }
            _ => None,
        });
        self.cancel_countdown();
        self.reference_audio = None;
        self.reference_contour = None;
        self.reference_verification = None;
        self.is_decoding_reference = false;
        self.reference_audio_error = None;
        self.is_playing_reference = false;
        self.is_playing_user_take = false;
        self.is_scoring = false;
        self.ab_playback_active = false;
        self.last_take = None;
        self.last_evaluation = None;
    }

    /// Starts the 3-2-1 Sentence Shadowing pre-recording countdown.
    pub fn start_countdown(&mut self, now: Instant) {
        self.awaiting_shadow_countdown = false;
        self.countdown_started_at = Some(now);
        self.countdown = ShadowingCountdownState::from_elapsed_ms(
            0,
            COUNTDOWN_TOTAL_BEATS,
            COUNTDOWN_BEAT_MS,
        );
    }

    /// Cancels any pending or active Sentence Shadowing countdown.
    pub fn cancel_countdown(&mut self) {
        self.awaiting_shadow_countdown = false;
        self.countdown = None;
        self.countdown_started_at = None;
    }

    /// Advances the active countdown against `now`, returning `true` when it finishes.
    pub fn advance_countdown(&mut self, now: Instant) -> bool {
        if self.countdown.is_none() {
            return false;
        }
        let Some(started_at) = self.countdown_started_at else {
            self.countdown = None;
            return false;
        };
        let elapsed_ms = now.saturating_duration_since(started_at).as_millis() as u64;
        match ShadowingCountdownState::from_elapsed_ms(
            elapsed_ms,
            COUNTDOWN_TOTAL_BEATS,
            COUNTDOWN_BEAT_MS,
        ) {
            Some(next) => {
                self.countdown = Some(next);
                false
            }
            None => {
                self.countdown = None;
                self.countdown_started_at = None;
                true
            }
        }
    }
}

/// Summary metrics displayed on [`LessonStep::LessonComplete`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LessonCompleteSummary {
    pub lesson_title: String,
    pub is_placement_check: bool,
    pub placement_passed: bool,
    pub placement_correct: usize,
    pub placement_total: usize,
    pub items_completed: u32,
    pub duration_ms: u64,
    pub listening_correct: u32,
    pub listening_total: u32,
    pub speaking_score_avg: Option<f32>,
    pub mora_accuracy_avg: Option<f32>,
    pub pitch_error_avg: Option<f32>,
    pub pattern_accuracy: BTreeMap<String, (u32, u32)>,
}

/// Accumulates per-item results across blocks in the active lesson.
#[derive(Debug, Clone, Default)]
pub struct LessonResultTracker {
    pub items_completed: u32,
    pub listening_correct: u32,
    pub listening_total: u32,
    speaking_score_sum: f64,
    speaking_score_count: u32,
    mora_sum: f64,
    mora_count: u32,
    pitch_err_sum: f64,
    pitch_err_count: u32,
    pattern_accuracy: BTreeMap<String, (u32, u32)>,
}

impl LessonResultTracker {
    pub fn record_teaching(&mut self) {
        self.items_completed = self.items_completed.saturating_add(1);
    }

    pub fn record_listening(&mut self, pattern_label: &str, correct: bool) {
        self.items_completed = self.items_completed.saturating_add(1);
        self.listening_total = self.listening_total.saturating_add(1);
        if correct {
            self.listening_correct = self.listening_correct.saturating_add(1);
        }
        let entry = self
            .pattern_accuracy
            .entry(pattern_label.to_string())
            .or_insert((0, 0));
        if correct {
            entry.0 = entry.0.saturating_add(1);
        }
        entry.1 = entry.1.saturating_add(1);
    }

    pub fn record_speaking(
        &mut self,
        skill_label: &str,
        eval: &PracticeEvaluationResult,
        is_graded: bool,
    ) {
        if !is_graded {
            return;
        }
        self.items_completed = self.items_completed.saturating_add(1);
        let score = eval.breakdown.combined_score_percent;
        self.speaking_score_sum += f64::from(score);
        self.speaking_score_count = self.speaking_score_count.saturating_add(1);

        if let Some(mora) = eval.breakdown.mora_accuracy_percent {
            self.mora_sum += f64::from(mora);
            self.mora_count = self.mora_count.saturating_add(1);
        }
        if let Some(pitch_err) = eval.breakdown.pitch_error_percent {
            self.pitch_err_sum += f64::from(pitch_err);
            self.pitch_err_count = self.pitch_err_count.saturating_add(1);
        }

        let entry = self
            .pattern_accuracy
            .entry(skill_label.to_string())
            .or_insert((0, 0));
        if score >= 70.0 {
            entry.0 = entry.0.saturating_add(1);
        }
        entry.1 = entry.1.saturating_add(1);
    }

    pub fn into_summary(
        self,
        lesson_title: String,
        duration_ms: u64,
        is_placement_check: bool,
        placement_correct: usize,
        placement_total: usize,
    ) -> LessonCompleteSummary {
        LessonCompleteSummary {
            lesson_title,
            is_placement_check,
            placement_passed: is_placement_check && placement_correct >= 3,
            placement_correct,
            placement_total,
            items_completed: self.items_completed,
            duration_ms,
            listening_correct: self.listening_correct,
            listening_total: self.listening_total,
            speaking_score_avg: (self.speaking_score_count > 0)
                .then(|| (self.speaking_score_sum / f64::from(self.speaking_score_count)) as f32),
            mora_accuracy_avg: (self.mora_count > 0)
                .then(|| (self.mora_sum / f64::from(self.mora_count)) as f32),
            pitch_error_avg: (self.pitch_err_count > 0)
                .then(|| (self.pitch_err_sum / f64::from(self.pitch_err_count)) as f32),
            pattern_accuracy: self.pattern_accuracy,
        }
    }
}

/// Mutable state backing Kotodama's active Practice session and strict [`LessonStep`] flow.
#[derive(Debug, Clone)]
pub struct PracticeState {
    pub phase: PracticePhase,
    pub lesson_title: String,
    pub lesson_blocks: Vec<LessonBlock>,
    pub lesson_block_index: usize,
    pub lesson_item_index: usize,
    pub is_placement_check: bool,
    pub is_focused_practice: bool,
    pub placement_correct_count: usize,
    pub shadow_auto_record: bool,
    pub pitch_contour_timing_mode: PitchContourTimingMode,
    pub card_generation: u64,
    pub take_generation: u64,
    pub session_elapsed_ms: u64,
    pub flushed_session_minutes: u32,
    pub tracker: LessonResultTracker,
}

impl Default for PracticeState {
    fn default() -> Self {
        Self {
            phase: PracticePhase::Lobby,
            lesson_title: String::new(),
            lesson_blocks: Vec::new(),
            lesson_block_index: 0,
            lesson_item_index: 0,
            is_placement_check: false,
            is_focused_practice: false,
            placement_correct_count: 0,
            shadow_auto_record: true,
            pitch_contour_timing_mode: PitchContourTimingMode::ActualTiming,
            card_generation: 0,
            take_generation: 0,
            session_elapsed_ms: 0,
            flushed_session_minutes: 0,
            tracker: LessonResultTracker::default(),
        }
    }
}

impl PracticeState {
    /// Returns the active [`LessonStep`] when in `PracticePhase::InLesson`.
    pub fn active_step(&self) -> Option<&LessonStep> {
        match &self.phase {
            PracticePhase::InLesson(step) => Some(step.as_ref()),
            PracticePhase::Lobby => None,
        }
    }

    /// Returns a mutable reference to the active [`LessonStep`].
    pub fn active_step_mut(&mut self) -> Option<&mut LessonStep> {
        match &mut self.phase {
            PracticePhase::InLesson(step) => Some(step.as_mut()),
            PracticePhase::Lobby => None,
        }
    }

    /// Returns `true` when the active lesson step permits microphone capture and VAD.
    pub fn is_speaking_step(&self) -> bool {
        self.active_step().is_some_and(LessonStep::is_speaking)
    }

    /// Returns `true` when an in-progress lesson step (not complete) is active.
    pub fn is_active_lesson(&self) -> bool {
        self.active_step()
            .is_some_and(|step| !step.is_complete())
    }

    /// Returns `true` when a Sentence Shadowing countdown is active in a speaking step.
    pub fn has_active_countdown(&self) -> bool {
        self.active_step()
            .and_then(LessonStep::speaking)
            .is_some_and(|s| s.countdown.is_some())
    }

    /// Returns the active [`LessonBlock`] when running a lesson.
    pub fn current_lesson_block(&self) -> Option<&LessonBlock> {
        self.lesson_blocks.get(self.lesson_block_index)
    }

    /// Returns the active [`LessonItem`] when running a lesson.
    pub fn current_lesson_item(&self) -> Option<&LessonItem> {
        self.current_lesson_block()
            .and_then(|block| block.items.get(self.lesson_item_index))
    }

    /// Returns the currently active [`AnkiCard`], if inside an uncompleted lesson item.
    pub fn current_card(&self) -> Option<&AnkiCard> {
        if self.active_step().is_some_and(LessonStep::is_complete) {
            return None;
        }
        self.current_lesson_item().map(|item| &item.card)
    }

    /// Returns the active clip target (`Word` or `Sentence`) for the current step.
    pub fn target_clip(&self) -> PracticeTargetClip {
        if let Some(speaking) = self.active_step().and_then(LessonStep::speaking) {
            return speaking.target_clip;
        }
        self.current_lesson_item()
            .map_or(PracticeTargetClip::Word, |item| item.target_clip)
    }

    /// Initializes Today's Daily Lesson session.
    pub fn begin_daily_lesson(&mut self, plan: &DailyLessonPlan, blind_mode: bool) {
        self.start_plan(
            format!("Today's Lesson · {}", plan.focus_label),
            plan,
            false,
            false,
            blind_mode,
        );
    }

    /// Initializes an on-demand Focused Practice drill session.
    pub fn begin_focused_practice(&mut self, plan: &DailyLessonPlan, blind_mode: bool) {
        self.start_plan(
            format!("Focused Practice · {}", plan.focus_label),
            plan,
            false,
            true,
            blind_mode,
        );
    }

    /// Initializes the 4-item Placement Check.
    pub fn begin_placement_check(&mut self, items: Vec<LessonItem>) {
        let blocks = if items.is_empty() {
            Vec::new()
        } else {
            vec![LessonBlock {
                kind: LessonBlockKind::PerceptionDrill,
                title: "Placement Check".to_string(),
                subtitle: "Score 3/4 or higher to unlock Word Pronunciation right away.".to_string(),
                grading_state: LessonGradingState::Graded,
                micro_lesson_id: None,
                items,
            }]
        };
        let plan = DailyLessonPlan {
            date: chrono::Local::now().date_naive(),
            focus_skill: kotodama_core::models::SkillKey::PerceptionHeibanVsOdakaParticle,
            focus_label: "Placement Check".to_string(),
            perception_unlocked: false,
            sentence_length_ceiling: 8,
            blocks,
        };
        self.start_plan("Placement Check".to_string(), &plan, true, false, false);
    }

    fn start_plan(
        &mut self,
        title: String,
        plan: &DailyLessonPlan,
        is_placement_check: bool,
        is_focused_practice: bool,
        blind_mode: bool,
    ) {
        self.lesson_title = title;
        self.is_placement_check = is_placement_check;
        self.is_focused_practice = is_focused_practice;
        self.placement_correct_count = 0;
        self.lesson_blocks = plan
            .blocks
            .iter()
            .filter(|b| !b.items.is_empty())
            .cloned()
            .collect();
        self.lesson_block_index = 0;
        self.lesson_item_index = 0;
        self.session_elapsed_ms = 0;
        self.flushed_session_minutes = 0;
        self.tracker = LessonResultTracker::default();
        self.enter_current_step(blind_mode);
    }

    fn enter_current_step(&mut self, blind_mode: bool) {
        self.card_generation = self.card_generation.saturating_add(1);
        self.take_generation = self.take_generation.saturating_add(1);

        let Some(block) = self.current_lesson_block().cloned() else {
            self.finish_lesson();
            return;
        };
        let Some(item) = self.current_lesson_item().cloned() else {
            self.finish_lesson();
            return;
        };

        let step = match block.kind {
            LessonBlockKind::TeachingIntro => LessonStep::Teaching(TeachingStepState::default()),
            LessonBlockKind::PerceptionDrill => {
                LessonStep::ListeningQuiz(ListeningQuizStepState::default())
            }
            LessonBlockKind::UngradedWarmup => {
                LessonStep::SpeakingWarmup(SpeakingStepState::from_item(&item, block.kind, blind_mode))
            }
            LessonBlockKind::BlockedProduction | LessonBlockKind::SentenceShadowing => {
                LessonStep::SpeakingDrill(SpeakingStepState::from_item(&item, block.kind, blind_mode))
            }
        };
        self.phase = PracticePhase::InLesson(Box::new(step));
    }

    fn finish_lesson(&mut self) {
        let placement_total = if self.is_placement_check {
            self.lesson_blocks
                .first()
                .map_or(0, |block| block.items.len())
        } else {
            0
        };
        let tracker = std::mem::take(&mut self.tracker);
        let summary = tracker.into_summary(
            self.lesson_title.clone(),
            self.session_elapsed_ms,
            self.is_placement_check,
            self.placement_correct_count,
            placement_total,
        );
        self.phase = PracticePhase::InLesson(Box::new(LessonStep::LessonComplete(summary)));
    }

    /// Advances to the next item or block; returns `false` when transitioning to [`LessonStep::LessonComplete`].
    pub fn advance_lesson_item(&mut self, blind_mode: bool) -> bool {
        if matches!(self.active_step(), Some(LessonStep::Teaching(_))) {
            self.tracker.record_teaching();
        }
        let current_block_len = self
            .current_lesson_block()
            .map_or(0, |b| b.items.len());
        if self.lesson_item_index + 1 < current_block_len {
            self.lesson_item_index += 1;
        } else if self.lesson_block_index + 1 < self.lesson_blocks.len() {
            self.lesson_block_index += 1;
            self.lesson_item_index = 0;
        } else {
            self.finish_lesson();
            return false;
        }

        self.enter_current_step(blind_mode);
        self.is_active_lesson()
    }

    /// Returns today's practiced minutes including unflushed active session time for live display.
    pub fn effective_today_minutes(&self, persisted_minutes: u32) -> u32 {
        let total_whole = (self.session_elapsed_ms / 60_000) as u32;
        let unflushed = total_whole.saturating_sub(self.flushed_session_minutes);
        persisted_minutes.saturating_add(unflushed)
    }

    /// Resets session state back to the Practice Lobby.
    pub fn reset_to_lobby(&mut self) {
        *self = Self {
            shadow_auto_record: self.shadow_auto_record,
            ..Self::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;
    use kotodama_core::models::{
        AudioQualityIssue, LearnerSkillProfile, PerceptionQuestion, PitchPatternKind, SkillKey,
        TeachingPromptInfo,
    };

    use super::*;

    fn sample_card(card_id: i64, sentence_audio: Option<&str>) -> AnkiCard {
        AnkiCard {
            card_id,
            note_id: card_id * 10,
            deck_name: "Core 2k".to_string(),
            word: "桜".to_string(),
            kana: "さくら".to_string(),
            sentence: Some("桜が咲く。".to_string()),
            sentence_kana: Some("さくらがさく。".to_string()),
            word_audio: "sakura.mp3".to_string(),
            word_audio_sha256: None,
            sentence_audio: sentence_audio.map(str::to_string),
            sentence_audio_sha256: None,
            anki_queue: AnkiCard::LEARNED_QUEUE,
            audio_issues: Vec::<AudioQualityIssue>::new(),
            last_pitch_error_percent: None,
            phonetic_profile: None,
        }
    }

    #[test]
    fn lesson_step_enforces_speaking_only_for_warmup_and_drill() {
        let mut state = PracticeState::default();
        let card = sample_card(1, Some("sent.mp3"));
        let plan = DailyLessonPlan {
            date: NaiveDate::from_ymd_opt(2026, 12, 9).expect("valid date"),
            focus_skill: SkillKey::ProductionHeiban,
            focus_label: "Heiban Speaking".to_string(),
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
                        card: card.clone(),
                        target_clip: PracticeTargetClip::Word,
                        target_skill: SkillKey::ProductionHeiban,
                        perception: None,
                        teaching: Some(TeachingPromptInfo {
                            pattern: PitchPatternKind::Heiban,
                            pattern_label: "Heiban · Rises on mora 2 and stays high".to_string(),
                            listening_tip: "Listen for a steady high tone.".to_string(),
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
                    kind: LessonBlockKind::PerceptionDrill,
                    title: "Listening Practice".to_string(),
                    subtitle: "Pick shape".to_string(),
                    grading_state: LessonGradingState::Graded,
                    micro_lesson_id: None,
                    items: vec![LessonItem {
                        card: card.clone(),
                        target_clip: PracticeTargetClip::Word,
                        target_skill: SkillKey::PerceptionFlatIsolated,
                        perception: Some(PerceptionQuestion {
                            card_id: 1,
                            word: "桜".to_string(),
                            kana: "さくら".to_string(),
                            audio_filename: "sakura.mp3".to_string(),
                            is_particle_phrase: false,
                            correct_pattern: PitchPatternKind::Heiban,
                            options: Vec::new(),
                            target_skill: SkillKey::PerceptionFlatIsolated,
                            highlighted_phrase: None,
                            sentence_context: None,
                        }),
                        teaching: None,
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
                        card: card.clone(),
                        target_clip: PracticeTargetClip::Word,
                        target_skill: SkillKey::ProductionHeiban,
                        perception: None,
                        teaching: None,
                        audio_slice_ms: None,
                        phrase_slice: None,
                    }],
                },
                LessonBlock {
                    kind: LessonBlockKind::SentenceShadowing,
                    title: "Sentence Shadowing".to_string(),
                    subtitle: "Shadow".to_string(),
                    grading_state: LessonGradingState::Graded,
                    micro_lesson_id: None,
                    items: vec![LessonItem {
                        card,
                        target_clip: PracticeTargetClip::Sentence,
                        target_skill: SkillKey::RhythmDurationAccuracy,
                        perception: None,
                        teaching: None,
                        audio_slice_ms: None,
                        phrase_slice: None,
                    }],
                },
            ],
        };

        let _profile = LearnerSkillProfile::new();
        state.begin_daily_lesson(&plan, true);
        assert!(matches!(
            state.active_step(),
            Some(LessonStep::Teaching(_))
        ));
        assert!(!state.is_speaking_step());

        assert!(state.advance_lesson_item(true));
        assert!(matches!(
            state.active_step(),
            Some(LessonStep::ListeningQuiz(_))
        ));
        assert!(!state.is_speaking_step());

        assert!(state.advance_lesson_item(true));
        assert!(matches!(
            state.active_step(),
            Some(LessonStep::SpeakingWarmup(_))
        ));
        assert!(state.is_speaking_step());

        assert!(state.advance_lesson_item(true));
        assert!(matches!(
            state.active_step(),
            Some(LessonStep::SpeakingDrill(_))
        ));
        assert!(state.is_speaking_step());
        assert_eq!(state.target_clip(), PracticeTargetClip::Sentence);

        assert!(!state.advance_lesson_item(true));
        assert!(matches!(
            state.active_step(),
            Some(LessonStep::LessonComplete(_))
        ));
        assert!(!state.is_speaking_step());
    }

    #[test]
    fn speaking_step_state_countdown_and_clip_switching_work() {
        let card = sample_card(10, Some("sent.mp3"));
        let item = LessonItem {
            card: card.clone(),
            target_clip: PracticeTargetClip::Word,
            target_skill: SkillKey::ProductionHeiban,
            perception: None,
            teaching: None,
            audio_slice_ms: None,
            phrase_slice: None,
        };
        let mut speaking =
            SpeakingStepState::from_item(&item, LessonBlockKind::BlockedProduction, true);
        assert!(!speaking.text_revealed);
        assert_eq!(speaking.selected_mora_index, Some(0));

        let t0 = Instant::now();
        speaking.start_countdown(t0);
        assert!(!speaking.advance_countdown(t0 + std::time::Duration::from_millis(600)));
        assert_eq!(speaking.countdown.map(|c| c.beats_remaining), Some(2));
        assert!(speaking.advance_countdown(t0 + std::time::Duration::from_millis(1600)));
        assert!(speaking.countdown.is_none());

        speaking.switch_target_clip(Some(&card), PracticeTargetClip::Sentence);
        assert_eq!(speaking.target_clip, PracticeTargetClip::Sentence);
        assert!(speaking.last_take.is_none());
        assert!(speaking.last_evaluation.is_none());
    }
}
