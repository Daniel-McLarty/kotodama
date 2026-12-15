// SPDX-License-Identifier: MPL-2.0

use iced::widget::{button, column, container, progress_bar, row, space, text};
use iced::{Alignment, Element, Length};

use kotodama_core::models::{
    DailyLessonPlan, DailyStreak, FocusedPracticeKind, LearnerSkillProfile, LessonGradingState,
    PlaybackSpeed, PracticeDeckStatus,
};

use super::{PracticeViewContext, plural_word, render_learning_path_bar, render_phoneme_model_banner, shortcut_chip};
use crate::ui::Message;
use crate::ui::theme::{self, ThemeTokens};

pub(super) fn render_lobby<'a>(
    ctx: &PracticeViewContext<'a>,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let learning_path = render_learning_path_bar(ctx.skill_profile, colors);
    let todays_lesson = render_todays_lesson_card(
        ctx.deck_info,
        ctx.streak,
        ctx.skill_profile,
        ctx.daily_lesson,
        ctx.is_deck_processing,
        colors,
    );
    let focused_card = render_focused_practice_card(ctx.deck_info, ctx.is_deck_processing, colors);
    let controls_card = render_controls_and_shortcuts_card(ctx, colors);

    let mut root = column![learning_path, todays_lesson];
    if let Some(banner) = render_phoneme_model_banner(ctx.phoneme_model_status, colors) {
        root = root.push(banner);
    }
    root.push(focused_card)
        .push(controls_card)
        .spacing(18)
        .width(Length::Fill)
        .into()
}

fn render_todays_lesson_card<'a>(
    deck_info: PracticeDeckStatus,
    streak: &'a DailyStreak,
    skill_profile: &'a LearnerSkillProfile,
    daily_lesson: Option<&'a DailyLessonPlan>,
    is_deck_processing: bool,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let stage_badge = if skill_profile.is_production_unlocked() {
        container(text("Speaking Unlocked").size(12).color(colors.sage))
            .padding([4, 10])
            .style(theme::badge_style(colors.sage_soft, colors.sage))
    } else {
        container(text("Listening Stage").size(12).color(colors.amber))
            .padding([4, 10])
            .style(theme::badge_style(colors.amber_soft, colors.amber))
    };

    let sentence_len_badge = container(
        text(format!(
            "Max Sentence Length: {} morae",
            skill_profile.sentence_length_ceiling
        ))
        .size(12)
        .color(colors.text_primary),
    )
    .padding([4, 10])
    .style(theme::badge_style(colors.card_muted, colors.border));

    let streak_days = streak.current_streak_days as usize;
    let mut body = column![
        row![
            column![
                text("Today's Lesson")
                    .size(22)
                    .color(colors.text_primary),
                text(format!(
                    "Daily Goal: {} · {} {} streak",
                    streak.goal_progress_label(),
                    streak_days,
                    plural_word(streak_days, "day", "days")
                ))
                .size(13)
                .color(colors.sage),
            ]
            .spacing(4),
            space().width(Length::Fill),
            sentence_len_badge,
            stage_badge,
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        progress_bar(0.0..=1.0, streak.goal_progress_ratio())
            .length(Length::Fill)
            .girth(8)
            .style(theme::progress_bar_style(if streak.is_daily_goal_met() {
                colors.sage
            } else {
                colors.coral
            })),
    ]
    .spacing(14);

    if let Some(plan) = daily_lesson {
        body = body.push(
            text(format!("Today's Focus: {}", plan.focus_label))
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
            let item_count = block.items.len();
            block_list = block_list.push(
                container(
                    row![
                        column![
                            text(&block.title).size(14).color(colors.text_primary),
                            text(format!(
                                "{item_count} {} · {}",
                                plural_word(item_count, "item", "items"),
                                block.subtitle
                            ))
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
            text("Preparing Today's Lesson from your deck...")
                .size(14)
                .color(colors.text_muted),
        );
    } else {
        body = body.push(
            text("Connect an Anki deck to build your daily listening and speaking lessons.")
                .size(14)
                .color(colors.text_muted),
        );
    }

    let mut actions = row![].spacing(10).align_y(Alignment::Center);
    if deck_info.has_deck {
        let mut start_btn = button(text("Start Today's Lesson").size(14))
            .padding([10, 20])
            .style(theme::primary_button_style);
        if !is_deck_processing {
            if daily_lesson.is_some() {
                start_btn = start_btn.on_press(Message::StartDailyLesson);
            } else {
                start_btn = start_btn.on_press(Message::LoadDailyLesson);
            }
        }
        actions = actions.push(start_btn);

        if !skill_profile.is_production_unlocked() && daily_lesson.is_some() {
            let mut placement_btn = button(text("Take Placement Check").size(14))
                .padding([10, 16])
                .style(theme::secondary_button_style);
            if !is_deck_processing {
                placement_btn = placement_btn.on_press(Message::StartPlacementCheck);
            }
            actions = actions.push(placement_btn);
        }
    } else {
        let mut setup_btn = button(text("Open Deck Setup").size(14))
            .padding([10, 18])
            .style(theme::primary_button_style);
        if !is_deck_processing {
            setup_btn = setup_btn.on_press(Message::OpenSetupModal);
        }
        actions = actions.push(setup_btn);
    }
    body = body.push(actions);

    container(body)
        .width(Length::Fill)
        .padding(20)
        .style(theme::card_style)
        .into()
}

fn render_focused_practice_card<'a>(
    deck_info: PracticeDeckStatus,
    is_deck_processing: bool,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let make_drill_button = |kind: FocusedPracticeKind| -> Element<'a, Message> {
        let mut btn = button(
            column![
                text(kind.label()).size(14).color(colors.text_primary),
                text(kind.description()).size(12).color(colors.text_muted),
            ]
            .spacing(4),
        )
        .width(Length::Fill)
        .padding(14)
        .style(theme::secondary_button_style);
        if deck_info.has_deck && !is_deck_processing {
            btn = btn.on_press(Message::StartFocusedPractice(kind));
        }
        btn.into()
    };

    let mut drills_col = column![].spacing(10);
    for chunk in FocusedPracticeKind::ALL.chunks(3) {
        let mut drills_row = row![].spacing(10).align_y(Alignment::Center);
        for &kind in chunk {
            drills_row = drills_row.push(make_drill_button(kind));
        }
        for _ in chunk.len()..3 {
            drills_row = drills_row.push(space().width(Length::Fill));
        }
        drills_col = drills_col.push(drills_row);
    }

    container(
        column![
            row![
                text("Focused Practice").size(18).color(colors.text_primary),
                space().width(Length::Fill),
                text("On-demand drills")
                    .size(12)
                    .color(colors.text_muted),
            ]
            .align_y(Alignment::Center),
            text("Choose a targeted drill anytime to sharpen listening, pitch patterns, mora rhythm, sentence flow, or tricky sounds.")
                .size(13)
                .color(colors.text_muted),
            drills_col,
        ]
        .spacing(12),
    )
    .width(Length::Fill)
    .padding(20)
    .style(theme::card_style)
    .into()
}

fn render_controls_and_shortcuts_card<'a>(
    ctx: &PracticeViewContext<'a>,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let deck_info = ctx.deck_info;
    let settings = ctx.settings;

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

    let mut status_row = row![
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
        status_row = status_row.push(
            container(
                text(format!("{} skipped", deck_info.excluded_card_count))
                    .size(12)
                    .color(colors.text_muted),
            )
            .padding([4, 10])
            .style(theme::badge_style(colors.card_muted, colors.border)),
        );
    }

    container(
        column![
            row![
                text("Quick Controls & Shortcuts")
                    .size(17)
                    .color(colors.text_primary),
                space().width(Length::Fill),
                status_row,
            ]
            .spacing(10)
            .align_y(Alignment::Center),
            row![
                shortcut_chip("Space", "Play audio", colors),
                shortcut_chip("1 – 4", "Pick listening choice", colors),
                shortcut_chip("R", "Record / stop (Speaking)", colors),
                shortcut_chip("T", "Play your take", colors),
            ]
            .spacing(10),
            row![
                shortcut_chip("Enter", "Continue step", colors),
                shortcut_chip("B", "Toggle Blind Mode", colors),
                shortcut_chip("S", "0.75x / 1.0x speed", colors),
                shortcut_chip("Esc", "Stop recording", colors),
            ]
            .spacing(10),
        ]
        .spacing(10),
    )
    .width(Length::Fill)
    .padding(18)
    .style(theme::card_style)
    .into()
}
