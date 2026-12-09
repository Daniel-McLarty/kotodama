// SPDX-License-Identifier: MPL-2.0

use std::cell::Cell;
use std::collections::BTreeSet;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::time::Instant;

use iced::alignment::Vertical;
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers, key};
use iced::widget::text::Alignment as TextAlignment;
use iced::widget::{
    Column, button, canvas, column, container, progress_bar, row, space, text, toggler,
};
use iced::{Alignment, Color, Element, Length, Pixels, Point, Rectangle, Renderer, Size, Theme, mouse};

use kotodama_core::models::{
    AccentDropDiagnosis, AnkiCard, AppSettings, DailyLessonPlan, DailyStreak, DecodedAudio,
    FsrsCardState, FsrsRating, LearnerSkillProfile, LessonBlock, LessonBlockKind,
    LessonGradingState, LessonItem, MoraChipTone, MoraJudgement, MoraPitchAnalysis,
    MoraTargetResolution, NavTab, PhonemeModelStatus, PitchLevel, PitchTransition, PlaybackSpeed,
    PracticeDeckStatus, PracticeEvaluationResult, PracticeFocus, PracticeMicViewState,
    PracticeMode, PracticeSessionSummary, PracticeShortcutAction, PracticeTargetClip,
    PronunciationHazard, RecordedTake, ReferenceContourPreview, ReferenceVerificationRecord,
    ResolvedTheme, ShadowingCountdownState,
};
use kotodama_core::learn::find_micro_lesson;
use kotodama_core::scoring::card_targets::resolve_card_mora_target;
use kotodama_core::scoring::mora::{mora_equivalence_rule, segment_kana_into_morae};
use crate::ui::theme::{self, ThemeTokens};
use crate::ui::widgets::pitch_shape::{PitchShapeCell, PitchShapeData, pitch_shape_card};
use crate::ui::{Message, MicMeterProgram};

const COUNTDOWN_TOTAL_BEATS: u8 = 3;
const COUNTDOWN_BEAT_MS: u64 = 500;

/// High-level screen phase within the Practice tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PracticePhase {
    /// Mode selection and readiness overview prior to starting a drill session.
    Lobby,
    /// Asynchronous deck/due-queue preparation indicator.
    Loading {
        /// Human-readable loading status text.
        label: String,
    },
    /// Active flashcard pronunciation drill view.
    ActiveCard,
    /// End-of-session summary screen after finishing due cards or hitting the daily goal.
    SessionComplete {
        /// Whether the session paused specifically because the daily goal cap was met.
        cap_reached: bool,
    },
}

/// Mutable state backing Kotodama's active Practice session, audio buffers, and evaluations.
#[derive(Debug, Clone)]
pub struct PracticeState {
    /// Current screen phase inside the Practice tab.
    pub phase: PracticePhase,
    /// Ordered card queue for the active session.
    pub queue: Vec<AnkiCard>,
    /// Index of the active card inside `queue`.
    pub current_index: usize,
    /// Count of due/unseen cards discovered when the session started.
    pub due_count_hint: Option<usize>,
    /// Whether the session is running in Extra Study mode across all active cards.
    pub extra_study_mode: bool,
    /// Whether the user chose to continue past the daily session goal cap.
    pub cap_override_active: bool,
    /// Which reference clip (`Word` or `Sentence`) is selected for the active card.
    pub target_clip: PracticeTargetClip,
    /// Whether card text is visible (always `true` outside Blind Mode, or after speaking).
    pub text_revealed: bool,
    /// Selected mora index in Mora Purity mode for viewing allophone/devoicing guidance.
    pub selected_mora_index: Option<usize>,
    /// Whether Combined Shadowing automatically starts the 3-2-1 countdown after reference playback.
    pub shadow_auto_record: bool,
    /// Whether the app is waiting for reference playback to finish before starting the countdown.
    pub awaiting_shadow_countdown: bool,
    /// Active pre-recording 3-2-1 countdown state in Combined Shadowing.
    pub countdown: Option<ShadowingCountdownState>,
    /// Timestamp when the active shadowing countdown began.
    pub countdown_started_at: Option<Instant>,
    /// Monotonic token incremented whenever the active card or target clip changes.
    pub card_generation: u64,
    /// Monotonic token incremented whenever a new recording or reset invalidates prior takes.
    pub take_generation: u64,
    /// Cached decoded PCM buffer for the active card's selected reference clip.
    pub reference_audio: Option<DecodedAudio>,
    /// Cached normalized `F0` contour for the active card's selected reference clip.
    pub reference_contour: Option<ReferenceContourPreview>,
    /// Cached or lazily computed reference verification record containing the native realization.
    pub reference_verification: Option<ReferenceVerificationRecord>,
    /// Whether reference decoding and `F0` extraction are running in the background.
    pub is_decoding_reference: bool,
    /// Non-fatal reference audio decode error for the active card, if any.
    pub reference_audio_error: Option<String>,
    /// Whether reference audio playback is currently running.
    pub is_playing_reference: bool,
    /// Whether playback of the user's recorded take is currently running.
    pub is_playing_user_take: bool,
    /// Whether background mora/pitch scoring is currently running.
    pub is_scoring: bool,
    /// Whether an FSRS review commit is currently running in SQLite.
    pub is_committing: bool,
    /// Most recent captured microphone take for the active card.
    pub last_take: Option<RecordedTake>,
    /// Most recent mora and/or pitch evaluation result for the active card.
    pub last_evaluation: Option<PracticeEvaluationResult>,
    /// Persisted FSRS state for the active card prior to rating.
    pub current_fsrs_state: Option<FsrsCardState>,
    /// Prospective `[Again, Hard, Good, Easy]` intervals in days for the active card.
    pub preview_intervals_days: Option<[u32; 4]>,
    /// Timestamp when the active card was presented.
    pub card_started_at: Option<Instant>,
    /// Total active practice time accumulated in the current session in milliseconds.
    pub session_elapsed_ms: u64,
    /// Whole session minutes already flushed into `DailyStreak.minutes_practiced_today`.
    pub flushed_session_minutes: u32,
    /// Aggregated end-of-session metrics.
    pub summary: PracticeSessionSummary,
    /// Whether Today's adaptive Daily Lesson (or Placement Check) is active.
    pub lesson_active: bool,
    /// Ordered blocks in the active Daily Lesson.
    pub lesson_blocks: Vec<LessonBlock>,
    /// Current block index in `lesson_blocks`.
    pub lesson_block_index: usize,
    /// Current item index inside `lesson_blocks[lesson_block_index]`.
    pub lesson_item_index: usize,
    /// Whether the active lesson is the optional Placement / Test-Out Check.
    pub is_placement_check: bool,
    /// Number of correct answers in the active Placement Check.
    pub placement_correct_count: usize,
    /// Selected option index (`0..4`) in the current Perception Drill question.
    pub perception_selected_option: Option<usize>,
    /// Whether automatic A/B playback (`Native -> 300ms -> Your Take`) is playing.
    pub ab_playback_active: bool,
    score_sum: f64,
    score_count: u32,
    mora_sum: f64,
    mora_count: u32,
    pitch_err_sum: f64,
    pitch_err_count: u32,
    requeued_card_ids: BTreeSet<i64>,
}

impl Default for PracticeState {
    fn default() -> Self {
        Self {
            phase: PracticePhase::Lobby,
            queue: Vec::new(),
            current_index: 0,
            due_count_hint: None,
            extra_study_mode: false,
            cap_override_active: false,
            target_clip: PracticeTargetClip::Word,
            text_revealed: true,
            selected_mora_index: Some(0),
            shadow_auto_record: true,
            awaiting_shadow_countdown: false,
            countdown: None,
            countdown_started_at: None,
            card_generation: 0,
            take_generation: 0,
            reference_audio: None,
            reference_contour: None,
            reference_verification: None,
            is_decoding_reference: false,
            reference_audio_error: None,
            is_playing_reference: false,
            is_playing_user_take: false,
            is_scoring: false,
            is_committing: false,
            last_take: None,
            last_evaluation: None,
            current_fsrs_state: None,
            preview_intervals_days: None,
            card_started_at: None,
            session_elapsed_ms: 0,
            flushed_session_minutes: 0,
            summary: PracticeSessionSummary::default(),
            lesson_active: false,
            lesson_blocks: Vec::new(),
            lesson_block_index: 0,
            lesson_item_index: 0,
            is_placement_check: false,
            placement_correct_count: 0,
            perception_selected_option: None,
            ab_playback_active: false,
            score_sum: 0.0,
            score_count: 0,
            mora_sum: 0.0,
            mora_count: 0,
            pitch_err_sum: 0.0,
            pitch_err_count: 0,
            requeued_card_ids: BTreeSet::new(),
        }
    }
}

impl PracticeState {
    /// Returns the currently active [`AnkiCard`] in the practice queue, if any.
    pub fn current_card(&self) -> Option<&AnkiCard> {
        if self.lesson_active {
            self.current_lesson_item().map(|item| &item.card)
        } else {
            self.queue.get(self.current_index)
        }
    }

    /// Returns the active [`LessonBlock`] when running Today's Lesson.
    pub fn current_lesson_block(&self) -> Option<&LessonBlock> {
        self.lesson_blocks.get(self.lesson_block_index)
    }

    /// Returns the active [`LessonItem`] when running Today's Lesson.
    pub fn current_lesson_item(&self) -> Option<&LessonItem> {
        self.current_lesson_block()
            .and_then(|block| block.items.get(self.lesson_item_index))
    }

    /// Initializes Today's adaptive Daily Lesson session.
    pub fn begin_daily_lesson(&mut self, plan: &DailyLessonPlan, blind_mode: bool) {
        self.lesson_active = true;
        self.is_placement_check = false;
        self.placement_correct_count = 0;
        self.lesson_blocks = plan
            .blocks
            .iter()
            .filter(|b| !b.items.is_empty())
            .cloned()
            .collect();
        self.lesson_block_index = 0;
        self.lesson_item_index = 0;
        self.perception_selected_option = None;
        self.ab_playback_active = false;
        self.session_elapsed_ms = 0;
        self.flushed_session_minutes = 0;
        self.summary = PracticeSessionSummary::default();
        self.score_sum = 0.0;
        self.score_count = 0;
        self.mora_sum = 0.0;
        self.mora_count = 0;
        self.pitch_err_sum = 0.0;
        self.pitch_err_count = 0;

        if self.lesson_blocks.is_empty() {
            self.phase = PracticePhase::SessionComplete { cap_reached: false };
            self.card_started_at = None;
        } else {
            self.phase = PracticePhase::ActiveCard;
            self.prepare_current_card(PracticeMode::CombinedShadowing, blind_mode);
        }
    }

    /// Initializes the 4-item Placement / Test-Out perception check.
    pub fn begin_placement_check(&mut self, items: Vec<LessonItem>) {
        self.lesson_active = true;
        self.is_placement_check = true;
        self.placement_correct_count = 0;
        self.lesson_blocks = if items.is_empty() {
            Vec::new()
        } else {
            vec![LessonBlock {
                kind: LessonBlockKind::PerceptionDrill,
                title: "Placement / Test-Out Check".to_string(),
                subtitle: "Score 3/4 or higher to unlock Production drills immediately.".to_string(),
                grading_state: LessonGradingState::Graded,
                micro_lesson_id: None,
                items,
            }]
        };
        self.lesson_block_index = 0;
        self.lesson_item_index = 0;
        self.perception_selected_option = None;
        self.ab_playback_active = false;
        self.summary = PracticeSessionSummary::default();
        if self.lesson_blocks.is_empty() {
            self.phase = PracticePhase::SessionComplete { cap_reached: false };
        } else {
            self.phase = PracticePhase::ActiveCard;
            self.prepare_current_card(PracticeMode::PitchAccent, false);
        }
    }

    /// Advances to the next item or block in Today's Lesson; returns `false` when the lesson finishes.
    pub fn advance_lesson_item(&mut self, blind_mode: bool) -> bool {
        self.perception_selected_option = None;
        self.ab_playback_active = false;
        let current_block_len = self
            .current_lesson_block()
            .map_or(0, |b| b.items.len());
        if self.lesson_item_index + 1 < current_block_len {
            self.lesson_item_index += 1;
        } else if self.lesson_block_index + 1 < self.lesson_blocks.len() {
            self.lesson_block_index += 1;
            self.lesson_item_index = 0;
        } else {
            self.phase = PracticePhase::SessionComplete { cap_reached: false };
            self.card_started_at = None;
            return false;
        }

        let mode = match self.current_lesson_block().map(|b| b.kind) {
            Some(LessonBlockKind::SentenceShadowing) => PracticeMode::CombinedShadowing,
            Some(LessonBlockKind::PerceptionDrill) => PracticeMode::PitchAccent,
            _ => PracticeMode::CombinedShadowing,
        };
        self.prepare_current_card(mode, blind_mode);
        if let Some(item) = self.current_lesson_item() {
            self.target_clip = item.target_clip;
        }
        true
    }

    /// Initializes a new practice session queue and prepares the first card.
    pub fn begin_session(
        &mut self,
        queue: Vec<AnkiCard>,
        mode: PracticeMode,
        blind_mode: bool,
        extra_study: bool,
        due_count_hint: Option<usize>,
    ) {
        self.queue = queue;
        self.current_index = 0;
        self.due_count_hint = due_count_hint;
        self.extra_study_mode = extra_study;
        self.cap_override_active = false;
        self.session_elapsed_ms = 0;
        self.flushed_session_minutes = 0;
        self.summary = PracticeSessionSummary::default();
        self.score_sum = 0.0;
        self.score_count = 0;
        self.mora_sum = 0.0;
        self.mora_count = 0;
        self.pitch_err_sum = 0.0;
        self.pitch_err_count = 0;
        self.requeued_card_ids.clear();

        if self.queue.is_empty() {
            self.phase = PracticePhase::SessionComplete { cap_reached: false };
            self.card_started_at = None;
        } else {
            self.phase = PracticePhase::ActiveCard;
            self.prepare_current_card(mode, blind_mode);
        }
    }

    fn reset_clip_buffers(&mut self, clip: PracticeTargetClip) {
        self.card_generation = self.card_generation.saturating_add(1);
        self.take_generation = self.take_generation.saturating_add(1);
        self.target_clip = clip;
        self.selected_mora_index = self.current_card().and_then(|card| {
            match resolve_card_mora_target(card, clip) {
                MoraTargetResolution::Ready { kana, .. }
                    if !segment_kana_into_morae(&kana).is_empty() =>
                {
                    Some(0)
                }
                _ => None,
            }
        });
        self.awaiting_shadow_countdown = false;
        self.countdown = None;
        self.countdown_started_at = None;
        self.reference_audio = None;
        self.reference_contour = None;
        self.reference_verification = None;
        self.is_decoding_reference = false;
        self.reference_audio_error = None;
        self.is_playing_reference = false;
        self.is_scoring = false;
        self.last_take = None;
        self.last_evaluation = None;
    }

    /// Resets per-card audio, contour, evaluation, and visibility state for the current queue item.
    pub fn prepare_current_card(&mut self, mode: PracticeMode, blind_mode: bool) {
        let target_clip = preferred_clip_for_card(self.current_card(), mode);
        self.reset_clip_buffers(target_clip);
        self.text_revealed = !blind_mode;
        self.is_playing_user_take = false;
        self.is_committing = false;
        self.current_fsrs_state = None;
        self.preview_intervals_days = None;
        self.card_started_at = Some(Instant::now());
    }

    /// Switches target clip (`Word` vs `Sentence`) on the active card and clears stale reference buffers.
    pub fn switch_target_clip(&mut self, clip: PracticeTargetClip) {
        self.reset_clip_buffers(clip);
    }

    /// Starts the 3-2-1 Combined Shadowing pre-recording visual countdown.
    pub fn start_countdown(&mut self, now: Instant) {
        self.awaiting_shadow_countdown = false;
        self.countdown_started_at = Some(now);
        self.countdown = ShadowingCountdownState::from_elapsed_ms(
            0,
            COUNTDOWN_TOTAL_BEATS,
            COUNTDOWN_BEAT_MS,
        );
    }

    /// Cancels any pending or active Combined Shadowing countdown.
    pub fn cancel_countdown(&mut self) {
        self.awaiting_shadow_countdown = false;
        self.countdown = None;
        self.countdown_started_at = None;
    }

    /// Advances the active countdown against `now`, returning `true` on the tick it completes.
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

    /// Returns newly crossed whole session minutes since the previous DB flush and advances the marker.
    pub fn take_newly_elapsed_minutes(&mut self) -> u32 {
        let total_whole = (self.session_elapsed_ms / 60_000) as u32;
        let delta = total_whole.saturating_sub(self.flushed_session_minutes);
        self.flushed_session_minutes = total_whole;
        delta
    }

    /// Returns today's practiced minutes including unflushed active session time for live progress display.
    pub fn effective_today_minutes(&self, persisted_minutes: u32) -> u32 {
        let total_whole = (self.session_elapsed_ms / 60_000) as u32;
        let unflushed = total_whole.saturating_sub(self.flushed_session_minutes);
        persisted_minutes.saturating_add(unflushed)
    }

    /// Records a committed review into session summary stats and re-queues `Again` cards once.
    pub fn record_committed_card(
        &mut self,
        eval: Option<&PracticeEvaluationResult>,
        was_manual_override: bool,
        applied_rating: FsrsRating,
    ) {
        self.summary.cards_completed = self.summary.cards_completed.saturating_add(1);
        self.summary.session_duration_ms = self.session_elapsed_ms;
        if was_manual_override {
            self.summary.override_count = self.summary.override_count.saturating_add(1);
        }

        if let Some(result) = eval {
            self.score_sum += f64::from(result.breakdown.combined_score_percent);
            self.score_count = self.score_count.saturating_add(1);
            self.summary.average_score_percent =
                Some((self.score_sum / f64::from(self.score_count)) as f32);

            if let Some(mora) = result.breakdown.mora_accuracy_percent {
                self.mora_sum += f64::from(mora);
                self.mora_count = self.mora_count.saturating_add(1);
                self.summary.average_mora_accuracy_percent =
                    Some((self.mora_sum / f64::from(self.mora_count)) as f32);
            }
            if let Some(pitch_err) = result.breakdown.pitch_error_percent {
                self.pitch_err_sum += f64::from(pitch_err);
                self.pitch_err_count = self.pitch_err_count.saturating_add(1);
                self.summary.average_pitch_error_percent =
                    Some((self.pitch_err_sum / f64::from(self.pitch_err_count)) as f32);
            }
        }

        if applied_rating == FsrsRating::Again
            && let Some(card) = self.current_card().cloned()
            && self.requeued_card_ids.insert(card.card_id)
        {
            self.queue.push(card);
        }
    }

    /// Resets session state back to the Practice Lobby.
    pub fn reset_to_lobby(&mut self) {
        *self = Self {
            shadow_auto_record: self.shadow_auto_record,
            ..Self::default()
        };
    }
}

fn preferred_clip_for_card(card: Option<&AnkiCard>, mode: PracticeMode) -> PracticeTargetClip {
    let has_sentence_audio = card.is_some_and(|c| {
        c.sentence_audio
            .as_deref()
            .is_some_and(|name| !name.trim().is_empty())
    });
    if has_sentence_audio
        && (mode == PracticeMode::CombinedShadowing
            || card.is_some_and(kotodama_core::scoring::practice::should_auto_promote_to_sentence))
    {
        PracticeTargetClip::Sentence
    } else {
        PracticeTargetClip::Word
    }
}

/// Maps an Iced keyboard press to a logical [`PracticeShortcutAction`], supporting active IME layouts via physical keys.
pub fn map_key_to_shortcut(
    key: &Key,
    physical_key: key::Physical,
    modifiers: Modifiers,
) -> Option<PracticeShortcutAction> {
    if modifiers.control() || modifiers.alt() || modifiers.logo() {
        return None;
    }

    match key {
        Key::Named(Named::Space) => Some(PracticeShortcutAction::PlayReference),
        Key::Named(Named::Enter) => Some(PracticeShortcutAction::AcceptRecommended),
        Key::Named(Named::Escape) => Some(PracticeShortcutAction::CancelActive),
        _ => match key.to_latin(physical_key).map(|ch| ch.to_ascii_lowercase()) {
            Some('r') => Some(PracticeShortcutAction::ToggleRecord),
            Some('t') => Some(PracticeShortcutAction::PlayUserTake),
            Some('b') => Some(PracticeShortcutAction::ToggleBlindMode),
            Some('s') => Some(PracticeShortcutAction::TogglePlaybackSpeed),
            Some('1') => Some(PracticeShortcutAction::RateCard(FsrsRating::Again)),
            Some('2') => Some(PracticeShortcutAction::RateCard(FsrsRating::Hard)),
            Some('3') => Some(PracticeShortcutAction::RateCard(FsrsRating::Good)),
            Some('4') => Some(PracticeShortcutAction::RateCard(FsrsRating::Easy)),
            _ => None,
        },
    }
}

fn compute_semitone_bounds(reference: &[Option<f32>], user: &[Option<f32>]) -> (f32, f32) {
    let mut min_val = f32::INFINITY;
    let mut max_val = f32::NEG_INFINITY;

    for val in reference.iter().chain(user.iter()).flatten() {
        if val.is_finite() {
            min_val = min_val.min(*val);
            max_val = max_val.max(*val);
        }
    }

    if !min_val.is_finite() || !max_val.is_finite() {
        return (-6.0, 6.0);
    }

    let min_st = (min_val - 1.0).floor().clamp(-24.0, -6.0);
    let max_st = (max_val + 1.0).ceil().clamp(6.0, 24.0);
    (min_st, max_st)
}

fn trim_shared_outer_unvoiced<'a>(
    reference: &'a [Option<f32>],
    user: &'a [Option<f32>],
) -> (&'a [Option<f32>], &'a [Option<f32>]) {
    if reference.is_empty() {
        return (reference, user);
    }

    if user.is_empty() {
        let first = reference
            .iter()
            .position(|v| v.is_some_and(f32::is_finite))
            .unwrap_or(0);
        let last = reference
            .iter()
            .rposition(|v| v.is_some_and(f32::is_finite))
            .unwrap_or(reference.len().saturating_sub(1));
        if first <= last {
            return (&reference[first..=last], user);
        }
        return (reference, user);
    }

    if reference.len() != user.len() {
        return (reference, user);
    }

    let first = (0..reference.len())
        .find(|&idx| {
            reference[idx].is_some_and(f32::is_finite) || user[idx].is_some_and(f32::is_finite)
        })
        .unwrap_or(0);
    let last = (0..reference.len())
        .rfind(|&idx| {
            reference[idx].is_some_and(f32::is_finite) || user[idx].is_some_and(f32::is_finite)
        })
        .unwrap_or(reference.len().saturating_sub(1));
    if first <= last {
        (&reference[first..=last], &user[first..=last])
    } else {
        (reference, user)
    }
}

fn map_contour_points(
    contour: &[Option<f32>],
    plot: Rectangle,
    min_st: f32,
    max_st: f32,
) -> Vec<Vec<Point>> {
    let span = max_st - min_st;
    if contour.is_empty() || plot.width <= 0.0 || plot.height <= 0.0 || !span.is_finite() || span <= 0.0 {
        return Vec::new();
    }

    let mut segments: Vec<Vec<Point>> = Vec::new();
    let mut current: Vec<Point> = Vec::new();
    let last_idx = contour.len().saturating_sub(1);

    for (idx, value) in contour.iter().enumerate() {
        match value.filter(|v| v.is_finite()) {
            Some(st) => {
                let x = if contour.len() == 1 {
                    plot.x + plot.width * 0.5
                } else {
                    plot.x + (idx as f32 / last_idx as f32) * plot.width
                };
                let norm_y = ((st - min_st) / span).clamp(0.0, 1.0);
                let y = plot.y + plot.height * (1.0 - norm_y);
                current.push(Point::new(x, y));
            }
            None => {
                if !current.is_empty() {
                    segments.push(std::mem::take(&mut current));
                }
            }
        }
    }

    if !current.is_empty() {
        segments.push(current);
    }

    segments
}

#[derive(Default)]
struct PitchCanvasState {
    cache: canvas::Cache,
    last_key: Cell<u64>,
}

fn pitch_contour_cache_key(
    resolved_theme: ResolvedTheme,
    reference_semitones: &[Option<f32>],
    user_semitones: &[Option<f32>],
) -> u64 {
    let mut hasher = DefaultHasher::new();
    resolved_theme.hash(&mut hasher);
    reference_semitones.len().hash(&mut hasher);
    for val in reference_semitones {
        val.map(f32::to_bits).hash(&mut hasher);
    }
    user_semitones.len().hash(&mut hasher);
    for val in user_semitones {
        val.map(f32::to_bits).hash(&mut hasher);
    }
    hasher.finish()
}

struct PitchContourProgram<'a> {
    reference_semitones: &'a [Option<f32>],
    user_semitones: &'a [Option<f32>],
    resolved_theme: ResolvedTheme,
}

impl canvas::Program<Message> for PitchContourProgram<'_> {
    type State = PitchCanvasState;

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let key = pitch_contour_cache_key(
            self.resolved_theme,
            self.reference_semitones,
            self.user_semitones,
        );
        if state.last_key.get() != key {
            state.cache.clear();
            state.last_key.set(key);
        }

        let geometry = state.cache.draw(renderer, bounds.size(), |frame| {
            let colors = theme::tokens(self.resolved_theme);
            let width = bounds.width.max(1.0);
            let height = bounds.height.max(1.0);

            let bg = canvas::Path::rounded_rectangle(
                Point::ORIGIN,
                Size::new(width, height),
                12.0.into(),
            );
            frame.fill(&bg, colors.card_muted);
            frame.stroke(
                &bg,
                canvas::Stroke::default()
                    .with_color(colors.border)
                    .with_width(1.0),
            );

            let left_pad = 44.0_f32;
            let right_pad = 16.0_f32;
            let top_pad = 16.0_f32;
            let bottom_pad = 16.0_f32;
            let plot = Rectangle {
                x: left_pad,
                y: top_pad,
                width: (width - left_pad - right_pad).max(1.0),
                height: (height - top_pad - bottom_pad).max(1.0),
            };

            let (min_st, max_st) =
                compute_semitone_bounds(self.reference_semitones, self.user_semitones);
            let span = (max_st - min_st).max(1.0);

            for &tick in &[-12.0_f32, -6.0, -3.0, 0.0, 3.0, 6.0, 12.0] {
                if tick < min_st - 0.01 || tick > max_st + 0.01 {
                    continue;
                }
                let norm_y = ((tick - min_st) / span).clamp(0.0, 1.0);
                let y = plot.y + plot.height * (1.0 - norm_y);
                let is_zero = tick.abs() < 0.01;
                let line_color = if is_zero {
                    Color::from_rgba(
                        colors.text_muted.r,
                        colors.text_muted.g,
                        colors.text_muted.b,
                        0.50,
                    )
                } else {
                    Color::from_rgba(colors.border.r, colors.border.g, colors.border.b, 0.85)
                };

                let grid_line = canvas::Path::line(
                    Point::new(plot.x, y),
                    Point::new(plot.x + plot.width, y),
                );
                frame.stroke(
                    &grid_line,
                    canvas::Stroke::default()
                        .with_color(line_color)
                        .with_width(if is_zero { 1.4 } else { 1.0 }),
                );

                let label = if tick > 0.0 {
                    format!("+{tick:.0}st")
                } else {
                    format!("{tick:.0}st")
                };
                frame.fill_text(canvas::Text {
                    content: label,
                    position: Point::new(left_pad - 8.0, y),
                    color: colors.text_muted,
                    size: Pixels(11.0),
                    align_x: TextAlignment::Right,
                    align_y: Vertical::Center,
                    ..canvas::Text::default()
                });
            }

            let (trimmed_ref, trimmed_user) =
                trim_shared_outer_unvoiced(self.reference_semitones, self.user_semitones);
            let ref_segments = map_contour_points(trimmed_ref, plot, min_st, max_st);
            let user_segments = map_contour_points(trimmed_user, plot, min_st, max_st);

            if ref_segments.is_empty() && user_segments.is_empty() {
                frame.fill_text(canvas::Text {
                    content: "Play reference or record a take to plot F0 pitch contours".to_string(),
                    position: Point::new(plot.x + plot.width * 0.5, plot.y + plot.height * 0.5),
                    color: colors.text_muted,
                    size: Pixels(13.0),
                    align_x: TextAlignment::Center,
                    align_y: Vertical::Center,
                    ..canvas::Text::default()
                });
                return;
            }

            draw_contour_segments(frame, &ref_segments, colors.sage, 2.8);
            draw_contour_segments(frame, &user_segments, colors.coral, 3.2);
        });

        vec![geometry]
    }
}

fn draw_contour_segments(
    frame: &mut canvas::Frame,
    segments: &[Vec<Point>],
    color: Color,
    stroke_width: f32,
) {
    let dots = canvas::Path::new(|dot_builder| {
        for segment in segments {
            if segment.len() >= 2 {
                let stride = (segment.len() / 240).max(1);
                let path = canvas::Path::new(|builder| {
                    builder.move_to(segment[0]);
                    for (idx, &pt) in segment.iter().enumerate().skip(1) {
                        if idx % stride == 0 || idx + 1 == segment.len() {
                            builder.line_to(pt);
                        }
                    }
                });
                frame.stroke(
                    &path,
                    canvas::Stroke::default()
                        .with_color(color)
                        .with_width(stroke_width)
                        .with_line_cap(canvas::LineCap::Round)
                        .with_line_join(canvas::LineJoin::Round),
                );
            }

            let dot_radius = if segment.len() == 1 { 3.5 } else { 2.0 };
            let dot_stride = if segment.len() > 60 {
                (segment.len() / 40).max(2)
            } else {
                1
            };
            for (idx, &pt) in segment.iter().enumerate() {
                if idx % dot_stride == 0 || idx + 1 == segment.len() {
                    dot_builder.circle(pt, dot_radius);
                }
            }
        }
    });
    frame.fill(&dots, color);
}

/// Borrowed view context passed to Practice screen rendering functions.
pub(super) struct PracticeViewContext<'a> {
    pub(super) state: &'a PracticeState,
    pub(super) active_mode: PracticeMode,
    pub(super) active_focus: PracticeFocus,
    pub(super) settings: &'a AppSettings,
    pub(super) streak: &'a DailyStreak,
    pub(super) deck_info: PracticeDeckStatus,
    pub(super) mic_state: PracticeMicViewState,
    pub(super) phoneme_model_status: &'a PhonemeModelStatus,
    pub(super) skill_profile: &'a LearnerSkillProfile,
    pub(super) daily_lesson: Option<&'a DailyLessonPlan>,
    pub(super) resolved_theme: ResolvedTheme,
}

/// Renders the pronunciation Practice screen across Lobby, Loading, Active Card, and Session Summary phases.
pub(super) fn view<'a>(ctx: PracticeViewContext<'a>) -> Element<'a, Message> {
    let colors = theme::tokens(ctx.resolved_theme);

    match &ctx.state.phase {
        PracticePhase::Lobby => render_lobby(
            ctx.active_mode,
            ctx.active_focus,
            ctx.settings,
            ctx.streak,
            ctx.deck_info,
            ctx.phoneme_model_status,
            ctx.skill_profile,
            ctx.daily_lesson,
            colors,
        ),
        PracticePhase::Loading { label } => render_loading(label, colors),
        PracticePhase::ActiveCard => render_active_card(&ctx, colors),
        PracticePhase::SessionComplete { cap_reached } => {
            render_session_complete(ctx.state, ctx.streak, *cap_reached, colors)
        }
    }
}

fn render_lobby<'a>(
    active_mode: PracticeMode,
    active_focus: PracticeFocus,
    settings: &'a AppSettings,
    streak: &'a DailyStreak,
    deck_info: PracticeDeckStatus,
    phoneme_model_status: &'a PhonemeModelStatus,
    skill_profile: &'a LearnerSkillProfile,
    daily_lesson: Option<&'a DailyLessonPlan>,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let mode_pills = PracticeMode::ALL.iter().fold(
        row![].spacing(10).align_y(Alignment::Center),
        |acc, &mode| {
            let selected = mode == active_mode;
            acc.push(
                button(text(mode.label()).size(14))
                    .padding([10, 16])
                    .style(theme::pill_button_style(selected))
                    .on_press(Message::SelectPracticeMode(mode)),
            )
        },
    );

    let deck_badge = if deck_info.has_deck {
        let label = if deck_info.active_card_count > 0 || deck_info.excluded_card_count > 0 {
            format!("Deck Ready ({} active)", deck_info.active_card_count)
        } else {
            "Deck Ready".to_string()
        };
        container(text(label).size(12).color(colors.sage))
            .padding([4, 10])
            .style(theme::badge_style(colors.sage_soft, colors.sage))
    } else {
        container(text("No Deck Connected Yet").size(12).color(colors.amber))
            .padding([4, 10])
            .style(theme::badge_style(colors.amber_soft, colors.amber))
    };

    let next_speed = settings.playback_speed.toggled();
    let blind_label = if settings.blind_mode {
        "Blind Mode: On"
    } else {
        "Blind Mode: Off"
    };

    let mut status_badges = row![
        deck_badge,
        button(text(settings.playback_speed.label()).size(12))
            .padding([5, 10])
            .style(theme::pill_button_style(
                settings.playback_speed == PlaybackSpeed::Slow
            ))
            .on_press(Message::SelectPlaybackSpeed(next_speed)),
        button(text(blind_label).size(12))
            .padding([5, 10])
            .style(theme::pill_button_style(settings.blind_mode))
            .on_press(Message::ToggleBlindMode(!settings.blind_mode)),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if deck_info.excluded_card_count > 0 {
        status_badges = status_badges.push(
            container(
                text(format!("{} excluded", deck_info.excluded_card_count))
                    .size(12)
                    .color(colors.text_muted),
            )
            .padding([4, 10])
            .style(theme::badge_style(colors.card_muted, colors.border)),
        );
    }

    let action_row = if deck_info.has_deck {
        row![
            button(text("Start Practice Session").size(14))
                .padding([10, 18])
                .style(theme::primary_button_style)
                .on_press(Message::PracticeStartSession { extra_study: false }),
            button(text("Extra Study (All Active Cards)").size(14))
                .padding([10, 16])
                .style(theme::secondary_button_style)
                .on_press(Message::PracticeStartSession { extra_study: true }),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
    } else {
        row![
            button(text("Start Practice Session").size(14))
                .padding([10, 18])
                .style(theme::primary_button_style)
                .on_press(Message::PracticeStartSession { extra_study: false }),
            button(text("Open Deck Setup").size(14))
                .padding([10, 16])
                .style(theme::secondary_button_style)
                .on_press(Message::OpenSetupModal),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
    };

    let goal_progress_text = streak.goal_progress_label();

    let mode_card = container(
        column![
            row![
                text(active_mode.label()).size(20).color(colors.text_primary),
                space().width(Length::Fill),
                status_badges,
            ]
            .spacing(12)
            .align_y(Alignment::Center),
            text(active_mode.short_description())
                .size(14)
                .color(colors.text_muted),
            container(
                column![
                    row![
                        text("Daily Goal Progress").size(13).color(colors.text_primary),
                        space().width(Length::Fill),
                        text(goal_progress_text).size(13).color(colors.sage),
                    ]
                    .spacing(12),
                    progress_bar(0.0..=1.0, streak.goal_progress_ratio())
                        .length(Length::Fill)
                        .girth(8)
                        .style(theme::progress_bar_style(if streak.is_daily_goal_met() {
                            colors.sage
                        } else {
                            colors.coral
                        })),
                ]
                .spacing(8),
            )
            .width(Length::Fill)
            .padding(14)
            .style(theme::muted_card_style),
            column![
                text("Practice Focus / Challenge")
                    .size(13)
                    .color(colors.text_muted),
                PracticeFocus::ALL.iter().fold(
                    row![].spacing(8).align_y(Alignment::Center),
                    |acc, &focus| {
                        acc.push(
                            button(text(focus.label()).size(12))
                                .padding([6, 12])
                                .style(theme::pill_button_style(focus == active_focus))
                                .on_press(Message::SelectPracticeFocus(focus)),
                        )
                    },
                ),
            ]
            .spacing(8),
            action_row,
        ]
        .spacing(14),
    )
    .width(Length::Fill)
    .padding(20)
    .style(theme::card_style);

    let shortcuts_card = container(
        column![
            text("Keyboard-First Controls")
                .size(17)
                .color(colors.text_primary),
            row![
                shortcut_chip("Space", "Play reference", colors),
                shortcut_chip("R", "Start / stop mic", colors),
                shortcut_chip("T", "Play your take", colors),
                shortcut_chip("1 – 4", "FSRS override", colors),
            ]
            .spacing(10),
            row![
                shortcut_chip("B", "Toggle Blind Mode", colors),
                shortcut_chip("S", "0.75x / 1.0x speed", colors),
                shortcut_chip("Enter", "Accept score", colors),
                shortcut_chip("Esc", "Stop / cancel", colors),
            ]
            .spacing(10),
        ]
        .spacing(10),
    )
    .width(Length::Fill)
    .padding(18)
    .style(theme::card_style);

    let todays_lesson_card = render_todays_lesson_lobby_card(
        deck_info,
        streak,
        skill_profile,
        daily_lesson,
        colors,
    );

    let mut root = column![todays_lesson_card, mode_pills];
    if let Some(banner) = render_phoneme_model_banner(phoneme_model_status, colors) {
        root = root.push(banner);
    }
    root.push(mode_card)
        .push(shortcuts_card)
        .spacing(18)
        .width(Length::Fill)
        .into()
}

fn render_todays_lesson_lobby_card<'a>(
    deck_info: PracticeDeckStatus,
    streak: &'a DailyStreak,
    skill_profile: &'a LearnerSkillProfile,
    daily_lesson: Option<&'a DailyLessonPlan>,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let gate_badge = if skill_profile.is_production_unlocked() {
        container(text("Production Unlocked").size(12).color(colors.sage))
            .padding([4, 10])
            .style(theme::badge_style(colors.sage_soft, colors.sage))
    } else {
        container(text("Ear-First Gate (< 85%)").size(12).color(colors.amber))
            .padding([4, 10])
            .style(theme::badge_style(colors.amber_soft, colors.amber))
    };

    let ceiling_badge = container(
        text(format!(
            "Sentence Ceiling: <= {} morae",
            skill_profile.sentence_length_ceiling
        ))
        .size(12)
        .color(colors.text_primary),
    )
    .padding([4, 10])
    .style(theme::badge_style(colors.card_muted, colors.border));

    let mut body = column![
        row![
            column![
                text("Today's Adaptive Lesson")
                    .size(22)
                    .color(colors.text_primary),
                text(format!(
                    "Daily Goal: {} · {} day streak",
                    streak.goal_progress_label(),
                    streak.current_streak_days
                ))
                .size(13)
                .color(colors.sage),
            ]
            .spacing(4),
            space().width(Length::Fill),
            ceiling_badge,
            gate_badge,
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(14);

    if let Some(plan) = daily_lesson {
        body = body.push(
            text(format!("Focus Skill: {}", plan.focus_label))
                .size(14)
                .color(colors.text_muted),
        );

        let mut block_list = column![].spacing(8);
        for block in &plan.blocks {
            if block.items.is_empty() {
                continue;
            }
            let (badge_fg, badge_bg) = match block.grading_state {
                LessonGradingState::UngradedTeaching => (colors.sage, colors.sage_soft),
                LessonGradingState::UngradedWarmup => (colors.amber, colors.amber_soft),
                LessonGradingState::Graded => (colors.coral, colors.coral_soft),
            };
            block_list = block_list.push(
                container(
                    row![
                        column![
                            text(&block.title).size(14).color(colors.text_primary),
                            text(format!("{} items · {}", block.items.len(), block.subtitle))
                                .size(12)
                                .color(colors.text_muted),
                        ]
                        .spacing(2),
                        space().width(Length::Fill),
                        container(text(block.grading_state.badge()).size(11).color(badge_fg))
                            .padding([4, 10])
                            .style(theme::badge_style(badge_bg, badge_fg)),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([10, 14])
                .style(theme::muted_card_style),
            );
        }
        body = body.push(block_list);
    } else if deck_info.has_deck {
        body = body.push(
            text("Indexing your BYOR Anki corpus for Today's Lesson...")
                .size(14)
                .color(colors.text_muted),
        );
    } else {
        body = body.push(
            text("Connect an Anki deck to generate your adaptive Teach -> Perceive -> Produce daily lesson.")
                .size(14)
                .color(colors.text_muted),
        );
    }

    let mut actions = row![].spacing(10).align_y(Alignment::Center);
    if deck_info.has_deck {
        let mut start_btn = button(text("Start Today's Lesson").size(14))
            .padding([10, 20])
            .style(theme::primary_button_style);
        if daily_lesson.is_some() {
            start_btn = start_btn.on_press(Message::StartDailyLesson);
        } else {
            start_btn = start_btn.on_press(Message::LoadDailyLesson);
        }
        actions = actions.push(start_btn);

        if !skill_profile.is_production_unlocked() && daily_lesson.is_some() {
            actions = actions.push(
                button(text("Take Placement / Test-Out Check").size(14))
                    .padding([10, 16])
                    .style(theme::secondary_button_style)
                    .on_press(Message::StartPlacementCheck),
            );
        }
    } else {
        actions = actions.push(
            button(text("Open Deck Setup").size(14))
                .padding([10, 18])
                .style(theme::primary_button_style)
                .on_press(Message::OpenSetupModal),
        );
    }
    body = body.push(actions);

    container(body)
        .width(Length::Fill)
        .padding(20)
        .style(theme::card_style)
        .into()
}

fn render_loading<'a>(label: &'a str, colors: &'static ThemeTokens) -> Element<'a, Message> {
    container(
        column![
            text("Preparing Practice Queue")
                .size(20)
                .color(colors.text_primary),
            text(label).size(14).color(colors.text_muted),
            button(text("Back to Lobby").size(13))
                .padding([8, 14])
                .style(theme::secondary_button_style)
                .on_press(Message::PracticeEndSession),
        ]
        .spacing(12),
    )
    .width(Length::Fill)
    .padding(24)
    .style(theme::card_style)
    .into()
}

fn render_active_card<'a>(
    ctx: &PracticeViewContext<'a>,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    if ctx.state.lesson_active
        && let Some(block) = ctx.state.current_lesson_block()
        && let Some(item) = ctx.state.current_lesson_item()
    {
        return render_active_lesson_item(ctx, block, item, colors);
    }

    let Some(card) = ctx.state.current_card() else {
        return render_session_complete(ctx.state, ctx.streak, false, colors);
    };

    let header_bar =
        render_session_header(ctx.state, ctx.active_mode, ctx.settings, ctx.streak, colors);
    let prompt_card = render_prompt_card(ctx.state, card, ctx.settings, colors);
    let mode_panel = match ctx.active_mode {
        PracticeMode::MoraPurity => render_mora_panel(ctx.state, card, colors),
        PracticeMode::PitchAccent => render_pitch_panel(ctx.state, ctx.resolved_theme, colors),
        PracticeMode::CombinedShadowing => {
            render_shadowing_panel(ctx.state, card, ctx.resolved_theme, colors)
        }
    };
    let capture_bar = render_capture_bar(
        ctx.state,
        ctx.settings,
        ctx.mic_state,
        ctx.resolved_theme,
        colors,
    );
    let rating_bar = render_rating_bar(ctx.state, colors);
    let shortcut_strip = container(
        text("Shortcuts: Space Play Ref · R Record · T Play Take · 1–4 Rate · Enter Accept · B Blind · S 0.75x/1.0x · Esc Cancel")
            .size(12)
            .color(colors.text_muted),
    )
    .width(Length::Fill)
    .padding([8, 14])
    .style(theme::muted_card_style);

    let mut col = column![header_bar];
    if ctx.active_mode != PracticeMode::PitchAccent
        && let Some(banner) = render_phoneme_model_banner(ctx.phoneme_model_status, colors)
    {
        col = col.push(banner);
    }

    col.push(prompt_card)
        .push(mode_panel)
        .push(capture_bar)
        .push(rating_bar)
        .push(shortcut_strip)
        .spacing(16)
        .width(Length::Fill)
        .into()
}

fn render_active_lesson_item<'a>(
    ctx: &PracticeViewContext<'a>,
    block: &'a LessonBlock,
    item: &'a LessonItem,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let (badge_fg, badge_bg) = match block.grading_state {
        LessonGradingState::UngradedTeaching => (colors.sage, colors.sage_soft),
        LessonGradingState::UngradedWarmup => (colors.amber, colors.amber_soft),
        LessonGradingState::Graded => (colors.coral, colors.coral_soft),
    };

    let lesson_header = container(
        row![
            column![
                text(format!(
                    "Block {} / {} · {}",
                    ctx.state.lesson_block_index + 1,
                    ctx.state.lesson_blocks.len(),
                    block.title
                ))
                .size(16)
                .color(colors.text_primary),
                text(format!(
                    "Item {} / {} · {}",
                    ctx.state.lesson_item_index + 1,
                    block.items.len(),
                    block.subtitle
                ))
                .size(12)
                .color(colors.text_muted),
            ]
            .spacing(3),
            space().width(Length::Fill),
            container(text(block.grading_state.badge()).size(12).color(badge_fg))
                .padding([5, 12])
                .style(theme::badge_style(badge_bg, badge_fg)),
            button(text("Exit Lesson").size(12))
                .padding([6, 12])
                .style(theme::secondary_button_style)
                .on_press(Message::PracticeEndSession),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(16)
    .style(theme::card_style);

    match block.kind {
        LessonBlockKind::TeachingIntro => {
            let micro_summary = block
                .micro_lesson_id
                .as_deref()
                .and_then(find_micro_lesson);
            let mut guide_col = column![].spacing(10);
            if let Some(lesson) = micro_summary {
                guide_col = guide_col.push(
                    text(format!("Guide {}: {}", lesson.number, lesson.title))
                        .size(18)
                        .color(colors.text_primary),
                );
                guide_col = guide_col.push(text(lesson.summary).size(14).color(colors.text_muted));
                guide_col = guide_col.push(
                    button(text("Open Full Guide in Learn").size(13))
                        .padding([8, 14])
                        .style(theme::secondary_button_style)
                        .on_press(Message::OpenLessonGuide(lesson.id.to_string())),
                );
            }

            let play_label = if ctx.state.is_playing_reference {
                "Playing Native BYOR Clip..."
            } else {
                "Play Native BYOR Example (Space)"
            };
            let mut play_btn = button(text(play_label).size(14))
                .padding([10, 18])
                .style(theme::secondary_button_style);
            if !ctx.state.is_playing_reference {
                play_btn = play_btn.on_press(Message::PracticePlayReference);
            }

            let teaching_card = container(
                column![
                    guide_col,
                    container(
                        column![
                            text(&item.card.word).size(30).color(colors.text_primary),
                            text(&item.card.kana).size(18).color(colors.sage),
                        ]
                        .spacing(4),
                    )
                    .width(Length::Fill)
                    .padding(16)
                    .style(theme::muted_card_style),
                    row![
                        play_btn,
                        space().width(Length::Fill),
                        button(text("Continue (Enter) →").size(14))
                            .padding([10, 20])
                            .style(theme::primary_button_style)
                            .on_press(Message::AdvanceLessonItem),
                    ]
                    .align_y(Alignment::Center),
                ]
                .spacing(16),
            )
            .width(Length::Fill)
            .padding(20)
            .style(theme::card_style);

            column![lesson_header, teaching_card]
                .spacing(16)
                .width(Length::Fill)
                .into()
        }
        LessonBlockKind::PerceptionDrill => {
            let Some(question) = &item.perception else {
                return column![lesson_header]
                    .spacing(16)
                    .width(Length::Fill)
                    .into();
            };

            let play_label = if ctx.state.is_playing_reference {
                "Playing Native Audio..."
            } else {
                "Listen to Native Audio (Space)"
            };
            let mut play_btn = button(text(play_label).size(14))
                .padding([10, 18])
                .style(theme::secondary_button_style);
            if !ctx.state.is_playing_reference {
                play_btn = play_btn.on_press(Message::PracticePlayReference);
            }

            let selected_idx = ctx.state.perception_selected_option;
            let mut choices_col = column![].spacing(10);
            for opt in &question.options {
                let shape = PitchShapeData {
                    word: None,
                    morae: opt
                        .mora_specs
                        .iter()
                        .map(|(k, h, d)| PitchShapeCell {
                            kana: k.clone(),
                            is_high: *h,
                            drop_after: *d,
                        })
                        .collect(),
                    pattern_label: None,
                    gloss: None,
                };
                let diagram = pitch_shape_card(shape, ctx.resolved_theme);
                let is_selected = selected_idx == Some(opt.index);
                let status_text = if selected_idx.is_some() {
                    if opt.is_correct {
                        "✓ Correct Pattern"
                    } else if is_selected {
                        "✗ Incorrect"
                    } else {
                        ""
                    }
                } else {
                    ""
                };

                let mut opt_btn = button(
                    row![
                        container(text(format!("{}", opt.index + 1)).size(14).color(colors.text_primary))
                            .padding([6, 10])
                            .style(theme::badge_style(colors.card_muted, colors.border)),
                        diagram,
                        column![
                            text(&opt.label).size(14).color(colors.text_primary),
                            text(status_text).size(12).color(if opt.is_correct {
                                colors.sage
                            } else {
                                colors.danger
                            }),
                        ]
                        .spacing(2),
                        space().width(Length::Fill),
                    ]
                    .spacing(12)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding(12)
                .style(theme::secondary_button_style);

                if selected_idx.is_none() {
                    opt_btn = opt_btn.on_press(Message::AnswerPerceptionOption(opt.index));
                }
                choices_col = choices_col.push(opt_btn);
            }

            let mut card_col = column![
                row![
                    column![
                        text(if question.is_particle_phrase {
                            "Particle Phrase Pitch Recognition"
                        } else {
                            "Isolated Word Pitch Recognition"
                        })
                        .size(18)
                        .color(colors.text_primary),
                        text(&question.word).size(26).color(colors.text_primary),
                    ]
                    .spacing(4),
                    space().width(Length::Fill),
                    play_btn,
                ]
                .align_y(Alignment::Center),
                choices_col,
            ]
            .spacing(14);

            if selected_idx.is_some() {
                card_col = card_col.push(
                    row![
                        space().width(Length::Fill),
                        button(text("Next Item (Enter) →").size(14))
                            .padding([10, 20])
                            .style(theme::primary_button_style)
                            .on_press(Message::AdvanceLessonItem),
                    ]
                    .align_y(Alignment::Center),
                );
            }

            let perception_card = container(card_col)
                .width(Length::Fill)
                .padding(20)
                .style(theme::card_style);

            column![lesson_header, perception_card]
                .spacing(16)
                .width(Length::Fill)
                .into()
        }
        LessonBlockKind::UngradedWarmup
        | LessonBlockKind::BlockedProduction
        | LessonBlockKind::SentenceShadowing => {
            let prompt_card = render_prompt_card(ctx.state, &item.card, ctx.settings, colors);
            let mode_panel = if block.kind == LessonBlockKind::SentenceShadowing {
                render_shadowing_panel(ctx.state, &item.card, ctx.resolved_theme, colors)
            } else {
                render_pitch_panel(ctx.state, ctx.resolved_theme, colors)
            };
            let capture_bar = render_capture_bar(
                ctx.state,
                ctx.settings,
                ctx.mic_state,
                ctx.resolved_theme,
                colors,
            );
            let rating_bar = render_rating_bar(ctx.state, colors);

            let mut col = column![lesson_header];
            if let Some(banner) = render_phoneme_model_banner(ctx.phoneme_model_status, colors) {
                col = col.push(banner);
            }
            col.push(prompt_card)
                .push(mode_panel)
                .push(capture_bar)
                .push(rating_bar)
                .spacing(16)
                .width(Length::Fill)
                .into()
        }
    }
}

fn render_phoneme_model_banner<'a>(
    status: &'a PhonemeModelStatus,
    colors: &'static ThemeTokens,
) -> Option<Element<'a, Message>> {
    match status {
        PhonemeModelStatus::Ready { .. } => None,
        PhonemeModelStatus::Downloading(progress) => {
            let downloaded_mb = progress.bytes_downloaded as f64 / (1024.0 * 1024.0);
            let total_label = progress
                .total_bytes
                .map(|t| format!("{:.1} MB", t as f64 / (1024.0 * 1024.0)))
                .unwrap_or_else(|| "~63 MB".to_string());
            Some(
                container(
                    column![
                        row![
                            text(format!(
                                "Downloading Japanese Phoneme Model ({downloaded_mb:.1} / {total_label})"
                            ))
                            .size(13)
                            .color(colors.text_primary),
                            space().width(Length::Fill),
                            text(format!("{:.0}%", progress.progress_ratio() * 100.0))
                                .size(12)
                                .color(colors.amber),
                            button(text("Cancel").size(12))
                                .padding([4, 10])
                                .style(theme::secondary_button_style)
                                .on_press(Message::CancelPhonemeModelDownload),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                        progress_bar(0.0..=1.0, progress.progress_ratio())
                            .length(Length::Fill)
                            .girth(8)
                            .style(theme::progress_bar_style(colors.amber)),
                    ]
                    .spacing(8),
                )
                .width(Length::Fill)
                .padding([12, 16])
                .style(theme::card_style)
                .into(),
            )
        }
        PhonemeModelStatus::NotDownloaded => Some(
            container(
                row![
                    text("Japanese phoneme model (~63 MB) not downloaded yet — required for Mora Purity and Combined Shadowing.")
                        .size(13)
                        .color(colors.text_primary)
                        .width(Length::Fill),
                    button(text("Download Model").size(13))
                        .padding([6, 14])
                        .style(theme::primary_button_style)
                        .on_press(Message::DownloadPhonemeModel),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([12, 16])
            .style(theme::gigo_banner_style)
            .into(),
        ),
        PhonemeModelStatus::Error {
            message,
            is_offline,
        } => {
            let headline = if *is_offline {
                "Offline: Phoneme model unavailable (Pitch Accent still works offline)."
            } else {
                "Phoneme model error:"
            };
            Some(
                container(
                    row![
                        column![
                            text(headline).size(13).color(colors.danger),
                            text(message).size(12).color(colors.text_muted),
                        ]
                        .spacing(2)
                        .width(Length::Fill),
                        button(text("Retry Download").size(13))
                            .padding([6, 14])
                            .style(theme::primary_button_style)
                            .on_press(Message::DownloadPhonemeModel),
                    ]
                    .spacing(12)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([12, 16])
                .style(theme::gigo_banner_style)
                .into(),
            )
        }
    }
}

fn render_session_header<'a>(
    state: &'a PracticeState,
    active_mode: PracticeMode,
    settings: &'a AppSettings,
    streak: &'a DailyStreak,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let mode_pills = PracticeMode::ALL
        .iter()
        .fold(row![].spacing(6).align_y(Alignment::Center), |r, &mode| {
            r.push(
                button(text(mode.label()).size(12))
                    .padding([6, 12])
                    .style(theme::pill_button_style(mode == active_mode))
                    .on_press(Message::SelectPracticeMode(mode)),
            )
        });

    let next_speed = settings.playback_speed.toggled();
    let speed_short = if settings.playback_speed == PlaybackSpeed::Slow {
        "0.75x"
    } else {
        "1.0x"
    };

    let card_pos = format!(
        "Card {} / {}",
        state.current_index.saturating_add(1),
        state.queue.len().max(1)
    );
    let elapsed_label = format_elapsed_mm_ss(state.session_elapsed_ms);

    let effective_minutes = state.effective_today_minutes(streak.minutes_practiced_today);
    let goal_ratio = streak.goal_progress_ratio_with_minutes(effective_minutes);
    let goal_text = streak.goal_progress_label_with_minutes(effective_minutes);

    container(
        column![
            row![
                container(text(card_pos).size(13).color(colors.coral_text))
                    .padding([5, 12])
                    .style(theme::badge_style(colors.coral_soft, colors.coral)),
                container(text(format!("Timer {elapsed_label}")).size(12).color(colors.text_muted))
                    .padding([5, 10])
                    .style(theme::badge_style(colors.card_muted, colors.border)),
                space().width(Length::Fill),
                mode_pills,
                button(text(speed_short).size(12))
                    .padding([6, 12])
                    .style(theme::pill_button_style(
                        settings.playback_speed == PlaybackSpeed::Slow
                    ))
                    .on_press(Message::SelectPlaybackSpeed(next_speed)),
                button(text(if settings.blind_mode { "Blind: On" } else { "Blind: Off" }).size(12))
                    .padding([6, 12])
                    .style(theme::pill_button_style(settings.blind_mode))
                    .on_press(Message::ToggleBlindMode(!settings.blind_mode)),
                button(text("End Session").size(12))
                    .padding([6, 12])
                    .style(theme::secondary_button_style)
                    .on_press(Message::PracticeEndSession),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            row![
                text("Daily Goal").size(12).color(colors.text_muted),
                container(
                    progress_bar(0.0..=1.0, goal_ratio)
                        .length(Length::Fill)
                        .girth(8)
                        .style(theme::progress_bar_style(if goal_ratio >= 1.0 {
                            colors.sage
                        } else {
                            colors.coral
                        })),
                )
                .width(Length::Fill),
                text(goal_text).size(12).color(colors.sage),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        ]
        .spacing(10),
    )
    .width(Length::Fill)
    .padding(14)
    .style(theme::card_style)
    .into()
}

fn render_prompt_card<'a>(
    state: &'a PracticeState,
    card: &'a AnkiCard,
    settings: &'a AppSettings,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let fsrs_label = match &state.current_fsrs_state {
        Some(fsrs) if fsrs.reps > 0 => format!(
            "Reps: {} · Stability {:.1}d",
            fsrs.reps, fsrs.stability
        ),
        _ => "New Pronunciation Card".to_string(),
    };

    let mut badges = row![
        container(text(&card.deck_name).size(12).color(colors.text_primary))
            .padding([4, 10])
            .style(theme::badge_style(colors.card_muted, colors.border)),
        container(text(fsrs_label).size(12).color(colors.sage))
            .padding([4, 10])
            .style(theme::badge_style(colors.sage_soft, colors.sage)),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if let Some(pitch_err) = card.last_pitch_error_percent {
        badges = badges.push(
            container(
                text(format!("Last pitch error: {pitch_err:.1}%"))
                    .size(12)
                    .color(colors.coral_text),
            )
            .padding([4, 10])
            .style(theme::badge_style(colors.coral_soft, colors.coral)),
        );
    }

    if card.has_audio_warnings() {
        badges = badges.push(
            container(text("Audio Warning").size(12).color(colors.amber))
                .padding([4, 10])
                .style(theme::badge_style(colors.amber_soft, colors.amber)),
        );
    }

    if let Some(profile) = &card.phonetic_profile {
        for &hazard in profile
            .hazards
            .iter()
            .filter(|h| !matches!(h, PronunciationHazard::MultiMoraPitch))
            .take(3)
        {
            badges = badges.push(
                container(text(hazard.badge()).size(11).color(colors.text_muted))
                    .padding([4, 9])
                    .style(theme::badge_style(colors.card_muted, colors.border)),
            );
        }
    }

    let has_sentence_audio = card
        .sentence_audio
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    if has_sentence_audio {
        badges = badges.push(space().width(Length::Fill));
        for clip in [PracticeTargetClip::Word, PracticeTargetClip::Sentence] {
            let selected = state.target_clip == clip;
            badges = badges.push(
                button(text(clip.label()).size(12))
                    .padding([5, 12])
                    .style(theme::pill_button_style(selected))
                    .on_press(Message::PracticeSelectTargetClip(clip)),
            );
        }
    }

    let mut body = column![badges].spacing(12);

    if settings.blind_mode && !state.text_revealed {
        body = body.push(
            container(
                column![
                    text("Blind / Audio-Only Mode")
                        .size(18)
                        .color(colors.coral_text),
                    text("Listen with Space and speak your take with R — text reveals automatically once your recording finishes.")
                        .size(13)
                        .color(colors.text_muted),
                    button(text("Reveal Text Now").size(13))
                        .padding([8, 14])
                        .style(theme::secondary_button_style)
                        .on_press(Message::PracticeRevealText),
                ]
                .spacing(8),
            )
            .width(Length::Fill)
            .padding(18)
            .style(theme::muted_card_style),
        );
    } else {
        let word_display = if card.word.trim().is_empty() {
            card.kana.as_str()
        } else {
            card.word.as_str()
        };
        body = body.push(text(word_display).size(34).color(colors.text_primary));
        if !card.kana.trim().is_empty() && card.kana.trim() != word_display.trim() {
            body = body.push(text(&card.kana).size(18).color(colors.coral_text));
        }
        if let Some(sentence) = card.sentence.as_deref().filter(|s| !s.trim().is_empty()) {
            body = body.push(
                container(text(sentence).size(15).color(colors.text_primary))
                    .width(Length::Fill)
                    .padding(12)
                    .style(theme::muted_card_style),
            );
        }
    }

    if let Some(ref_err) = &state.reference_audio_error {
        body = body.push(
            container(text(format!("Reference audio note: {ref_err}")).size(12).color(colors.amber))
                .width(Length::Fill)
                .padding([8, 12])
                .style(theme::gigo_banner_style),
        );
    } else if state.is_decoding_reference {
        body = body.push(
            text("Loading reference audio and pitch contour...")
                .size(12)
                .color(colors.text_muted),
        );
    }

    container(body)
        .width(Length::Fill)
        .padding(20)
        .style(theme::card_style)
        .into()
}

fn render_mora_panel<'a>(
    state: &'a PracticeState,
    card: &'a AnkiCard,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let attempts = state
        .last_evaluation
        .as_ref()
        .and_then(|eval| eval.mora_evaluation.as_ref())
        .map(|m| m.attempts.as_slice());
    let (morae, scope_label, info_note, has_text_target) =
        resolve_display_morae_and_note(card, state.target_clip, attempts);

    let mut content = column![
        row![
            text("Mora Purity Breakdown")
                .size(17)
                .color(colors.text_primary),
            space().width(Length::Fill),
            text(
                if let Some(eval) =
                    state.last_evaluation.as_ref().and_then(|e| e.mora_evaluation.as_ref())
                {
                    format!(
                        "{scope_label} · Mora Clarity: {:.0}%",
                        eval.mora_accuracy_percent
                    )
                } else if !morae.is_empty() {
                    format!(
                        "{scope_label} · {} morae · Click a mora to inspect allophone rules",
                        morae.len()
                    )
                } else {
                    scope_label.to_string()
                }
            )
            .size(13)
            .color(colors.sage),
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(12);

    if let Some(note) = info_note {
        content = content.push(
            container(text(note).size(12).color(colors.text_muted))
                .width(Length::Fill)
                .padding([8, 12])
                .style(theme::muted_card_style),
        );
    }

    if !morae.is_empty() || has_text_target {
        content = content.push(render_mora_chips_row(
            &morae,
            attempts,
            state.selected_mora_index,
            colors,
        ));
    }

    if let Some(selected_idx) = state.selected_mora_index
        && let Some(kana_chip) = morae.get(selected_idx)
    {
        let rule = mora_equivalence_rule(kana_chip);
        let realization_text = if rule.valid_realizations.is_empty() {
            "Standard Japanese mora realization.".to_string()
        } else {
            rule.valid_realizations
                .iter()
                .map(|r| format!("{} ({})", r.ipa, r.label))
                .collect::<Vec<_>>()
                .join(" · ")
        };
        let devoicing_note = if rule.allows_vowel_devoicing {
            " · High-vowel devoicing accepted when voiceless consonant holds the mora beat."
        } else {
            ""
        };
        let equiv_note = if rule.equivalent_kana.len() > 1 {
            format!(" · Equivalent: {}", rule.equivalent_kana.join(" / "))
        } else {
            String::new()
        };

        content = content.push(
            container(
                column![
                    text(format!("Mora Guide: {kana_chip}{equiv_note}"))
                        .size(13)
                        .color(colors.coral_text),
                    text(format!("{realization_text}{devoicing_note}"))
                        .size(12)
                        .color(colors.text_muted),
                ]
                .spacing(4),
            )
            .width(Length::Fill)
            .padding(12)
            .style(theme::muted_card_style),
        );
    }

    if let Some(mora_eval) = state
        .last_evaluation
        .as_ref()
        .and_then(|eval| eval.mora_evaluation.as_ref())
        && !mora_eval.accepted_allophone_notes.is_empty()
    {
        content = content.push(
            container(
                text(format!(
                    "Accepted Japanese realizations: {}",
                    mora_eval.accepted_allophone_notes.join(" · ")
                ))
                .size(12)
                .color(colors.sage),
            )
            .width(Length::Fill)
            .padding([8, 12])
            .style(theme::muted_card_style),
        );
    }

    content = maybe_push_heard_phonemes(content, state, colors);

    container(content)
        .width(Length::Fill)
        .padding(18)
        .style(theme::card_style)
        .into()
}

fn resolve_display_morae_and_note(
    card: &AnkiCard,
    clip: PracticeTargetClip,
    attempts: Option<&[MoraJudgement]>,
) -> (Vec<String>, &'static str, Option<&'static str>, bool) {
    match resolve_card_mora_target(card, clip) {
        MoraTargetResolution::Ready { kana, is_sentence, canonical } => {
            let morae = match canonical.as_ref() {
                Some(c) if !c.morae.is_empty() => {
                    c.morae.iter().map(|m| m.kana.clone()).collect()
                }
                _ => segment_kana_into_morae(&kana),
            };
            (
                morae,
                if is_sentence { "Sentence" } else { "Word" },
                None,
                true,
            )
        }
        MoraTargetResolution::DeriveFromReferenceAudio { .. } => {
            if let Some(list) = attempts.filter(|a| !a.is_empty()) {
                (
                    list.iter().map(|a| a.expected_kana.clone()).collect(),
                    "Sentence (Audio CTC)",
                    Some(
                        "Target sentence morae derived directly from native reference audio via HuBERT CTC.",
                    ),
                    false,
                )
            } else {
                (
                    Vec::new(),
                    "Sentence (Audio CTC)",
                    Some(
                        "Target sentence morae will be derived from native reference audio via HuBERT CTC when you record.",
                    ),
                    false,
                )
            }
        }
    }
}

fn maybe_push_heard_phonemes<'a>(
    col: Column<'a, Message>,
    state: &'a PracticeState,
    colors: &'static ThemeTokens,
) -> Column<'a, Message> {
    if let Some(mora_eval) = state
        .last_evaluation
        .as_ref()
        .and_then(|eval| eval.mora_evaluation.as_ref())
        && !mora_eval.recognized_phonemes.is_empty()
    {
        col.push(
            text(format!(
                "Heard phonemes: {}",
                mora_eval.recognized_phonemes.join(" ")
            ))
            .size(12)
            .color(colors.text_muted),
        )
    } else {
        col
    }
}

fn render_mora_chips_row<'a>(
    morae: &[String],
    attempts: Option<&[MoraJudgement]>,
    selected_idx: Option<usize>,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    if morae.is_empty() {
        return text("No scorable kana reading found on this card.")
            .size(13)
            .color(colors.text_muted)
            .into();
    }

    let mut chips = row![].spacing(8).align_y(Alignment::Center);
    for (idx, kana) in morae.iter().enumerate() {
        let attempt = attempts.and_then(|list| list.get(idx));
        let tone = match attempt {
            Some(att) if att.is_correct() => MoraChipTone::Clear,
            Some(_) => MoraChipTone::Mistake,
            None => MoraChipTone::Neutral,
        };
        let label = match attempt {
            Some(att) if att.is_correct() => {
                format!("{kana} ✓ {:.0}%", att.confidence * 100.0)
            }
            Some(att) => format!("{kana} → {}", att.heard_label()),
            None => kana.clone(),
        };
        chips = chips.push(
            button(text(label).size(14))
                .padding([8, 12])
                .style(theme::mora_chip_style(tone, selected_idx == Some(idx)))
                .on_press(Message::PracticeSelectMora(idx)),
        );
    }
    chips.wrap().vertical_spacing(8.0).into()
}

fn render_pitch_panel<'a>(
    state: &'a PracticeState,
    resolved_theme: ResolvedTheme,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let pitch_analysis = state
        .last_evaluation
        .as_ref()
        .and_then(|eval| eval.pitch_analysis.as_ref());

    let empty_slice: &[Option<f32>] = &[];
    let (ref_semitones, ref_median_label) = match pitch_analysis {
        Some(analysis) => (
            analysis.reference_semitones.as_slice(),
            format!("Reference ({:.0} Hz median)", analysis.reference_median_hz),
        ),
        None => match &state.reference_contour {
            Some(preview) => (
                preview.semitones.as_slice(),
                format!("Reference ({:.0} Hz median)", preview.median_hz),
            ),
            None => (empty_slice, "Reference".to_string()),
        },
    };
    let (user_semitones, user_median_label) = match pitch_analysis {
        Some(analysis) => (
            if !analysis.aligned_user_semitones.is_empty() {
                analysis.aligned_user_semitones.as_slice()
            } else {
                analysis.user_semitones.as_slice()
            },
            format!("Your Take ({:.0} Hz median)", analysis.user_median_hz),
        ),
        None => (empty_slice, "Your Take (pending)".to_string()),
    };

    let mut content = column![
        row![
            text("Pitch Contour Overlay (Semitones)")
                .size(17)
                .color(colors.text_primary),
            space().width(Length::Fill),
            container(text(ref_median_label).size(12).color(colors.sage))
                .padding([4, 10])
                .style(theme::badge_style(colors.sage_soft, colors.sage)),
            container(text(user_median_label).size(12).color(colors.coral_text))
                .padding([4, 10])
                .style(theme::badge_style(colors.coral_soft, colors.coral)),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        canvas(PitchContourProgram {
            reference_semitones: ref_semitones,
            user_semitones,
            resolved_theme,
        })
        .width(Length::Fill)
        .height(210),
    ]
    .spacing(12);

    if let Some(analysis) = pitch_analysis {
        let mut metrics = row![
            metric_pill(
                "Pitch Error",
                format!("{:.1}%", analysis.pitch_error_percent),
                colors.coral_text,
                colors,
            ),
            metric_pill(
                "Pitch Accuracy",
                format!("{:.1}%", analysis.accuracy_percent()),
                colors.sage,
                colors,
            ),
            metric_pill(
                "Shape DTW",
                format!("{:.2}", analysis.dtw_distance),
                colors.text_primary,
                colors,
            ),
        ]
        .spacing(10);

        if let Some(mora_pitch) = &analysis.mora_pitch {
            let trans_color = if mora_pitch.transition_accuracy_percent >= 80.0 {
                colors.sage
            } else if mora_pitch.transition_accuracy_percent >= 50.0 {
                colors.amber
            } else {
                colors.coral_text
            };
            metrics = metrics.push(metric_pill(
                "Mora Transitions",
                format!("{:.0}%", mora_pitch.transition_accuracy_percent),
                trans_color,
                colors,
            ));
        }

        content = content.push(metrics);

        if let Some(mora_pitch) = &analysis.mora_pitch {
            content = content.push(render_mora_pitch_feedback(mora_pitch, colors));
        }

        if let Some(eval) = state.last_evaluation.as_ref()
            && !eval.coaching_cues.is_empty()
        {
            let cues_col = eval.coaching_cues.iter().fold(
                column![text("Coaching Cues").size(12).color(colors.text_muted)].spacing(4),
                |col, cue| col.push(text(format!("• {cue}")).size(12).color(colors.text_primary)),
            );
            content = content.push(
                container(cues_col)
                    .width(Length::Fill)
                    .padding([10, 12])
                    .style(theme::muted_card_style),
            );
        }
    }

    container(content)
        .width(Length::Fill)
        .padding(18)
        .style(theme::card_style)
        .into()
}

fn render_mora_pitch_feedback<'a>(
    mora_pitch: &'a MoraPitchAnalysis,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let (diag_fg, diag_bg, diag_border) = match mora_pitch.drop_diagnosis {
        AccentDropDiagnosis::MatchedUnaccented | AccentDropDiagnosis::MatchedDrop { .. } => {
            (colors.sage, colors.sage_soft, colors.sage)
        }
        AccentDropDiagnosis::DroppedEarly { .. }
        | AccentDropDiagnosis::DroppedLate { .. }
        | AccentDropDiagnosis::MissedDrop { .. }
        | AccentDropDiagnosis::UnexpectedDrop { .. } => {
            (colors.danger, colors.danger_soft, colors.danger)
        }
        AccentDropDiagnosis::TransitionMismatch { .. } => {
            (colors.amber, colors.amber_soft, colors.amber)
        }
    };

    let mut chips = row![].spacing(8).align_y(Alignment::Center);
    for m in &mora_pitch.morae {
        let (fg, bg, border) = if m.reference_transition == PitchTransition::Unvoiced
            && m.user_transition == PitchTransition::Unvoiced
        {
            (colors.text_muted, colors.card_surface, colors.border)
        } else if m.transition_matched {
            (colors.sage, colors.sage_soft, colors.sage)
        } else if matches!(
            m.note.as_deref(),
            Some("Dropped early" | "Dropped late" | "Unexpected drop")
        ) {
            (colors.danger, colors.danger_soft, colors.danger)
        } else {
            (colors.amber, colors.amber_soft, colors.amber)
        };

        let target_badge = m.canonical_pitch.or(m.reference_pitch);
        let user_tag = m
            .user_pitch
            .map(PitchLevel::label)
            .unwrap_or_else(|| m.user_transition.arrow());
        let expected_tag = target_badge
            .map(PitchLevel::label)
            .unwrap_or_else(|| m.reference_transition.arrow());

        let chip_label = if m.transition_matched {
            format!("{} {user_tag}", m.kana)
        } else if let Some(note) = m.note.as_deref() {
            format!("{} {user_tag} (exp {expected_tag}) · {note}", m.kana)
        } else {
            format!("{} {user_tag} (exp {expected_tag})", m.kana)
        };

        chips = chips.push(
            container(text(chip_label).size(12).color(fg))
                .padding([5, 10])
                .style(theme::badge_style(bg, border)),
        );
    }

    container(
        column![
            row![
                text("Mora-Aligned Pitch Feedback")
                    .size(14)
                    .color(colors.text_primary),
                space().width(Length::Fill),
                text(format!(
                    "{:.0}% H/L pitch matched",
                    mora_pitch.transition_accuracy_percent
                ))
                .size(12)
                .color(diag_fg),
            ]
            .align_y(Alignment::Center),
            container(text(&mora_pitch.feedback_summary).size(13).color(diag_fg))
                .width(Length::Fill)
                .padding([8, 12])
                .style(theme::badge_style(diag_bg, diag_border)),
            chips.wrap().vertical_spacing(8.0),
        ]
        .spacing(10),
    )
    .width(Length::Fill)
    .padding(14)
    .style(theme::muted_card_style)
    .into()
}

fn render_shadowing_panel<'a>(
    state: &'a PracticeState,
    card: &'a AnkiCard,
    resolved_theme: ResolvedTheme,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let mut controls_col = column![
        row![
            text("Combined Shadowing")
                .size(17)
                .color(colors.text_primary),
            space().width(Length::Fill),
            toggler(state.shadow_auto_record)
                .label("Auto-record after countdown")
                .on_toggle(Message::PracticeToggleShadowAutoRecord),
            button(text("Shadow Now (Play → 3-2-1 → Record)").size(13))
                .padding([8, 14])
                .style(theme::primary_button_style)
                .on_press(Message::PracticeStartShadowFlow),
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    ]
    .spacing(12);

    if let Some(cd) = state.countdown {
        controls_col = controls_col.push(
            container(
                column![
                    row![
                        text(format!("Get ready to shadow… {}", cd.beats_remaining))
                            .size(18)
                            .color(colors.coral_text),
                        space().width(Length::Fill),
                        button(text("Cancel (Esc)").size(12))
                            .padding([4, 10])
                            .style(theme::secondary_button_style)
                            .on_press(Message::PracticeKeyShortcut(
                                PracticeShortcutAction::CancelActive
                            )),
                    ]
                    .align_y(Alignment::Center),
                    progress_bar(0.0..=1.0, cd.beat_progress)
                        .length(Length::Fill)
                        .girth(8)
                        .style(theme::progress_bar_style(colors.coral)),
                ]
                .spacing(8),
            )
            .width(Length::Fill)
            .padding(14)
            .style(theme::muted_card_style),
        );
    } else if state.awaiting_shadow_countdown {
        controls_col = controls_col.push(
            container(
                text("Playing reference clip — countdown begins automatically when audio finishes...")
                    .size(13)
                    .color(colors.coral_text),
            )
            .width(Length::Fill)
            .padding([10, 14])
            .style(theme::muted_card_style),
        );
    }

    let attempts = state
        .last_evaluation
        .as_ref()
        .and_then(|eval| eval.mora_evaluation.as_ref())
        .map(|m| m.attempts.as_slice());

    let pitch_view = render_pitch_panel(state, resolved_theme, colors);
    let (morae, scope_label, info_note, has_text_target) =
        resolve_display_morae_and_note(card, state.target_clip, attempts);
    let mut mora_col = column![
        row![
            text("Shadowing Mora Clarity")
                .size(16)
                .color(colors.text_primary),
            space().width(Length::Fill),
            text(
                state
                    .last_evaluation
                    .as_ref()
                    .and_then(|e| e.mora_evaluation.as_ref())
                    .map_or_else(
                        || if !morae.is_empty() {
                            format!("{scope_label} · {} morae", morae.len())
                        } else {
                            scope_label.to_string()
                        },
                        |m| format!(
                            "{scope_label} · Mora {:.0}% · 50/50 Combined",
                            m.mora_accuracy_percent
                        )
                    )
            )
            .size(13)
            .color(colors.sage),
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(10);

    if let Some(note) = info_note {
        mora_col = mora_col.push(
            container(text(note).size(12).color(colors.text_muted))
                .width(Length::Fill)
                .padding([8, 12])
                .style(theme::muted_card_style),
        );
    }

    if !morae.is_empty() || has_text_target {
        mora_col = mora_col.push(render_mora_chips_row(
            &morae,
            attempts,
            state.selected_mora_index,
            colors,
        ));
    }

    mora_col = maybe_push_heard_phonemes(mora_col, state, colors);

    let mora_card: Element<'_, Message> = container(mora_col)
        .width(Length::Fill)
        .padding(16)
        .style(theme::card_style)
        .into();

    column![
        container(controls_col)
            .width(Length::Fill)
            .padding(16)
            .style(theme::card_style),
        pitch_view,
        mora_card,
    ]
    .spacing(14)
    .width(Length::Fill)
    .into()
}

fn render_capture_bar<'a>(
    state: &'a PracticeState,
    settings: &'a AppSettings,
    mic_state: PracticeMicViewState,
    resolved_theme: ResolvedTheme,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let mut body = column![].spacing(12);

    if mic_state.is_recording {
        body = body.push(
            column![
                row![
                    text(format!(
                        "Recording live · {:.1}s",
                        mic_state.elapsed_ms as f32 / 1000.0
                    ))
                    .size(13)
                    .color(colors.danger),
                    space().width(Length::Fill),
                    text(format!("{:.1} dBFS", mic_state.mic_level.db_fs))
                        .size(12)
                        .color(colors.text_muted),
                ]
                .align_y(Alignment::Center),
                canvas(MicMeterProgram {
                    meter_ratio: mic_state.mic_level.meter_ratio,
                    vad_threshold_ratio: crate::audio::capture::vad_threshold_to_meter_ratio(
                        settings.vad_rms_threshold,
                    ),
                    is_speech: mic_state.mic_level.is_speech,
                    is_clipping: mic_state.mic_level.is_clipping,
                    is_active: true,
                    resolved_theme,
                })
                .width(Length::Fill)
                .height(18),
            ]
            .spacing(6),
        );
    }

    let play_ref_label = if state.is_playing_reference {
        "Playing Reference..."
    } else {
        "Play Reference (Space)"
    };
    let mut play_ref_btn = button(text(play_ref_label).size(14))
        .padding([10, 16])
        .style(theme::secondary_button_style);
    if !state.is_playing_reference && !mic_state.is_recording {
        play_ref_btn = play_ref_btn.on_press(Message::PracticePlayReference);
    }

    let record_btn = if mic_state.is_recording {
        button(text("Stop Recording (R)").size(14))
            .padding([10, 18])
            .style(theme::recording_button_style)
            .on_press(Message::PracticeToggleRecording)
    } else {
        button(text("Record Take (R)").size(14))
            .padding([10, 18])
            .style(theme::primary_button_style)
            .on_press(Message::PracticeToggleRecording)
    };

    let take_label = if state.is_playing_user_take {
        "Playing Take..."
    } else {
        "Play Your Take (T)"
    };
    let mut play_take_btn = button(text(take_label).size(14))
        .padding([10, 16])
        .style(theme::secondary_button_style);
    if state.last_take.is_some() && !state.is_playing_user_take && !mic_state.is_recording {
        play_take_btn = play_take_btn.on_press(Message::PracticePlayUserTake);
    }

    let mut skip_btn = button(text("Skip Card").size(13))
        .padding([10, 14])
        .style(theme::secondary_button_style);
    if !state.is_committing {
        skip_btn = skip_btn.on_press(Message::PracticeSkipCard);
    }

    let mut status_text = String::new();
    if state.is_scoring {
        status_text = "Analyzing mora clarity and pitch contour...".to_string();
    } else if let Some(take) = &state.last_take {
        status_text = format!(
            "Last take: {} ms VAD-trimmed · {}",
            take.trimmed_audio.duration_ms(),
            take.stop_reason.label()
        );
    }

    body = body.push(
        row![
            play_ref_btn,
            record_btn,
            play_take_btn,
            space().width(Length::Fill),
            skip_btn,
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    );

    if !status_text.is_empty() {
        body = body.push(text(status_text).size(12).color(colors.text_muted));
    }

    container(body)
        .width(Length::Fill)
        .padding(16)
        .style(theme::card_style)
        .into()
}

fn render_rating_bar<'a>(
    state: &'a PracticeState,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    if state.lesson_active {
        let mut body = column![].spacing(12);
        if state.ab_playback_active {
            body = body.push(
                text("Automatic A/B Playback: Native -> 300ms -> Your Take...")
                    .size(13)
                    .color(colors.amber),
            );
        }
        if let Some(eval) = &state.last_evaluation {
            let is_warmup = state
                .current_lesson_block()
                .is_some_and(|b| b.grading_state == LessonGradingState::UngradedWarmup);
            let headline = if is_warmup {
                format!(
                    "Warmup Calibration: {:.1}% (Ungraded)",
                    eval.breakdown.combined_score_percent
                )
            } else {
                format!(
                    "Score: {:.1}%",
                    eval.breakdown.combined_score_percent
                )
            };
            body = body.push(
                row![
                    column![
                        text(headline).size(15).color(colors.text_primary),
                        text(if is_warmup {
                            "Mic & pitch calibrated. Continue when ready."
                        } else if eval.breakdown.combined_score_percent >= 70.0 {
                            "Nice take! Skill mastery updated."
                        } else {
                            "Listen to the Native -> Your Take comparison, then try again or continue."
                        })
                        .size(12)
                        .color(colors.sage),
                    ]
                    .spacing(2),
                    space().width(Length::Fill),
                    button(text("Continue Lesson (Enter) →").size(13))
                        .padding([8, 16])
                        .style(theme::primary_button_style)
                        .on_press(Message::AdvanceLessonItem),
                ]
                .align_y(Alignment::Center),
            );
        } else {
            body = body.push(
                row![
                    text("Record your take above, or skip to the next item.")
                        .size(13)
                        .color(colors.text_muted),
                    space().width(Length::Fill),
                    button(text("Skip Item →").size(13))
                        .padding([8, 14])
                        .style(theme::secondary_button_style)
                        .on_press(Message::AdvanceLessonItem),
                ]
                .align_y(Alignment::Center),
            );
        }
        return container(body)
            .width(Length::Fill)
            .padding(16)
            .style(theme::card_style)
            .into();
    }

    let recommended = state
        .last_evaluation
        .as_ref()
        .map(|eval| eval.breakdown.recommended_rating);

    let mut body = column![].spacing(12);

    if let Some(eval) = &state.last_evaluation {
        let copy = encouraging_micro_copy(eval.breakdown.recommended_rating);
        let mut accept_btn = button(
            text(format!(
                "Accept {} (Enter)",
                eval.breakdown.recommended_rating.label()
            ))
            .size(13),
        )
        .padding([8, 14])
        .style(theme::primary_button_style);
        if !state.is_committing {
            accept_btn = accept_btn.on_press(Message::PracticeSubmitRating {
                rating: eval.breakdown.recommended_rating,
                is_manual: false,
            });
        }

        body = body.push(
            row![
                column![
                    text(format!(
                        "Combined Score: {:.1}% · Recommended: {}",
                        eval.breakdown.combined_score_percent,
                        eval.breakdown.recommended_rating.label()
                    ))
                    .size(15)
                    .color(colors.text_primary),
                    text(copy).size(12).color(colors.sage),
                ]
                .spacing(2),
                space().width(Length::Fill),
                accept_btn,
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        );
    } else {
        body = body.push(
            text("Record a take for automated scoring, or press 1–4 anytime to rate manually.")
                .size(13)
                .color(colors.text_muted),
        );
    }

    let mut rating_row = row![].spacing(10).align_y(Alignment::Center);
    for (idx, rating) in FsrsRating::ALL.into_iter().enumerate() {
        let is_rec = recommended == Some(rating);
        let interval_suffix = state
            .preview_intervals_days
            .and_then(|intervals| intervals.get(idx).copied())
            .map(|days| format!(" · {}", format_interval_days(rating, days)))
            .unwrap_or_default();
        let label = format!(
            "[{}] {}{}",
            rating.shortcut_key(),
            rating.label(),
            interval_suffix
        );
        let mut btn = button(text(label).size(13))
            .width(Length::Fill)
            .padding([10, 12])
            .style(theme::rating_button_style(rating, is_rec));
        if !state.is_committing {
            btn = btn.on_press(Message::PracticeSubmitRating {
                rating,
                is_manual: recommended != Some(rating),
            });
        }
        rating_row = rating_row.push(btn);
    }

    body = body.push(rating_row);

    container(body)
        .width(Length::Fill)
        .padding(16)
        .style(theme::card_style)
        .into()
}

fn render_session_complete<'a>(
    state: &'a PracticeState,
    streak: &'a DailyStreak,
    cap_reached: bool,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let heading = if cap_reached {
        "Daily Goal Complete!"
    } else if state.summary.cards_completed == 0 {
        "All Due Cards Caught Up!"
    } else {
        "Due Queue Complete!"
    };

    let subtitle = if cap_reached {
        format!(
            "You hit today's {} target — great consistency! Keep your voice fresh or take a well-earned break.",
            streak.daily_goal.label()
        )
    } else if state.summary.cards_completed == 0 {
        "No FSRS pronunciation cards are due right now. You can practice all active deck cards in Extra Study."
            .to_string()
    } else {
        "Every due pronunciation card in this session has been reviewed and scheduled with FSRS."
            .to_string()
    };

    let avg_score = state
        .summary
        .average_score_percent
        .map_or_else(|| "—".to_string(), |v| format!("{v:.1}%"));
    let avg_mora = state
        .summary
        .average_mora_accuracy_percent
        .map_or_else(|| "—".to_string(), |v| format!("{v:.1}%"));
    let avg_pitch = state
        .summary
        .average_pitch_error_percent
        .map_or_else(|| "—".to_string(), |v| format!("{v:.1}%"));

    let stats_row = row![
        metric_pill(
            "Cards Practiced",
            state.summary.cards_completed.to_string(),
            colors.sage,
            colors,
        ),
        metric_pill(
            "Session Time",
            format_elapsed_mm_ss(state.summary.session_duration_ms),
            colors.text_primary,
            colors,
        ),
        metric_pill("Avg Score", avg_score, colors.coral_text, colors),
        metric_pill("Avg Mora", avg_mora, colors.sage, colors),
        metric_pill("Avg Pitch Error", avg_pitch, colors.amber, colors),
    ]
    .spacing(10);

    container(
        column![
            text(heading).size(24).color(colors.sage),
            text(subtitle).size(14).color(colors.text_muted),
            stats_row,
            text(format!(
                "Current streak: {} day(s) · Manual overrides: {}",
                streak.current_streak_days, state.summary.override_count
            ))
            .size(13)
            .color(colors.text_primary),
            row![
                button(text("Continue Extra Practice").size(14))
                    .padding([10, 16])
                    .style(theme::primary_button_style)
                    .on_press(Message::PracticeContinueExtra),
                button(text("Back to Practice Lobby").size(14))
                    .padding([10, 16])
                    .style(theme::secondary_button_style)
                    .on_press(Message::PracticeEndSession),
                button(text("View Dashboard").size(14))
                    .padding([10, 16])
                    .style(theme::secondary_button_style)
                    .on_press(Message::SelectTab(NavTab::Dashboard)),
            ]
            .spacing(10),
            column![
                text("Targeted Focus Challenges")
                    .size(13)
                    .color(colors.text_muted),
                PracticeFocus::ALL
                    .iter()
                    .filter(|&&f| f != PracticeFocus::AllDue)
                    .fold(
                        row![].spacing(8).align_y(Alignment::Center),
                        |acc, &focus| {
                            acc.push(
                                button(text(focus.label()).size(12))
                                    .padding([7, 12])
                                    .style(theme::secondary_button_style)
                                    .on_press(Message::PracticeStartFocusChallenge(focus)),
                            )
                        },
                    ),
            ]
            .spacing(8),
        ]
        .spacing(16),
    )
    .width(Length::Fill)
    .padding(24)
    .style(theme::card_style)
    .into()
}

fn metric_pill<'a>(
    label: &'a str,
    value: String,
    value_color: Color,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    container(
        column![
            text(label).size(12).color(colors.text_muted),
            text(value).size(18).color(value_color),
        ]
        .spacing(4),
    )
    .width(Length::Fill)
    .padding(12)
    .style(theme::muted_card_style)
    .into()
}

fn shortcut_chip<'a>(
    key: &'a str,
    action: &'a str,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    container(
        column![
            text(key).size(14).color(colors.coral_text),
            text(action).size(12).color(colors.text_muted),
        ]
        .spacing(4),
    )
    .width(Length::Fill)
    .padding(12)
    .style(theme::muted_card_style)
    .into()
}

fn encouraging_micro_copy(rating: FsrsRating) -> &'static str {
    match rating {
        FsrsRating::Easy => "Crisp mora timing and natural pitch contour!",
        FsrsRating::Good => "Solid pronunciation — clear and well-paced.",
        FsrsRating::Hard => "Close! Listen once more at 0.75x and watch the pitch curve.",
        FsrsRating::Again => "Keep going — we'll bring this card back once more this session.",
    }
}

fn format_interval_days(rating: FsrsRating, days: u32) -> String {
    if rating == FsrsRating::Again && days == 0 {
        "10m".to_string()
    } else {
        format!("{days}d")
    }
}

fn format_elapsed_mm_ss(elapsed_ms: u64) -> String {
    let total_secs = elapsed_ms / 1000;
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    format!("{mins:02}:{secs:02}")
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use iced::keyboard::key::{Code, Physical};

    use super::*;
    use kotodama_core::models::{CombinedScoreBreakdown, MoraEvaluation};

    fn sample_card(card_id: i64, sentence_audio: Option<&str>) -> AnkiCard {
        AnkiCard {
            card_id,
            note_id: card_id * 10,
            deck_name: "Core 2k".to_string(),
            word: "橋".to_string(),
            kana: "はし".to_string(),
            sentence: Some("橋を渡る。".to_string()),
            sentence_kana: None,
            word_audio: "hashi.mp3".to_string(),
            word_audio_sha256: None,
            sentence_audio: sentence_audio.map(str::to_string),
            sentence_audio_sha256: None,
            anki_queue: AnkiCard::LEARNED_QUEUE,
            audio_issues: Vec::new(),
            last_pitch_error_percent: None,
            phonetic_profile: None,
        }
    }

    #[test]
    fn keyboard_shortcut_mapper_handles_keys_ime_fallbacks_and_modifiers() {
        let none = Modifiers::empty();
        assert_eq!(
            map_key_to_shortcut(&Key::Named(Named::Space), Physical::Code(Code::Space), none),
            Some(PracticeShortcutAction::PlayReference)
        );
        assert_eq!(
            map_key_to_shortcut(&Key::Named(Named::Enter), Physical::Code(Code::Enter), none),
            Some(PracticeShortcutAction::AcceptRecommended)
        );
        assert_eq!(
            map_key_to_shortcut(&Key::Named(Named::Escape), Physical::Code(Code::Escape), none),
            Some(PracticeShortcutAction::CancelActive)
        );
        assert_eq!(
            map_key_to_shortcut(
                &Key::Character("R".into()),
                Physical::Code(Code::KeyR),
                Modifiers::SHIFT
            ),
            Some(PracticeShortcutAction::ToggleRecord)
        );
        assert_eq!(
            map_key_to_shortcut(
                &Key::Character("あ".into()),
                Physical::Code(Code::KeyT),
                none
            ),
            Some(PracticeShortcutAction::PlayUserTake)
        );
        assert_eq!(
            map_key_to_shortcut(
                &Key::Character("b".into()),
                Physical::Code(Code::KeyB),
                none
            ),
            Some(PracticeShortcutAction::ToggleBlindMode)
        );
        assert_eq!(
            map_key_to_shortcut(
                &Key::Character("s".into()),
                Physical::Code(Code::KeyS),
                none
            ),
            Some(PracticeShortcutAction::TogglePlaybackSpeed)
        );
        assert_eq!(
            map_key_to_shortcut(
                &Key::Character("1".into()),
                Physical::Code(Code::Digit1),
                none
            ),
            Some(PracticeShortcutAction::RateCard(FsrsRating::Again))
        );
        assert_eq!(
            map_key_to_shortcut(
                &Key::Character("4".into()),
                Physical::Code(Code::Digit4),
                none
            ),
            Some(PracticeShortcutAction::RateCard(FsrsRating::Easy))
        );
        assert_eq!(
            map_key_to_shortcut(
                &Key::Character("r".into()),
                Physical::Code(Code::KeyR),
                Modifiers::CTRL
            ),
            None
        );
    }

    #[test]
    fn semitone_bounds_and_contour_point_mapping_split_unvoiced_gaps() {
        assert_eq!(compute_semitone_bounds(&[], &[]), (-6.0, 6.0));

        let reference = vec![Some(-2.0), Some(4.0), None, Some(8.2)];
        let user = vec![Some(-8.3), None, Some(1.5)];
        let (min_st, max_st) = compute_semitone_bounds(&reference, &user);
        assert!(min_st <= -9.0);
        assert!(max_st >= 9.0);

        let plot = Rectangle {
            x: 10.0,
            y: 20.0,
            width: 100.0,
            height: 80.0,
        };
        let segments = map_contour_points(&reference, plot, -10.0, 10.0);
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].len(), 2);
        assert_eq!(segments[1].len(), 1);
        assert!((segments[0][0].x - 10.0).abs() < 1e-4);
        assert!((segments[1][0].x - 110.0).abs() < 1e-4);
        assert!(segments[0][1].y < segments[0][0].y);
    }

    #[test]
    fn practice_state_handles_blind_mode_clip_selection_countdown_and_again_requeue() {
        let mut state = PracticeState::default();
        let card_with_sentence = sample_card(1, Some("sent.mp3"));
        let card_word_only = sample_card(2, None);

        state.begin_session(
            vec![card_with_sentence, card_word_only],
            PracticeMode::CombinedShadowing,
            true,
            false,
            Some(2),
        );
        assert_eq!(state.phase, PracticePhase::ActiveCard);
        assert_eq!(state.target_clip, PracticeTargetClip::Sentence);
        assert!(!state.text_revealed);

        let t0 = Instant::now();
        state.start_countdown(t0);
        assert!(!state.advance_countdown(t0 + std::time::Duration::from_millis(600)));
        assert_eq!(
            state.countdown.map(|c| c.beats_remaining),
            Some(2)
        );
        assert!(state.advance_countdown(t0 + std::time::Duration::from_millis(1600)));
        assert!(state.countdown.is_none());

        let eval = PracticeEvaluationResult {
            card_id: 1,
            mode: PracticeMode::CombinedShadowing,
            mora_evaluation: Some(MoraEvaluation {
                attempts: Vec::new(),
                mora_accuracy_percent: 60.0,
                scorer_name: "test".to_string(),
                accepted_allophone_notes: Vec::new(),
                recognized_phonemes: Vec::new(),
                mora_spans: Vec::new(),
            }),
            pitch_analysis: None,
            breakdown: CombinedScoreBreakdown {
                mode: PracticeMode::CombinedShadowing,
                mora_accuracy_percent: Some(60.0),
                pitch_accuracy_percent: Some(80.0),
                pitch_error_percent: Some(20.0),
                combined_score_percent: 70.0,
                recommended_rating: FsrsRating::Hard,
            },
            duration_ms: 4000,
            evaluated_at: Utc::now(),
            coaching_cues: Vec::new(),
        };

        state.session_elapsed_ms = 125_000;
        assert_eq!(state.take_newly_elapsed_minutes(), 2);
        assert_eq!(state.take_newly_elapsed_minutes(), 0);

        state.record_committed_card(Some(&eval), true, FsrsRating::Again);
        assert_eq!(state.summary.cards_completed, 1);
        assert_eq!(state.summary.override_count, 1);
        assert_eq!(state.queue.len(), 3);

        state.current_index = 2;
        state.record_committed_card(Some(&eval), false, FsrsRating::Again);
        assert_eq!(state.queue.len(), 3);
    }

    #[test]
    fn switching_target_clip_updates_sentence_mora_target_and_clears_stale_take() {
        let mut state = PracticeState::default();
        let mut card = sample_card(10, Some("sent.mp3"));
        card.word = "車".to_string();
        card.kana = "くるま".to_string();
        card.sentence_kana = Some("くるまにのる。".to_string());

        state.begin_session(
            vec![card],
            PracticeMode::MoraPurity,
            false,
            false,
            Some(1),
        );
        assert_eq!(state.target_clip, PracticeTargetClip::Word);
        assert_eq!(state.selected_mora_index, Some(0));

        state.last_take = Some(RecordedTake {
            raw_audio: DecodedAudio {
                samples: vec![0.1; 100],
                sample_rate: 16_000,
                channels: 1,
            },
            trimmed_audio: DecodedAudio {
                samples: vec![0.1; 100],
                sample_rate: 16_000,
                channels: 1,
            },
            peak_level: 0.1,
            speech_detected: true,
            stop_reason: kotodama_core::models::CaptureStopReason::Manual,
        });

        state.switch_target_clip(PracticeTargetClip::Sentence);
        assert_eq!(state.target_clip, PracticeTargetClip::Sentence);
        assert!(state.last_take.is_none());
        assert!(state.last_evaluation.is_none());
        assert_eq!(state.selected_mora_index, Some(0));
    }

    #[test]
    fn short_word_auto_promotes_to_sentence_shadowing_when_sentence_audio_present() {
        let mut state = PracticeState::default();
        let card = sample_card(11, Some("sent.mp3"));
        state.begin_session(vec![card], PracticeMode::MoraPurity, false, false, Some(1));
        assert_eq!(state.target_clip, PracticeTargetClip::Sentence);
    }

    #[test]
    fn pitch_panel_renders_with_and_without_mora_pitch_across_themes() -> anyhow::Result<()> {
        use kotodama_core::models::{MoraPitchComparison, PitchAnalysis};

        let mut state = PracticeState::default();
        let card = sample_card(11, None);
        state.begin_session(
            vec![card],
            PracticeMode::PitchAccent,
            false,
            false,
            Some(1),
        );

        let base = PitchAnalysis::new(
            vec![Some(-1.0), Some(1.0), Some(-1.0)],
            vec![Some(-1.0), Some(-0.5), Some(-0.5)],
            0.42,
            19.1,
            190.0,
            145.0,
            Utc::now(),
        )?;

        for mora_pitch in [
            None,
            Some(MoraPitchAnalysis {
                morae: vec![
                    MoraPitchComparison {
                        mora_index: 0,
                        kana: "こ".to_string(),
                        reference_median_z: Some(-0.9),
                        user_median_z: Some(-0.8),
                        reference_median_semitones: Some(-1.5),
                        user_median_semitones: Some(-1.2),
                        reference_transition: PitchTransition::Start,
                        user_transition: PitchTransition::Start,
                        canonical_pitch: Some(PitchLevel::Low),
                        reference_pitch: Some(PitchLevel::Low),
                        user_pitch: Some(PitchLevel::Low),
                        transition_matched: true,
                        note: None,
                    },
                    MoraPitchComparison {
                        mora_index: 1,
                        kana: "こ".to_string(),
                        reference_median_z: Some(1.1),
                        user_median_z: Some(-1.2),
                        reference_median_semitones: Some(2.0),
                        user_median_semitones: Some(-1.8),
                        reference_transition: PitchTransition::Rise,
                        user_transition: PitchTransition::Drop,
                        canonical_pitch: Some(PitchLevel::High),
                        reference_pitch: Some(PitchLevel::High),
                        user_pitch: Some(PitchLevel::Low),
                        transition_matched: false,
                        note: Some("Dropped early".to_string()),
                    },
                    MoraPitchComparison {
                        mora_index: 2,
                        kana: "ろ".to_string(),
                        reference_median_z: Some(-1.0),
                        user_median_z: Some(-1.0),
                        reference_median_semitones: Some(-1.6),
                        user_median_semitones: Some(-1.5),
                        reference_transition: PitchTransition::Drop,
                        user_transition: PitchTransition::Flat,
                        canonical_pitch: Some(PitchLevel::Low),
                        reference_pitch: Some(PitchLevel::Low),
                        user_pitch: Some(PitchLevel::Low),
                        transition_matched: false,
                        note: Some("Expected drop here".to_string()),
                    },
                ],
                transition_accuracy_percent: 0.0,
                drop_diagnosis: AccentDropDiagnosis::DroppedEarly {
                    user_mora_index: 1,
                    user_kana: "こ".to_string(),
                    expected_mora_index: Some(2),
                    expected_kana: Some("ろ".to_string()),
                },
                feedback_summary: "Pitch dropped early on 'こ' (mora 2) — expected drop on 'ろ' (mora 3).".to_string(),
            }),
            Some(MoraPitchAnalysis {
                morae: vec![],
                transition_accuracy_percent: 100.0,
                drop_diagnosis: AccentDropDiagnosis::MatchedDrop {
                    mora_index: 2,
                    kana: "ろ".to_string(),
                },
                feedback_summary: "Pitch drop matched cleanly on 'ろ' (mora 3).".to_string(),
            }),
        ] {
            let pitch_analysis = match mora_pitch {
                Some(mp) => base.clone().with_mora_pitch(mp, 25.0)?,
                None => base.clone(),
            };
            state.last_evaluation = Some(PracticeEvaluationResult {
                card_id: 11,
                mode: PracticeMode::PitchAccent,
                mora_evaluation: None,
                pitch_analysis: Some(pitch_analysis),
                breakdown: CombinedScoreBreakdown {
                    mode: PracticeMode::PitchAccent,
                    mora_accuracy_percent: None,
                    pitch_accuracy_percent: Some(75.0),
                    pitch_error_percent: Some(25.0),
                    combined_score_percent: 75.0,
                    recommended_rating: FsrsRating::Good,
                },
                duration_ms: 600,
                evaluated_at: Utc::now(),
                coaching_cues: Vec::new(),
            });

            for resolved in [ResolvedTheme::Light, ResolvedTheme::Dark] {
                let _panel = render_pitch_panel(&state, resolved, theme::tokens(resolved));
            }
        }
        Ok(())
    }
}
