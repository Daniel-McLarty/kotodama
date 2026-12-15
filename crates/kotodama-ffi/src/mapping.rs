// SPDX-License-Identifier: MPL-2.0

use chrono::Local;
use kotodama_core::models::{
    DailyGoal, DailyLessonPlan, DashboardSnapshot, DeckAudioExample, FocusedPracticeKind,
    LearnerSkillProfile, LearningStage, LessonBlock, LessonBlockKind, LessonGradingState,
    LessonItem, MicroLesson, MoraChartCategory, MoraReferenceEntry, PerceptionOption,
    PerceptionQuestion, PhonemeModelStatus, PitchDiagramSpec, PitchMoraSpec, PitchPatternKind,
    PracticeEvaluationResult, PracticeTargetClip, SkillCategory, TeachingPromptInfo,
    ThemePreference,
};

use crate::types::{
    FfiAccuracyPoint, FfiContourSeries, FfiDailyLessonPlan, FfiDashboardSnapshot,
    FfiDeckAudioExample, FfiFocusedPracticeKind, FfiKanaMistake, FfiLearningStage,
    FfiLessonBlock, FfiLessonBlockKind, FfiLessonGradingState, FfiLessonItem, FfiLessonRule,
    FfiLessonSection, FfiMicroLesson, FfiModelStatus, FfiMoraChartCategory, FfiMoraChartEntry,
    FfiMoraResult, FfiPerceptionOption, FfiPerceptionQuestion, FfiPitchDiagram, FfiPitchMoraCell,
    FfiPitchPatternKind, FfiSkillMasteryBar, FfiSpeakingEvaluation, FfiTeachingPrompt,
    FfiThemeMode, FfiDecodedAudioChunk,
};

pub(crate) fn format_count_unit(count: u32, singular: &str, plural: &str) -> String {
    if count == 1 {
        format!("1 {singular}")
    } else {
        format!("{count} {plural}")
    }
}

/// Replaces any desktop-only keyboard hints or internal terminology with calm plain English.
pub(crate) fn sanitize_mobile_copy(raw: &str) -> String {
    raw.replace(" (keys 1–4)", "")
        .replace(" (keys 1-4)", "")
        .replace("BYOR", "deck")
        .replace("HVPT", "varied")
        .replace("Ear-First Gate", "Listening Stage")
        .replace("Teaching Intro", "Lesson Guide")
        .replace("Perception Drill", "Listening Practice")
        .replace("Ceiling-Bounded", "Max Sentence Length")
        .replace("FSRS", "review")
        .replace("VAD speech threshold", "mic sensitivity")
        .replace("exemplars", "examples")
}

pub(crate) fn theme_to_ffi(pref: ThemePreference) -> FfiThemeMode {
    match pref {
        ThemePreference::System => FfiThemeMode::System,
        ThemePreference::Light => FfiThemeMode::Light,
        ThemePreference::Dark => FfiThemeMode::Dark,
    }
}

pub(crate) fn theme_from_ffi(mode: FfiThemeMode) -> ThemePreference {
    match mode {
        FfiThemeMode::System => ThemePreference::System,
        FfiThemeMode::Light => ThemePreference::Light,
        FfiThemeMode::Dark => ThemePreference::Dark,
    }
}

pub(crate) fn stage_to_ffi(stage: LearningStage) -> FfiLearningStage {
    match stage {
        LearningStage::PitchListening => FfiLearningStage::PitchListening,
        LearningStage::WordPronunciation => FfiLearningStage::WordPronunciation,
        LearningStage::SentenceShadowing => FfiLearningStage::SentenceShadowing,
    }
}

pub(crate) fn pattern_to_ffi(kind: PitchPatternKind) -> FfiPitchPatternKind {
    match kind {
        PitchPatternKind::Heiban => FfiPitchPatternKind::Heiban,
        PitchPatternKind::Atamadaka => FfiPitchPatternKind::Atamadaka,
        PitchPatternKind::Nakadaka => FfiPitchPatternKind::Nakadaka,
        PitchPatternKind::Odaka => FfiPitchPatternKind::Odaka,
        PitchPatternKind::MultiPhrase => FfiPitchPatternKind::MultiPhrase,
    }
}

pub(crate) fn focused_from_ffi(kind: FfiFocusedPracticeKind) -> FocusedPracticeKind {
    match kind {
        FfiFocusedPracticeKind::PitchListening => FocusedPracticeKind::PitchListening,
        FfiFocusedPracticeKind::PitchAccent => FocusedPracticeKind::PitchAccent,
        FfiFocusedPracticeKind::MoraRhythm => FocusedPracticeKind::MoraRhythm,
        FfiFocusedPracticeKind::SentenceShadowing => FocusedPracticeKind::SentenceShadowing,
        FfiFocusedPracticeKind::WeakestKana => FocusedPracticeKind::WeakestKana,
    }
}

pub(crate) fn mora_category_to_ffi(cat: MoraChartCategory) -> FfiMoraChartCategory {
    match cat {
        MoraChartCategory::Gojuon => FfiMoraChartCategory::Gojuon,
        MoraChartCategory::DakutenHandakuten => FfiMoraChartCategory::DakutenHandakuten,
        MoraChartCategory::Yoon => FfiMoraChartCategory::Yoon,
        MoraChartCategory::SpecialMorae => FfiMoraChartCategory::SpecialMorae,
    }
}

pub(crate) fn mora_category_from_ffi(cat: FfiMoraChartCategory) -> MoraChartCategory {
    match cat {
        FfiMoraChartCategory::Gojuon => MoraChartCategory::Gojuon,
        FfiMoraChartCategory::DakutenHandakuten => MoraChartCategory::DakutenHandakuten,
        FfiMoraChartCategory::Yoon => MoraChartCategory::Yoon,
        FfiMoraChartCategory::SpecialMorae => MoraChartCategory::SpecialMorae,
    }
}

pub(crate) fn model_status_to_ffi(status: PhonemeModelStatus) -> FfiModelStatus {
    let spec = kotodama_scoring::assets::default_model_spec();
    match status {
        PhonemeModelStatus::Ready { size_bytes, .. } => FfiModelStatus::Ready {
            display_name: spec.display_name,
            expected_size_mb: u32::try_from((size_bytes / (1024 * 1024)).max(1))
                .unwrap_or(spec.expected_size_mb),
        },
        PhonemeModelStatus::Error { message, .. } => FfiModelStatus::Error {
            message: sanitize_mobile_copy(&message),
        },
        PhonemeModelStatus::NotDownloaded | PhonemeModelStatus::Downloading(_) => {
            FfiModelStatus::NotDownloaded
        }
    }
}

pub(crate) fn micro_lesson_to_ffi(lesson: &MicroLesson) -> FfiMicroLesson {
    FfiMicroLesson {
        id: lesson.id.to_string(),
        number: lesson.number,
        title: sanitize_mobile_copy(lesson.title),
        subtitle: sanitize_mobile_copy(lesson.subtitle),
        summary: sanitize_mobile_copy(lesson.summary),
        sections: lesson
            .sections
            .iter()
            .map(|sec| FfiLessonSection {
                heading: sanitize_mobile_copy(sec.heading),
                body: sanitize_mobile_copy(sec.body),
                rules: sec
                    .rules
                    .iter()
                    .map(|r| FfiLessonRule {
                        title: sanitize_mobile_copy(r.title),
                        detail: sanitize_mobile_copy(r.detail),
                    })
                    .collect(),
                diagrams: sec.diagrams.iter().map(diagram_to_ffi).collect(),
            })
            .collect(),
    }
}

fn diagram_to_ffi(d: &PitchDiagramSpec) -> FfiPitchDiagram {
    FfiPitchDiagram {
        word: d.word.to_string(),
        kana: d.kana.to_string(),
        morae: d.morae.iter().map(mora_spec_to_ffi).collect(),
        pattern_label: d.pattern_label.to_string(),
        gloss: d.gloss.to_string(),
    }
}

fn mora_spec_to_ffi(m: &PitchMoraSpec) -> FfiPitchMoraCell {
    FfiPitchMoraCell {
        kana: m.kana.to_string(),
        is_high: m.is_high,
        drop_after: m.drop_after,
    }
}

pub(crate) fn mora_entry_to_ffi(entry: &MoraReferenceEntry) -> FfiMoraChartEntry {
    FfiMoraChartEntry {
        kana: entry.kana.to_string(),
        katakana: entry.katakana.to_string(),
        romaji: entry.romaji.to_string(),
        row_label: entry.row_label.to_string(),
        category: mora_category_to_ffi(entry.category),
        ipa: entry.ipa.to_string(),
        articulation: sanitize_mobile_copy(entry.articulation),
        english_trap: sanitize_mobile_copy(entry.english_trap),
        allophones_and_variations: sanitize_mobile_copy(entry.allophones_and_variations),
        related_lesson_id: entry.related_lesson_id.map(str::to_string),
    }
}

pub(crate) fn deck_example_to_ffi(ex: &DeckAudioExample) -> FfiDeckAudioExample {
    FfiDeckAudioExample {
        card_id: ex.card_id,
        word: ex.word.clone(),
        kana: ex.kana.clone(),
        has_sentence_audio: ex
            .sentence_audio
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty()),
        sentence: ex.sentence.clone(),
        matched_token: ex.matched_token.clone(),
    }
}

pub(crate) fn daily_lesson_to_ffi(plan: &DailyLessonPlan) -> FfiDailyLessonPlan {
    FfiDailyLessonPlan {
        date_iso: plan.date.format("%Y-%m-%d").to_string(),
        focus_label: sanitize_mobile_copy(&plan.focus_label),
        production_unlocked: plan.perception_unlocked,
        sentence_length_ceiling: u32::try_from(plan.sentence_length_ceiling).unwrap_or(8),
        blocks: plan.blocks.iter().map(lesson_block_to_ffi).collect(),
    }
}

fn lesson_block_to_ffi(block: &LessonBlock) -> FfiLessonBlock {
    let kind = match block.kind {
        LessonBlockKind::TeachingIntro => FfiLessonBlockKind::LessonGuide,
        LessonBlockKind::PerceptionDrill => FfiLessonBlockKind::ListeningPractice,
        LessonBlockKind::UngradedWarmup => FfiLessonBlockKind::SpeakingWarmup,
        LessonBlockKind::BlockedProduction => FfiLessonBlockKind::WordSpeaking,
        LessonBlockKind::SentenceShadowing => FfiLessonBlockKind::SentenceShadowing,
    };
    let grading_state = match block.grading_state {
        LessonGradingState::UngradedTeaching => FfiLessonGradingState::UngradedGuide,
        LessonGradingState::UngradedWarmup => FfiLessonGradingState::UngradedWarmup,
        LessonGradingState::Graded => FfiLessonGradingState::Graded,
    };
    FfiLessonBlock {
        kind,
        title: sanitize_mobile_copy(&block.title),
        subtitle: sanitize_mobile_copy(&block.subtitle),
        grading_state,
        micro_lesson_id: block.micro_lesson_id.clone(),
        items: block.items.iter().map(lesson_item_to_ffi).collect(),
    }
}

fn lesson_item_to_ffi(item: &LessonItem) -> FfiLessonItem {
    FfiLessonItem {
        card_id: item.card.card_id,
        deck_name: item.card.deck_name.clone(),
        word: item.card.word.clone(),
        kana: item.card.kana.clone(),
        sentence: item.card.sentence.clone(),
        sentence_kana: item.card.sentence_kana.clone(),
        is_sentence_clip: item.target_clip == PracticeTargetClip::Sentence,
        skill_key: item.target_skill.as_db_key().to_string(),
        teaching: item.teaching.as_ref().map(teaching_to_ffi),
        perception: item.perception.as_ref().map(perception_to_ffi),
        slice_start_ms: item.audio_slice_ms.map(|(s, _)| s),
        slice_end_ms: item.audio_slice_ms.map(|(_, e)| e),
        has_phrase_slice: item
            .phrase_slice
            .as_ref()
            .and_then(|p| p.sentence_mora_range)
            .is_some(),
        word_particle_phrase: item.phrase_slice.as_ref().map(|p| p.target_phrase.clone()),
        sentence_context: item.phrase_slice.as_ref().map(|p| p.sentence_text.clone()),
    }
}

fn teaching_to_ffi(t: &TeachingPromptInfo) -> FfiTeachingPrompt {
    FfiTeachingPrompt {
        pattern: pattern_to_ffi(t.pattern),
        pattern_label: sanitize_mobile_copy(&t.pattern_label),
        listening_tip: sanitize_mobile_copy(&t.listening_tip),
        mora_specs: t
            .mora_specs
            .iter()
            .map(|(k, h, d)| FfiPitchMoraCell {
                kana: k.clone(),
                is_high: *h,
                drop_after: *d,
            })
            .collect(),
        canonical_kana: t.canonical_kana.clone(),
        highlighted_phrase: t.highlighted_phrase.clone(),
        sentence_context: t.sentence_context.clone(),
    }
}

fn perception_to_ffi(q: &PerceptionQuestion) -> FfiPerceptionQuestion {
    FfiPerceptionQuestion {
        card_id: q.card_id,
        word: q.word.clone(),
        kana: q.kana.clone(),
        is_particle_phrase: q.is_particle_phrase,
        correct_pattern: pattern_to_ffi(q.correct_pattern),
        options: q.options.iter().map(perception_option_to_ffi).collect(),
        target_skill_key: q.target_skill.as_db_key().to_string(),
        highlighted_phrase: q.highlighted_phrase.clone(),
        sentence_context: q.sentence_context.clone(),
    }
}

fn perception_option_to_ffi(opt: &PerceptionOption) -> FfiPerceptionOption {
    FfiPerceptionOption {
        index: u32::try_from(opt.index).unwrap_or(0),
        label: sanitize_mobile_copy(&opt.label),
        mora_specs: opt
            .mora_specs
            .iter()
            .map(|(k, h, d)| FfiPitchMoraCell {
                kana: k.clone(),
                is_high: *h,
                drop_after: *d,
            })
            .collect(),
        is_correct: opt.is_correct,
    }
}

pub(crate) fn compute_semitone_bounds(
    reference: &[Option<f32>],
    user: &[Option<f32>],
) -> (f32, f32) {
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

pub(crate) fn speaking_eval_to_ffi(
    eval: &PracticeEvaluationResult,
    ab_replay_audio: Option<FfiDecodedAudioChunk>,
    rhythm_issues: &[kotodama_scoring::coaching::MoraRhythmIssue],
    rhythm_ratios: &[f32],
    loudness_warning: Option<String>,
) -> FfiSpeakingEvaluation {
    let pitch_accuracy_percent = eval.pitch_analysis.as_ref().map(|p| p.accuracy_percent());
    let pitch_error_percent = eval.breakdown.pitch_error_percent;
    let combined_score_percent = eval.breakdown.combined_score_percent;
    let passed = combined_score_percent >= 70.0;

    let mora_pitch = eval
        .pitch_analysis
        .as_ref()
        .and_then(|p| p.mora_pitch.as_ref());

    let mora_results = eval
        .mora_evaluation
        .as_ref()
        .map(|mora| {
            mora.attempts
                .iter()
                .enumerate()
                .map(|(idx, j)| {
                    let pitch_cmp = mora_pitch.and_then(|mp| mp.morae.get(idx));
                    let duration_ratio = rhythm_ratios.get(idx).copied();
                    let timing_feedback = rhythm_issues
                        .iter()
                        .find(|issue| issue.mora_index == idx)
                        .map(|issue| sanitize_mobile_copy(&issue.message));

                    FfiMoraResult {
                        expected_kana: j.expected_kana.clone(),
                        heard_kana: j.heard_kana.clone(),
                        confidence: j.confidence,
                        passed: j.is_correct(),
                        duration_ratio,
                        timing_feedback,
                        pitch_level_expected: pitch_cmp
                            .and_then(|c| c.canonical_pitch.or(c.reference_pitch))
                            .map(|l| l.label().to_string()),
                        pitch_level_heard: pitch_cmp
                            .and_then(|c| c.user_pitch)
                            .map(|l| l.label().to_string()),
                    }
                })
                .collect()
        })
        .unwrap_or_default();

    let (actual_timing_contour, aligned_contour) = match eval.pitch_analysis.as_ref() {
        Some(pitch) => {
            let (actual_min, actual_max) =
                compute_semitone_bounds(&pitch.reference_semitones, &pitch.user_semitones);
            let aligned_user = if pitch.aligned_user_semitones.is_empty() {
                pitch.user_semitones.clone()
            } else {
                pitch.aligned_user_semitones.clone()
            };
            let (aligned_min, aligned_max) =
                compute_semitone_bounds(&pitch.reference_semitones, &aligned_user);
            (
                FfiContourSeries {
                    reference_st: pitch.reference_semitones.clone(),
                    user_st: pitch.user_semitones.clone(),
                    min_st: actual_min,
                    max_st: actual_max,
                },
                FfiContourSeries {
                    reference_st: pitch.reference_semitones.clone(),
                    user_st: aligned_user,
                    min_st: aligned_min,
                    max_st: aligned_max,
                },
            )
        }
        None => (
            FfiContourSeries {
                reference_st: Vec::new(),
                user_st: Vec::new(),
                min_st: -6.0,
                max_st: 6.0,
            },
            FfiContourSeries {
                reference_st: Vec::new(),
                user_st: Vec::new(),
                min_st: -6.0,
                max_st: 6.0,
            },
        ),
    };

    let coaching_tips: Vec<String> = eval
        .coaching_cues
        .iter()
        .map(|s| sanitize_mobile_copy(s))
        .collect();

    FfiSpeakingEvaluation {
        combined_score_percent,
        mora_accuracy_percent: eval
            .mora_evaluation
            .as_ref()
            .map(|m| m.mora_accuracy_percent),
        pitch_accuracy_percent,
        pitch_error_percent,
        passed,
        mora_results,
        loudness_warning: loudness_warning.map(|w| sanitize_mobile_copy(&w)),
        coaching_tips,
        pitch_feedback_summary: mora_pitch.map(|mp| sanitize_mobile_copy(&mp.feedback_summary)),
        actual_timing_contour,
        aligned_contour,
        ab_replay_audio,
    }
}

pub(crate) fn dashboard_snapshot_to_ffi(snapshot: &DashboardSnapshot) -> FfiDashboardSnapshot {
    let profile = &snapshot.skill_profile;
    let (perc_passed, perc_attempts) = profile.perception_totals();
    let perc_accuracy = profile.perception_accuracy_percent();
    let listening_mastery = profile.category_mastery(SkillCategory::Perception);
    let pitch_mastery = profile.category_mastery(SkillCategory::PitchProduction);
    let rhythm_mastery = profile.category_mastery(SkillCategory::MoraRhythm);
    let sentence_ceiling = u32::try_from(profile.sentence_length_ceiling).unwrap_or(8);
    let ceiling_ratio = ((sentence_ceiling as f32 / LearnerSkillProfile::MAX_SENTENCE_CEILING as f32)
        * 100.0)
        .clamp(0.0, 100.0);

    let skill_bars = vec![
        FfiSkillMasteryBar {
            label: "Pitch Listening".to_string(),
            mastery_percent: listening_mastery,
            value_label: format!("{listening_mastery:.0}%"),
            detail: format_count_unit(perc_passed, "item passed", "items passed"),
        },
        FfiSkillMasteryBar {
            label: "Pitch Patterns".to_string(),
            mastery_percent: pitch_mastery,
            value_label: format!("{pitch_mastery:.0}%"),
            detail: "Heiban, Atamadaka, Nakadaka & Odaka".to_string(),
        },
        FfiSkillMasteryBar {
            label: "Mora Rhythm".to_string(),
            mastery_percent: rhythm_mastery,
            value_label: format!("{rhythm_mastery:.0}%"),
            detail: "Timing for っ, long vowels & steady volume".to_string(),
        },
        FfiSkillMasteryBar {
            label: "Max Sentence Length".to_string(),
            mastery_percent: ceiling_ratio,
            value_label: format_count_unit(sentence_ceiling, "mora", "morae"),
            detail: "Scales automatically as sentence accuracy rises".to_string(),
        },
    ];

    let daily_goal_lessons = match snapshot.streak.daily_goal {
        DailyGoal::Lessons(n) => n.max(1),
        _ => 1,
    };

    let streak_label = format_count_unit(snapshot.streak.current_streak_days, "day", "days");
    let today_progress_label = format!(
        "{} today",
        format_count_unit(snapshot.streak.lessons_completed_today, "lesson", "lessons")
    );

    let accuracy_series = snapshot
        .daily_series
        .iter()
        .map(|p| FfiAccuracyPoint {
            date_iso: p.date.format("%Y-%m-%d").to_string(),
            mora_accuracy: p.avg_mora_accuracy_percent,
            pitch_accuracy: p.avg_pitch_error_percent.map(|e| (100.0 - e).clamp(0.0, 100.0)),
        })
        .collect();

    let mut kana_mistakes: Vec<FfiKanaMistake> = snapshot
        .kana_stats
        .iter()
        .filter(|s| s.total_attempts > 0)
        .map(|s| FfiKanaMistake {
            kana: s.kana.clone(),
            accuracy_percent: s.accuracy_percent(),
            total_attempts: s.total_attempts,
            summary: s.format_breakdown(),
        })
        .collect();
    kana_mistakes.sort_by(|a, b| {
        a.accuracy_percent
            .total_cmp(&b.accuracy_percent)
            .then_with(|| b.total_attempts.cmp(&a.total_attempts))
    });
    kana_mistakes.truncate(12);

    FfiDashboardSnapshot {
        current_streak_days: snapshot.streak.current_streak_days,
        longest_streak_days: snapshot.streak.longest_streak_days,
        lessons_completed_today: snapshot.streak.lessons_completed_today,
        daily_goal_lessons,
        streak_label,
        today_progress_label,
        current_stage: stage_to_ffi(profile.current_learning_stage()),
        stage_unlock_hint: sanitize_mobile_copy(&profile.next_stage_unlock_hint()),
        production_unlocked: profile.is_production_unlocked(),
        placement_tested_out: profile.placement_tested_out,
        perception_passed_items: perc_passed,
        perception_total_attempts: perc_attempts,
        perception_accuracy_percent: perc_accuracy,
        sentence_length_ceiling: sentence_ceiling,
        skill_bars,
        overall_mora_accuracy_percent: snapshot.overall_mora_accuracy_percent,
        overall_pitch_accuracy_percent: snapshot
            .overall_pitch_error_percent
            .map(|e| (100.0 - e).clamp(0.0, 100.0)),
        total_reviews: snapshot.total_reviews,
        accuracy_series,
        kana_mistakes,
    }
}

pub(crate) fn today_local() -> chrono::NaiveDate {
    Local::now().date_naive()
}
