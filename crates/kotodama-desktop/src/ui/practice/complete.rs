// SPDX-License-Identifier: MPL-2.0

use iced::widget::{button, column, container, row, space, text};
use iced::{Alignment, Element, Length};

use kotodama_core::models::{
    DailyStreak, FocusedPracticeKind, LearnerSkillProfile, NavTab,
};

use super::state::LessonCompleteSummary;
use super::{format_elapsed_mm_ss, metric_pill, plural_word, render_learning_path_bar};
use crate::ui::Message;
use crate::ui::theme::{self, ThemeTokens};

pub(super) fn render_lesson_complete<'a>(
    summary: &'a LessonCompleteSummary,
    streak: &'a DailyStreak,
    skill_profile: &'a LearnerSkillProfile,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let (heading, subtitle) = if summary.is_placement_check {
        if summary.placement_passed {
            (
                "Placement Check Passed!".to_string(),
                format!(
                    "You scored {} / {} — Word Pronunciation is now unlocked.",
                    summary.placement_correct, summary.placement_total
                ),
            )
        } else {
            (
                "Placement Check Complete".to_string(),
                format!(
                    "You scored {} / {} (3 / 4 needed to unlock early). Keep sharpening your ear in Pitch Listening!",
                    summary.placement_correct, summary.placement_total
                ),
            )
        }
    } else {
        (
            "Lesson Complete!".to_string(),
            format!(
                "Finished {} — your skill progress and daily streak are updated.",
                summary.lesson_title
            ),
        )
    };

    let mut metrics = row![
        metric_pill(
            "Items Practiced",
            summary.items_completed.to_string(),
            colors.sage,
            colors,
        ),
        metric_pill(
            "Time",
            format_elapsed_mm_ss(summary.duration_ms),
            colors.text_primary,
            colors,
        ),
    ]
    .spacing(10);

    if summary.listening_total > 0 {
        let pct = (summary.listening_correct as f32 / summary.listening_total as f32) * 100.0;
        metrics = metrics.push(metric_pill(
            "Listening",
            format!(
                "{} / {} ({pct:.0}%)",
                summary.listening_correct, summary.listening_total
            ),
            colors.sage,
            colors,
        ));
    }
    if let Some(avg) = summary.speaking_score_avg {
        metrics = metrics.push(metric_pill(
            "Speaking Avg",
            format!("{avg:.0}%"),
            colors.coral_text,
            colors,
        ));
    }
    if let Some(mora) = summary.mora_accuracy_avg {
        metrics = metrics.push(metric_pill(
            "Mora Clarity",
            format!("{mora:.0}%"),
            colors.sage,
            colors,
        ));
    }
    if let Some(pitch_err) = summary.pitch_error_avg {
        let pitch_acc = (100.0 - pitch_err).clamp(0.0, 100.0);
        metrics = metrics.push(metric_pill(
            "Pitch Match",
            format!("{pitch_acc:.0}%"),
            colors.amber,
            colors,
        ));
    }

    let mut summary_col = column![
        text(heading).size(24).color(colors.sage),
        text(subtitle).size(14).color(colors.text_muted),
        metrics,
    ]
    .spacing(16);

    if !summary.pattern_accuracy.is_empty() {
        let mut breakdown_col = column![
            text("Accuracy by Pattern & Focus")
                .size(14)
                .color(colors.text_primary),
        ]
        .spacing(8);

        for (label, (passed, total)) in &summary.pattern_accuracy {
            let pct = if *total > 0 {
                (*passed as f32 / *total as f32) * 100.0
            } else {
                0.0
            };
            breakdown_col = breakdown_col.push(
                container(
                    row![
                        text(label).size(13).color(colors.text_primary),
                        space().width(Length::Fill),
                        text(format!("{passed} / {total} ({pct:.0}%)"))
                            .size(13)
                            .color(if pct >= 70.0 {
                                colors.sage
                            } else {
                                colors.amber
                            }),
                    ]
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([8, 12])
                .style(theme::muted_card_style),
            );
        }
        summary_col = summary_col.push(breakdown_col);
    }

    let streak_days = streak.current_streak_days as usize;
    summary_col = summary_col.push(
        text(format!(
            "Current streak: {streak_days} {} · Daily goal: {}",
            plural_word(streak_days, "day", "days"),
            streak.goal_progress_label()
        ))
        .size(13)
        .color(colors.text_primary),
    );

    let secondary_action = if summary.is_placement_check && !summary.placement_passed {
        button(text("Practice Pitch Listening").size(14))
            .padding([10, 16])
            .style(theme::primary_button_style)
            .on_press(Message::StartFocusedPractice(
                FocusedPracticeKind::PitchListening,
            ))
    } else {
        button(text("Start Next Lesson").size(14))
            .padding([10, 16])
            .style(theme::primary_button_style)
            .on_press(Message::StartDailyLesson)
    };

    summary_col = summary_col.push(
        row![
            secondary_action,
            button(text("Back to Practice").size(14))
                .padding([10, 16])
                .style(theme::secondary_button_style)
                .on_press(Message::PracticeEndSession),
            button(text("View Dashboard").size(14))
                .padding([10, 16])
                .style(theme::secondary_button_style)
                .on_press(Message::SelectTab(NavTab::Dashboard)),
        ]
        .spacing(10),
    );

    let summary_card = container(summary_col)
        .width(Length::Fill)
        .padding(24)
        .style(theme::card_style);

    let learning_path = render_learning_path_bar(skill_profile, colors);

    column![summary_card, learning_path]
        .spacing(18)
        .width(Length::Fill)
        .into()
}
