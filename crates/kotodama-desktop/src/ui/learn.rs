// SPDX-License-Identifier: MPL-2.0

//! Learn & Phonetics Reference sidebar view housing the 6 micro-lessons and interactive mora chart.

use iced::widget::{button, column, container, row, scrollable, text};
use iced::{Alignment, Element, Length};

use kotodama_core::learn::{
    all_micro_lessons, find_deck_examples_for_lesson, find_deck_examples_for_mora,
    find_micro_lesson, find_mora_entry, mora_entries_by_category,
};
use kotodama_core::models::{
    AnkiCard, DeckAudioExample, MoraChartCategory, MoraReferenceEntry, ResolvedTheme,
};

use super::messages::Message;
use super::theme::{self, ThemeTokens};
use super::widgets::pitch_shape::{PitchShapeData, pitch_shape_card};

/// Sub-tab inside the Learn view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LearnSubTab {
    #[default]
    MicroLessons,
    MoraChart,
}

impl LearnSubTab {
    pub const ALL: [Self; 2] = [Self::MicroLessons, Self::MoraChart];

    pub const fn label(self) -> &'static str {
        match self {
            Self::MicroLessons => "Phonetics Micro-Lessons",
            Self::MoraChart => "Mora Pronunciation Chart",
        }
    }
}

/// Borrowed view context for rendering the Learn view.
pub struct LearnViewContext<'a> {
    pub resolved_theme: ResolvedTheme,
    pub sub_tab: LearnSubTab,
    pub selected_lesson_id: &'static str,
    pub selected_mora_category: MoraChartCategory,
    pub selected_mora_kana: &'static str,
    pub cards: &'a [AnkiCard],
    pub has_media_dir: bool,
    pub is_playing_audio: bool,
}

/// Renders the Learn sidebar view.
pub fn view<'a>(ctx: LearnViewContext<'a>) -> Element<'a, Message> {
    let colors = theme::tokens(ctx.resolved_theme);

    let sub_tabs = LearnSubTab::ALL.iter().fold(row![].spacing(10), |r, &tab| {
        let active = ctx.sub_tab == tab;
        r.push(
            button(text(tab.label()).size(14))
                .padding([9, 16])
                .style(theme::pill_button_style(active))
                .on_press(Message::SelectLearnSubTab(tab)),
        )
    });

    let body = match ctx.sub_tab {
        LearnSubTab::MicroLessons => render_micro_lessons(&ctx, *colors),
        LearnSubTab::MoraChart => render_mora_chart(&ctx, *colors),
    };

    scrollable(column![sub_tabs, body].spacing(16).width(Length::Fill))
        .height(Length::Fill)
        .into()
}

fn render_micro_lessons<'a>(ctx: &LearnViewContext<'a>, colors: ThemeTokens) -> Element<'a, Message> {
    let lessons = all_micro_lessons();
    let active_lesson = find_micro_lesson(ctx.selected_lesson_id).unwrap_or(&lessons[0]);

    let selector_pills = lessons.iter().fold(column![].spacing(8), |col, lesson| {
        let active = lesson.id == active_lesson.id;
        let label = format!("{}. {}", lesson.number, lesson.title);
        col.push(
            button(
                column![
                    text(label).size(13).color(if active {
                        colors.coral_text
                    } else {
                        colors.text_primary
                    }),
                    text(lesson.subtitle).size(11).color(colors.text_muted),
                ]
                .spacing(2),
            )
            .width(Length::Fill)
            .padding([10, 12])
            .style(theme::nav_button_style(active))
            .on_press(Message::SelectLearnLesson(lesson.id)),
        )
    });

    let left_rail = container(
        column![
            text("Curriculum Guides").size(14).color(colors.text_primary),
            selector_pills
        ]
        .spacing(10),
    )
    .width(Length::Fixed(280.0))
    .padding(14)
    .style(theme::card_style);

    let mut sections_col = column![].spacing(16);
    for section in active_lesson.sections {
        let mut rules_col = column![].spacing(8);
        for rule in section.rules {
            rules_col = rules_col.push(
                container(
                    column![
                        text(rule.title).size(13).color(colors.coral_text),
                        text(rule.detail).size(13).color(colors.text_primary),
                    ]
                    .spacing(3),
                )
                .width(Length::Fill)
                .padding([10, 12])
                .style(theme::badge_style(colors.coral_soft, colors.border)),
            );
        }

        let mut diagrams_row = row![].spacing(12);
        for diagram in section.diagrams {
            diagrams_row = diagrams_row.push(pitch_shape_card(
                PitchShapeData::from_spec(diagram),
                ctx.resolved_theme,
            ));
        }

        let section_card = container(
            column![
                text(section.heading).size(16).color(colors.text_primary),
                text(section.body).size(13).color(colors.text_muted),
                rules_col,
                scrollable(diagrams_row).direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::new().width(6).scroller_width(6),
                )),
            ]
            .spacing(10),
        )
        .width(Length::Fill)
        .padding(16)
        .style(theme::card_style);

        sections_col = sections_col.push(section_card);
    }

    let examples = find_deck_examples_for_lesson(ctx.cards, active_lesson, 4);
    let examples_card = render_deck_examples_card(
        "Matching Examples From Your Anki Deck",
        &examples,
        ctx.has_media_dir,
        ctx.is_playing_audio,
        colors,
    );

    let detail_col = column![
        container(
            column![
                row![
                    container(
                        text(format!("Lesson {}", active_lesson.number))
                            .size(11)
                            .color(colors.coral_text)
                    )
                    .padding([3, 9])
                    .style(theme::badge_style(colors.coral_soft, colors.border)),
                    text(active_lesson.subtitle).size(12).color(colors.text_muted),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
                text(active_lesson.title).size(22).color(colors.text_primary),
                text(active_lesson.summary).size(13).color(colors.text_muted),
            ]
            .spacing(6),
        )
        .width(Length::Fill)
        .padding(18)
        .style(theme::card_style),
        sections_col,
        examples_card,
    ]
    .spacing(14)
    .width(Length::Fill);

    row![left_rail, detail_col]
        .spacing(16)
        .align_y(Alignment::Start)
        .into()
}

fn render_mora_chart<'a>(ctx: &LearnViewContext<'a>, colors: ThemeTokens) -> Element<'a, Message> {
    let category_tabs = MoraChartCategory::ALL
        .iter()
        .fold(row![].spacing(8), |r, &cat| {
            let active = ctx.selected_mora_category == cat;
            r.push(
                button(text(cat.label()).size(12))
                    .padding([7, 12])
                    .style(theme::pill_button_style(active))
                    .on_press(Message::SelectLearnMoraCategory(cat)),
            )
        });

    let entries = mora_entries_by_category(ctx.selected_mora_category);
    let cols_per_row = match ctx.selected_mora_category {
        MoraChartCategory::Gojuon | MoraChartCategory::DakutenHandakuten => 5,
        MoraChartCategory::Yoon | MoraChartCategory::SpecialMorae => 3,
    };

    let mut grid = column![].spacing(8);
    let mut current_row = row![].spacing(8);
    let mut current_row_label: Option<&'static str> = None;
    let mut count_in_row = 0usize;

    for entry in &entries {
        let row_changed = current_row_label.is_some_and(|prev| prev != entry.row_label);
        if row_changed || count_in_row >= cols_per_row {
            grid = grid.push(current_row);
            current_row = row![].spacing(8);
            count_in_row = 0;
        }
        current_row_label = Some(entry.row_label);

        let selected = entry.kana == ctx.selected_mora_kana;
        current_row = current_row.push(
            button(
                column![
                    text(entry.kana).size(19).color(if selected {
                        colors.coral_text
                    } else {
                        colors.text_primary
                    }),
                    text(entry.romaji).size(11).color(colors.text_muted),
                ]
                .align_x(Alignment::Center)
                .spacing(2),
            )
            .width(Length::Fixed(64.0))
            .padding([8, 6])
            .style(theme::pill_button_style(selected))
            .on_press(Message::SelectLearnMora(entry.kana)),
        );
        count_in_row += 1;
    }
    if count_in_row > 0 {
        grid = grid.push(current_row);
    }

    let chart_card = container(
        column![
            category_tabs,
            text("Tap any mora to inspect IPA, articulation mechanics, native allophones, and deck audio examples.")
                .size(12)
                .color(colors.text_muted),
            grid,
        ]
        .spacing(12),
    )
    .width(Length::FillPortion(3))
    .padding(16)
    .style(theme::card_style);

    let selected_entry = find_mora_entry(ctx.selected_mora_kana)
        .or_else(|| entries.first().copied())
        .unwrap_or(&kotodama_core::learn::MORA_CHART[0]);
    let inspector = render_mora_inspector(
        selected_entry,
        ctx.cards,
        ctx.has_media_dir,
        ctx.is_playing_audio,
        colors,
    );

    row![chart_card, inspector]
        .spacing(16)
        .align_y(Alignment::Start)
        .into()
}

fn render_mora_inspector<'a>(
    entry: &MoraReferenceEntry,
    cards: &'a [AnkiCard],
    has_media_dir: bool,
    is_playing_audio: bool,
    colors: ThemeTokens,
) -> Element<'a, Message> {
    let mut info = column![
        row![
            text(format!("{} / {}", entry.kana, entry.katakana))
                .size(28)
                .color(colors.text_primary),
            container(text(entry.romaji).size(13).color(colors.coral_text))
                .padding([4, 10])
                .style(theme::badge_style(colors.coral_soft, colors.border)),
            container(text(entry.ipa).size(13).color(colors.sage))
                .padding([4, 10])
                .style(theme::badge_style(colors.sage_soft, colors.border)),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
        render_note_block("Articulation Mechanics", entry.articulation, colors),
        render_note_block("English-Speaker Trap", entry.english_trap, colors),
        render_note_block(
            "Native Allophones & Variations",
            entry.allophones_and_variations,
            colors,
        ),
    ]
    .spacing(12);

    if let Some(lesson_id) = entry.related_lesson_id
        && let Some(lesson) = find_micro_lesson(lesson_id)
    {
        info = info.push(
            button(
                text(format!("Open Lesson {}: {}", lesson.number, lesson.title))
                    .size(12)
                    .color(colors.coral_text),
            )
            .padding([8, 12])
            .style(theme::secondary_button_style)
            .on_press(Message::SelectLearnLesson(lesson.id)),
        );
    }

    let examples = find_deck_examples_for_mora(cards, entry.kana, 4);
    info = info.push(render_deck_examples_card(
        "Deck Audio Examples",
        &examples,
        has_media_dir,
        is_playing_audio,
        colors,
    ));

    container(info)
        .width(Length::FillPortion(2))
        .padding(16)
        .style(theme::card_style)
        .into()
}

fn render_note_block<'a>(
    heading: &'static str,
    body: &'static str,
    colors: ThemeTokens,
) -> Element<'a, Message> {
    container(
        column![
            text(heading).size(12).color(colors.text_muted),
            text(body).size(13).color(colors.text_primary),
        ]
        .spacing(4),
    )
    .width(Length::Fill)
    .padding(12)
    .style(theme::muted_card_style)
    .into()
}

fn render_deck_examples_card<'a>(
    heading: &'static str,
    examples: &[DeckAudioExample],
    has_media_dir: bool,
    is_playing_audio: bool,
    colors: ThemeTokens,
) -> Element<'a, Message> {
    let mut col = column![text(heading).size(14).color(colors.text_primary)].spacing(8);

    if examples.is_empty() {
        col = col.push(
            text("No matching cards in your current Anki deck yet. Import a deck in Settings to hear native examples here.")
                .size(12)
                .color(colors.text_muted),
        );
    } else {
        for ex in examples {
            let play_label = if is_playing_audio { "Playing..." } else { "Play" };
            let mut play_btn = button(text(play_label).size(12)).padding([6, 12]);
            if has_media_dir && !is_playing_audio {
                play_btn = play_btn
                    .style(theme::primary_button_style)
                    .on_press(Message::PlayLearnExampleAudio(ex.audio_filename.clone()));
            } else {
                play_btn = play_btn.style(theme::secondary_button_style);
            }

            col = col.push(
                container(
                    row![
                        column![
                            text(format!("{} ({})", ex.word, ex.kana))
                                .size(14)
                                .color(colors.text_primary),
                            text(format!("Matched: {}", ex.matched_token))
                                .size(11)
                                .color(colors.text_muted),
                        ]
                        .spacing(2)
                        .width(Length::Fill),
                        play_btn,
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([8, 12])
                .style(theme::muted_card_style),
            );
        }
    }

    container(col)
        .width(Length::Fill)
        .padding(14)
        .style(theme::card_style)
        .into()
}
