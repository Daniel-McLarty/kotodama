// SPDX-License-Identifier: MPL-2.0

use iced::widget::{
    Column, button, canvas, column, container, progress_bar, row, space, text, toggler,
};
use iced::{Alignment, Element, Length};

use kotodama_core::models::{
    AccentDropDiagnosis, AnkiCard, AppSettings, DailyStreak, LessonBlock, LessonGradingState,
    LessonItem, MoraChipTone, MoraJudgement, MoraPitchAnalysis, MoraTargetResolution, PitchLevel,
    PitchTransition, PlaybackSpeed, PracticeMicViewState, PracticeTargetClip, PronunciationHazard,
    ResolvedTheme,
};
use kotodama_core::scoring::card_targets::resolve_card_mora_target;
use kotodama_core::scoring::mora::{mora_equivalence_rule, segment_kana_into_morae};

use super::contour::{PitchContourProgram, PitchContourTimingMode};
use super::state::{PracticeState, SpeakingStepState};
use super::{
    PracticeViewContext, format_elapsed_mm_ss, metric_pill, plural_word,
    render_phoneme_model_banner,
};
use crate::ui::{Message, MicMeterProgram, theme::{self, ThemeTokens}};

pub(super) fn render_speaking_step<'a>(
    ctx: &PracticeViewContext<'a>,
    step: &'a SpeakingStepState,
    block: &'a LessonBlock,
    item: &'a LessonItem,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let header = render_speaking_header(ctx.state, block, ctx.settings, ctx.streak, colors);
    let prompt = render_prompt_card(step, &item.card, ctx.settings, colors);
    let feedback_panels = render_feedback_panels(
        step,
        &item.card,
        ctx.state.shadow_auto_record,
        ctx.state.pitch_contour_timing_mode,
        ctx.resolved_theme,
        colors,
    );
    let capture_bar =
        render_capture_bar(step, ctx.settings, ctx.mic_state, ctx.resolved_theme, colors);
    let result_bar = render_result_and_continue_bar(step, block, colors);

    let shortcut_strip = container(
        text("Shortcuts: Space Play native · R Record / Stop · T Play your take · Enter Continue · B Blind Mode · S 0.75x / 1.0x · Esc Stop")
            .size(12)
            .color(colors.text_muted),
    )
    .width(Length::Fill)
    .padding([8, 14])
    .style(theme::muted_card_style);

    let mut col = column![header];
    if let Some(banner) = render_phoneme_model_banner(ctx.phoneme_model_status, colors) {
        col = col.push(banner);
    }
    col.push(prompt)
        .push(feedback_panels)
        .push(capture_bar)
        .push(result_bar)
        .push(shortcut_strip)
        .spacing(16)
        .width(Length::Fill)
        .into()
}

fn render_speaking_header<'a>(
    state: &'a PracticeState,
    block: &'a LessonBlock,
    settings: &'a AppSettings,
    streak: &'a DailyStreak,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let (badge_fg, badge_bg) = match block.grading_state {
        LessonGradingState::UngradedTeaching => (colors.sage, colors.sage_soft),
        LessonGradingState::UngradedWarmup => (colors.amber, colors.amber_soft),
        LessonGradingState::Graded => (colors.coral, colors.coral_soft),
    };

    let next_speed = settings.playback_speed.toggled();
    let speed_short = if settings.playback_speed == PlaybackSpeed::Slow {
        "0.75x"
    } else {
        "1.0x"
    };
    let elapsed_label = format_elapsed_mm_ss(state.session_elapsed_ms);
    let effective_minutes = state.effective_today_minutes(streak.minutes_practiced_today);
    let goal_ratio = streak.goal_progress_ratio_with_minutes(effective_minutes);
    let goal_text = streak.goal_progress_label_with_minutes(effective_minutes);

    container(
        column![
            row![
                column![
                    text(format!(
                        "Step {} of {} · {}",
                        state.lesson_block_index + 1,
                        state.lesson_blocks.len(),
                        block.title
                    ))
                    .size(16)
                    .color(colors.text_primary),
                    text(format!(
                        "Item {} of {} · {}",
                        state.lesson_item_index + 1,
                        block.items.len(),
                        block.subtitle
                    ))
                    .size(12)
                    .color(colors.text_muted),
                ]
                .spacing(3),
                space().width(Length::Fill),
                container(text(format!("Time {elapsed_label}")).size(12).color(colors.text_muted))
                    .padding([5, 10])
                    .style(theme::badge_style(colors.card_muted, colors.border)),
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
                container(text(block.grading_state.badge()).size(12).color(badge_fg))
                    .padding([5, 12])
                    .style(theme::badge_style(badge_bg, badge_fg)),
                button(text("Exit Lesson").size(12))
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
    step: &'a SpeakingStepState,
    card: &'a AnkiCard,
    settings: &'a AppSettings,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let mut badges = row![
        container(text(&card.deck_name).size(12).color(colors.text_primary))
            .padding([4, 10])
            .style(theme::badge_style(colors.card_muted, colors.border)),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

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
    if has_sentence_audio && !step.is_sentence_shadowing {
        badges = badges.push(space().width(Length::Fill));
        for clip in [PracticeTargetClip::Word, PracticeTargetClip::Sentence] {
            let selected = step.target_clip == clip;
            badges = badges.push(
                button(text(clip.label()).size(12))
                    .padding([5, 12])
                    .style(theme::pill_button_style(selected))
                    .on_press(Message::PracticeSelectTargetClip(clip)),
            );
        }
    }

    let mut body = column![badges].spacing(12);

    if settings.blind_mode && !step.text_revealed {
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

    if let Some(ref_err) = &step.reference_audio_error {
        body = body.push(
            container(text(format!("Reference audio note: {ref_err}")).size(12).color(colors.amber))
                .width(Length::Fill)
                .padding([8, 12])
                .style(theme::gigo_banner_style),
        );
    } else if step.is_decoding_reference {
        body = body.push(
            text("Loading reference audio and pitch curve...")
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

fn render_feedback_panels<'a>(
    step: &'a SpeakingStepState,
    card: &'a AnkiCard,
    shadow_auto_record: bool,
    timing_mode: PitchContourTimingMode,
    resolved_theme: ResolvedTheme,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let mut stack_col = column![].spacing(14).width(Length::Fill);

    if step.is_sentence_shadowing {
        let mut controls_col = column![
            row![
                text("Sentence Shadowing")
                    .size(17)
                    .color(colors.text_primary),
                space().width(Length::Fill),
                toggler(shadow_auto_record)
                    .label("Auto-record after 3-2-1")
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

        if step.awaiting_shadow_countdown {
            controls_col = controls_col.push(
                container(
                    text("Listening to native sentence — 3-2-1 countdown starts right as playback ends.")
                        .size(13)
                        .color(colors.sage),
                )
                .width(Length::Fill)
                .padding(12)
                .style(theme::muted_card_style),
            );
        } else if let Some(countdown) = step.countdown {
            controls_col = controls_col.push(
                container(
                    row![
                        column![
                            text(format!("Get ready to speak... {}", countdown.beats_remaining))
                                .size(22)
                                .color(colors.coral_text),
                            text("Speak smoothly at the same pace as the native recording.")
                                .size(12)
                                .color(colors.text_muted),
                        ]
                        .spacing(4),
                        space().width(Length::Fill),
                        button(text("Cancel").size(12))
                            .padding([6, 12])
                            .style(theme::secondary_button_style)
                            .on_press(Message::PracticeKeyShortcut(
                                kotodama_core::models::PracticeShortcutAction::CancelActive
                            )),
                    ]
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding(14)
                .style(theme::badge_style(colors.coral_soft, colors.coral)),
            );
        }

        stack_col = stack_col.push(
            container(controls_col)
                .width(Length::Fill)
                .padding(16)
                .style(theme::card_style),
        );
    }

    stack_col = stack_col.push(render_pitch_panel(step, timing_mode, resolved_theme, colors));
    stack_col = stack_col.push(render_mora_panel(step, card, colors));
    stack_col.into()
}

pub(crate) fn render_pitch_panel<'a>(
    step: &'a SpeakingStepState,
    timing_mode: PitchContourTimingMode,
    resolved_theme: ResolvedTheme,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let pitch_analysis = step
        .last_evaluation
        .as_ref()
        .and_then(|eval| eval.pitch_analysis.as_ref());

    let empty_slice: &[Option<f32>] = &[];
    let (ref_semitones, ref_median_label) = match pitch_analysis {
        Some(analysis) => (
            analysis.reference_semitones.as_slice(),
            format!("Native ({:.0} Hz)", analysis.reference_median_hz),
        ),
        None => match &step.reference_contour {
            Some(preview) => (
                preview.semitones.as_slice(),
                format!("Native ({:.0} Hz)", preview.median_hz),
            ),
            None => (empty_slice, "Native".to_string()),
        },
    };
    let (user_semitones, user_median_label) = match pitch_analysis {
        Some(analysis) => {
            let contour = match timing_mode {
                PitchContourTimingMode::ActualTiming => analysis.user_semitones.as_slice(),
                PitchContourTimingMode::AlignedToNative => {
                    if !analysis.aligned_user_semitones.is_empty() {
                        analysis.aligned_user_semitones.as_slice()
                    } else {
                        analysis.user_semitones.as_slice()
                    }
                }
            };
            (
                contour,
                format!("Your Take ({:.0} Hz)", analysis.user_median_hz),
            )
        }
        None => (empty_slice, "Your Take (pending)".to_string()),
    };

    let timing_hint = match timing_mode {
        PitchContourTimingMode::ActualTiming => "Real duration from speech start",
        PitchContourTimingMode::AlignedToNative => "Time-matched to native curve",
    };
    let timing_toggle_row = row![
        text("Timing:").size(12).color(colors.text_muted),
        button(text(PitchContourTimingMode::ActualTiming.label()).size(12))
            .padding([4, 10])
            .style(theme::pill_button_style(
                timing_mode == PitchContourTimingMode::ActualTiming
            ))
            .on_press(Message::PracticeSetPitchContourTimingMode(
                PitchContourTimingMode::ActualTiming
            )),
        button(text(PitchContourTimingMode::AlignedToNative.label()).size(12))
            .padding([4, 10])
            .style(theme::pill_button_style(
                timing_mode == PitchContourTimingMode::AlignedToNative
            ))
            .on_press(Message::PracticeSetPitchContourTimingMode(
                PitchContourTimingMode::AlignedToNative
            )),
        space().width(Length::Fill),
        text(timing_hint).size(11).color(colors.text_muted),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let mut content = column![
        row![
            text("Live Pitch Contour")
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
        timing_toggle_row,
        canvas(PitchContourProgram {
            reference_semitones: ref_semitones,
            user_semitones,
            timing_mode,
            resolved_theme,
        })
        .width(Length::Fill)
        .height(210),
    ]
    .spacing(12);

    if let Some(analysis) = pitch_analysis {
        let mut metrics = row![
            metric_pill(
                "Pitch Accuracy",
                format!("{:.1}%", analysis.accuracy_percent()),
                colors.sage,
                colors,
            ),
            metric_pill(
                "Pitch Difference",
                format!("{:.1}%", analysis.pitch_error_percent),
                colors.coral_text,
                colors,
            ),
            metric_pill(
                "Shape Distance",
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
                "Mora Pitch Match",
                format!("{:.0}%", mora_pitch.transition_accuracy_percent),
                trans_color,
                colors,
            ));
        }

        content = content.push(metrics);

        if let Some(mora_pitch) = &analysis.mora_pitch {
            content = content.push(render_mora_pitch_feedback(mora_pitch, colors));
        }

        if let Some(eval) = step.last_evaluation.as_ref()
            && !eval.coaching_cues.is_empty()
        {
            let cues_col = eval.coaching_cues.iter().fold(
                column![text("Coaching Tips").size(12).color(colors.text_muted)].spacing(4),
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
                text("Beat-by-Beat Pitch Feedback")
                    .size(14)
                    .color(colors.text_primary),
                space().width(Length::Fill),
                text(format!(
                    "{:.0}% matched",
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

fn render_mora_panel<'a>(
    step: &'a SpeakingStepState,
    card: &'a AnkiCard,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let attempts = step
        .last_evaluation
        .as_ref()
        .and_then(|eval| eval.mora_evaluation.as_ref())
        .map(|m| m.attempts.as_slice());
    let (morae, scope_label, info_note, has_text_target) =
        resolve_display_morae_and_note(card, step.target_clip, attempts);

    let mut content = column![
        row![
            text("Mora Clarity Feedback")
                .size(17)
                .color(colors.text_primary),
            space().width(Length::Fill),
            text(
                if let Some(eval) =
                    step.last_evaluation.as_ref().and_then(|e| e.mora_evaluation.as_ref())
                {
                    format!("{scope_label} · Clarity: {:.0}%", eval.mora_accuracy_percent)
                } else if !morae.is_empty() {
                    format!(
                        "{scope_label} · {} {} · Click a mora for pronunciation notes",
                        morae.len(),
                        plural_word(morae.len(), "mora", "morae")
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
            step.selected_mora_index,
            colors,
        ));
    }

    if let Some(selected_idx) = step.selected_mora_index
        && let Some(kana_chip) = morae.get(selected_idx)
    {
        let rule = mora_equivalence_rule(kana_chip);
        let realization_text = if rule.valid_realizations.is_empty() {
            "Standard Japanese pronunciation.".to_string()
        } else {
            rule.valid_realizations
                .iter()
                .map(|r| format!("{} ({})", r.ipa, r.label))
                .collect::<Vec<_>>()
                .join(" · ")
        };
        let devoicing_note = if rule.allows_vowel_devoicing {
            " · Whispered vowels are accepted when the consonant holds the full beat."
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
                    text(format!("Sound Guide: {kana_chip}{equiv_note}"))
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

    if let Some(mora_eval) = step
        .last_evaluation
        .as_ref()
        .and_then(|eval| eval.mora_evaluation.as_ref())
        && !mora_eval.accepted_allophone_notes.is_empty()
    {
        content = content.push(
            container(
                text(format!(
                    "Accepted natural variants: {}",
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

    content = maybe_push_heard_phonemes(content, step, colors);

    container(content)
        .width(Length::Fill)
        .padding(18)
        .style(theme::card_style)
        .into()
}

fn render_capture_bar<'a>(
    step: &'a SpeakingStepState,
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
                        "Recording · {:.1}s",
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

    let play_ref_label = if step.is_playing_reference {
        "Playing Native..."
    } else {
        "Play Native (Space)"
    };
    let mut play_ref_btn = button(text(play_ref_label).size(14))
        .padding([10, 16])
        .style(theme::secondary_button_style);
    if !step.is_playing_reference && !mic_state.is_recording {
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

    let take_label = if step.is_playing_user_take {
        "Playing Your Take..."
    } else {
        "Play Your Take (T)"
    };
    let mut play_take_btn = button(text(take_label).size(14))
        .padding([10, 16])
        .style(theme::secondary_button_style);
    if step.last_take.is_some() && !step.is_playing_user_take && !mic_state.is_recording {
        play_take_btn = play_take_btn.on_press(Message::PracticePlayUserTake);
    }

    let mut ab_btn = button(
        text(if step.ab_playback_active {
            "Playing A/B..."
        } else {
            "Compare Native & Yours"
        })
        .size(13),
    )
    .padding([10, 14])
    .style(theme::secondary_button_style);
    if step.last_take.is_some()
        && step.reference_audio.is_some()
        && !step.ab_playback_active
        && !mic_state.is_recording
    {
        ab_btn = ab_btn.on_press(Message::PracticePlayAbComparison);
    }

    let skip_btn = button(text("Skip Item").size(13))
        .padding([10, 14])
        .style(theme::secondary_button_style)
        .on_press(Message::AdvanceLessonItem);

    let status_text = if step.is_scoring {
        "Checking pronunciation and pitch contour...".to_string()
    } else if let Some(take) = &step.last_take {
        format!(
            "Last take: {:.1}s speech · {}",
            take.trimmed_audio.duration_ms() as f32 / 1000.0,
            take.stop_reason.label()
        )
    } else {
        String::new()
    };

    body = body.push(
        row![
            play_ref_btn,
            record_btn,
            play_take_btn,
            ab_btn,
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

fn render_result_and_continue_bar<'a>(
    step: &'a SpeakingStepState,
    block: &'a LessonBlock,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let mut body = column![].spacing(10);
    if step.ab_playback_active {
        body = body.push(
            text("Playing comparison: Native recording, then your take...")
                .size(13)
                .color(colors.amber),
        );
    }

    if let Some(eval) = &step.last_evaluation {
        let is_warmup = block.grading_state == LessonGradingState::UngradedWarmup;
        let headline = if is_warmup {
            format!(
                "Warmup Take: {:.0}% (Ungraded)",
                eval.breakdown.combined_score_percent
            )
        } else {
            format!("Score: {:.0}%", eval.breakdown.combined_score_percent)
        };
        let encouragement = if is_warmup {
            "Mic and voice warmed up. Continue when you're ready."
        } else if eval.breakdown.combined_score_percent >= 70.0 {
            "Nice work — steady rhythm and pitch!"
        } else {
            "Listen to the native recording and your take back-to-back, then retry or continue."
        };
        body = body.push(
            row![
                column![
                    text(headline).size(15).color(colors.text_primary),
                    text(encouragement).size(12).color(colors.sage),
                ]
                .spacing(2),
                space().width(Length::Fill),
                button(text("Continue (Enter) →").size(14))
                    .padding([10, 18])
                    .style(theme::primary_button_style)
                    .on_press(Message::AdvanceLessonItem),
            ]
            .align_y(Alignment::Center),
        );
    } else {
        body = body.push(
            row![
                text("Press R to record your take, or skip to move on.")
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

    container(body)
        .width(Length::Fill)
        .padding(16)
        .style(theme::card_style)
        .into()
}

fn resolve_display_morae_and_note(
    card: &AnkiCard,
    clip: PracticeTargetClip,
    attempts: Option<&[MoraJudgement]>,
) -> (Vec<String>, &'static str, Option<&'static str>, bool) {
    match resolve_card_mora_target(card, clip) {
        MoraTargetResolution::Ready {
            kana,
            is_sentence,
            canonical,
        } => {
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
                    "Sentence",
                    Some("Sentence sounds matched directly from the native recording."),
                    false,
                )
            } else {
                (
                    Vec::new(),
                    "Sentence",
                    Some("Sentence sounds will be matched from the native recording when you speak."),
                    false,
                )
            }
        }
    }
}

fn maybe_push_heard_phonemes<'a>(
    col: Column<'a, Message>,
    step: &'a SpeakingStepState,
    colors: &'static ThemeTokens,
) -> Column<'a, Message> {
    if let Some(mora_eval) = step
        .last_evaluation
        .as_ref()
        .and_then(|eval| eval.mora_evaluation.as_ref())
        && !mora_eval.recognized_phonemes.is_empty()
    {
        col.push(
            text(format!(
                "Heard sounds: {}",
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
        return text("No kana reading found on this card.")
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
