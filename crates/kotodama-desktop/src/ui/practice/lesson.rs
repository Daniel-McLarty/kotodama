// SPDX-License-Identifier: MPL-2.0

use iced::widget::{button, column, container, row, space, text};
use iced::{Alignment, Element, Length};

use kotodama_core::learn::find_micro_lesson;
use kotodama_core::models::{LessonBlock, LessonGradingState, LessonItem, PlaybackSpeed, ResolvedTheme};

use super::state::{ListeningQuizStepState, PracticeState, TeachingStepState};
use crate::ui::Message;
use crate::ui::theme::{self, ThemeTokens};
use crate::ui::widgets::pitch_shape::{PitchShapeCell, PitchShapeData, pitch_shape_card};

pub(super) fn render_lesson_header<'a>(
    state: &'a PracticeState,
    block: &'a LessonBlock,
    playback_speed: PlaybackSpeed,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let (badge_fg, badge_bg) = match block.grading_state {
        LessonGradingState::UngradedTeaching => (colors.sage, colors.sage_soft),
        LessonGradingState::UngradedWarmup => (colors.amber, colors.amber_soft),
        LessonGradingState::Graded => (colors.coral, colors.coral_soft),
    };

    let next_speed = playback_speed.toggled();
    let speed_short = if playback_speed == PlaybackSpeed::Slow {
        "0.75x"
    } else {
        "1.0x"
    };

    container(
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
            button(text(speed_short).size(12))
                .padding([5, 11])
                .style(theme::pill_button_style(
                    playback_speed == PlaybackSpeed::Slow
                ))
                .on_press(Message::SelectPlaybackSpeed(next_speed)),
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
    .style(theme::card_style)
    .into()
}

fn render_phrase_callout<'a>(
    phrase: &'a str,
    sentence: Option<&'a str>,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let mut col = column![
        row![
            text("Target phrase:")
                .size(12)
                .color(colors.text_muted),
            container(text(phrase).size(14).color(colors.coral_text))
                .padding([3, 10])
                .style(theme::badge_style(colors.coral_soft, colors.coral)),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(6);

    if let Some(sent) = sentence.filter(|s| !s.trim().is_empty()) {
        if let Some(idx) = sent.find(phrase) {
            let before = &sent[..idx];
            let after = &sent[idx + phrase.len()..];
            let mut line = row![].spacing(4).align_y(Alignment::Center);
            if !before.is_empty() {
                line = line.push(text(before).size(14).color(colors.text_muted));
            }
            line = line.push(
                container(text(phrase).size(14).color(colors.coral_text))
                    .padding([2, 8])
                    .style(theme::badge_style(colors.coral_soft, colors.coral)),
            );
            if !after.is_empty() {
                line = line.push(text(after).size(14).color(colors.text_muted));
            }
            col = col.push(line);
        } else {
            col = col.push(text(sent).size(13).color(colors.text_muted));
        }
    }

    container(col)
        .width(Length::Fill)
        .padding([10, 14])
        .style(theme::badge_style(colors.card_surface, colors.border))
        .into()
}

pub(super) fn render_teaching_step<'a>(
    state: &'a PracticeState,
    step: &'a TeachingStepState,
    block: &'a LessonBlock,
    item: &'a LessonItem,
    playback_speed: PlaybackSpeed,
    resolved_theme: ResolvedTheme,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let header = render_lesson_header(state, block, playback_speed, colors);

    let micro_summary = block
        .micro_lesson_id
        .as_deref()
        .and_then(find_micro_lesson);
    let mut guide_col = column![].spacing(8);
    if let Some(lesson) = micro_summary {
        guide_col = guide_col.push(
            row![
                column![
                    text(format!("Guide {}: {}", lesson.number, lesson.title))
                        .size(17)
                        .color(colors.text_primary),
                    text(lesson.summary).size(13).color(colors.text_muted),
                ]
                .spacing(4)
                .width(Length::Fill),
                button(text("Read Full Guide in Learn").size(12))
                    .padding([7, 12])
                    .style(theme::secondary_button_style)
                    .on_press(Message::OpenLessonGuide(lesson.id.to_string())),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        );
    }

    let play_label = if step.is_playing_reference {
        "Playing Native Recording..."
    } else {
        "Listen to Recording (Space)"
    };
    let mut play_btn = button(text(play_label).size(14))
        .padding([10, 18])
        .style(theme::secondary_button_style);
    if !step.is_playing_reference {
        play_btn = play_btn.on_press(Message::PracticePlayReference);
    }

    let mut example_col = column![
        text(&item.card.word).size(32).color(colors.text_primary),
    ]
    .spacing(12);

    if let Some(info) = &item.teaching {
        example_col = example_col.push(
            container(text(&info.pattern_label).size(13).color(colors.coral_text))
                .padding([5, 12])
                .style(theme::badge_style(colors.coral_soft, colors.coral)),
        );

        if let Some(phrase) = info.highlighted_phrase.as_deref() {
            example_col = example_col.push(render_phrase_callout(
                phrase,
                info.sentence_context.as_deref(),
                colors,
            ));
        }

        let shape = PitchShapeData {
            word: None,
            morae: info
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
        example_col = example_col.push(pitch_shape_card(shape, resolved_theme));

        example_col = example_col.push(
            container(
                column![
                    text("What to Listen For")
                        .size(12)
                        .color(colors.sage),
                    text(&info.listening_tip)
                        .size(14)
                        .color(colors.text_primary),
                ]
                .spacing(4),
            )
            .width(Length::Fill)
            .padding(12)
            .style(theme::badge_style(colors.sage_soft, colors.border)),
        );
    } else {
        example_col = example_col.push(text(&item.card.kana).size(18).color(colors.sage));
    }

    if let Some(err) = &step.reference_audio_error {
        example_col = example_col.push(
            text(format!("Audio note: {err}"))
                .size(12)
                .color(colors.amber),
        );
    } else if step.is_decoding_reference {
        example_col = example_col.push(
            text("Loading recording...")
                .size(12)
                .color(colors.text_muted),
        );
    }

    let example_card = container(example_col)
        .width(Length::Fill)
        .padding(18)
        .style(theme::muted_card_style);

    let teaching_card = container(
        column![
            guide_col,
            example_card,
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

    column![header, teaching_card]
        .spacing(16)
        .width(Length::Fill)
        .into()
}

pub(super) fn render_listening_quiz_step<'a>(
    state: &'a PracticeState,
    step: &'a ListeningQuizStepState,
    block: &'a LessonBlock,
    item: &'a LessonItem,
    playback_speed: PlaybackSpeed,
    resolved_theme: ResolvedTheme,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let header = render_lesson_header(state, block, playback_speed, colors);

    let Some(question) = &item.perception else {
        return column![header]
            .spacing(16)
            .width(Length::Fill)
            .into();
    };

    let play_label = if step.is_playing_reference {
        "Playing Native Audio..."
    } else {
        "Listen to Audio (Space)"
    };
    let mut play_btn = button(text(play_label).size(14))
        .padding([10, 18])
        .style(theme::secondary_button_style);
    if !step.is_playing_reference {
        play_btn = play_btn.on_press(Message::PracticePlayReference);
    }

    let selected_idx = step.selected_option;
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
        let diagram = pitch_shape_card(shape, resolved_theme);
        let is_selected = selected_idx == Some(opt.index);
        let status_text = if selected_idx.is_some() {
            if opt.is_correct {
                "✓ Correct Pattern"
            } else if is_selected {
                "✗ Not quite"
            } else {
                ""
            }
        } else {
            ""
        };

        let mut opt_btn = button(
            row![
                container(
                    text(format!("{}", opt.index + 1))
                        .size(14)
                        .color(colors.text_primary),
                )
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
                    "Phrase Pitch Listening"
                } else {
                    "Word Pitch Listening"
                })
                .size(16)
                .color(colors.text_muted),
                text(
                    question
                        .highlighted_phrase
                        .as_deref()
                        .unwrap_or(question.word.as_str())
                )
                .size(28)
                .color(colors.text_primary),
            ]
            .spacing(4),
            space().width(Length::Fill),
            play_btn,
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(14);

    if let Some(phrase) = question.highlighted_phrase.as_deref() {
        card_col = card_col.push(render_phrase_callout(
            phrase,
            question.sentence_context.as_deref(),
            colors,
        ));
    }

    card_col = card_col.push(choices_col);

    if let Some(err) = &step.reference_audio_error {
        card_col = card_col.push(
            text(format!("Audio note: {err}"))
                .size(12)
                .color(colors.amber),
        );
    }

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

    column![header, perception_card]
        .spacing(16)
        .width(Length::Fill)
        .into()
}
