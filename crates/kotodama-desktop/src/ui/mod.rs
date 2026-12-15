// SPDX-License-Identifier: MPL-2.0

/// Analytics dashboard views for streaks, per-kana clarity, and exports.
pub mod dashboard;
mod handlers;
mod lan_sync;
/// Built-in phonetics micro-lessons and interactive mora pronunciation chart view.
pub mod learn;
mod messages;
mod modals;
/// Pronunciation practice views for mora, pitch accent, and shadowing.
pub mod practice;
mod settings;
/// Deck setup, field mapping, and audio quality pre-flight views.
pub mod setup;
mod state;
/// Warm, playful Light and Dark palettes and Iced widget style helpers.
pub mod theme;
/// Reusable UI widgets shared across views.
pub mod widgets;

#[cfg(test)]
mod tests;

pub(crate) use messages::Message;
pub(crate) use settings::MicMeterProgram;
pub use state::KotodamaApp;

use std::ops::ControlFlow;
use std::time::Duration;

use iced::widget::{button, column, container, opaque, row, scrollable, space, stack, text};
use iced::{Alignment, Element, Length, Subscription, Task, Theme};

use crate::audio::capture::RecordingSession;
use kotodama_core::models::{
    NavTab, PracticeDeckStatus, PracticeMicViewState, ResolvedTheme, ThemePreference,
};
use crate::ui::handlers::practice::practice_keyboard_event;
use crate::ui::learn::LearnViewContext;
use crate::ui::practice::PracticeViewContext;
use crate::ui::theme::ThemeTokens;

impl KotodamaApp {
    /// Returns the desktop window title.
    pub fn title(&self) -> String {
        format!("Kotodama — {}", self.active_tab.label())
    }

    /// Resolves the concrete Light or Dark appearance from preference and OS state.
    pub fn resolved_theme(&self) -> ResolvedTheme {
        self.settings.theme_preference.resolve(self.system_is_dark)
    }

    /// Returns Kotodama's custom warm Light or Dark theme.
    pub fn theme(&self) -> Theme {
        theme::kotodama_theme(self.resolved_theme())
    }

    /// Subscribes to live OS light/dark theme change notifications, active mic telemetry, calendar rollover, session timers, and Practice shortcuts.
    pub fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![
            iced::system::theme_changes().map(Message::SystemThemeChanged),
            iced::time::every(Duration::from_secs(60)).map(|_| Message::CalendarDateCheckTick),
        ];

        let mic_tick_needed = self.mic_monitor.is_some()
            || self.mic_recording.is_some()
            || (self.practice_state.is_speaking_step()
                && (self.practice_recording.is_some()
                    || self.practice_state.has_active_countdown()));
        if mic_tick_needed {
            subs.push(
                iced::time::every(Duration::from_millis(50)).map(|_| Message::MicMonitorTick),
            );
        }

        if self.practice_state.is_active_lesson() {
            subs.push(
                iced::time::every(Duration::from_secs(1)).map(|_| Message::PracticeSessionTick),
            );
        }

        if self.phoneme_model_status.is_downloading() {
            subs.push(
                iced::time::every(Duration::from_millis(100))
                    .map(|_| Message::PhonemeModelDownloadTick),
            );
        }

        if self.lan_sync_handle.is_some() || self.show_pairing_modal {
            subs.push(
                iced::time::every(Duration::from_secs(1)).map(|_| Message::LanSyncPollTick),
            );
        }

        if self.active_tab == NavTab::Practice
            && !self.show_setup_modal
            && !self.show_about_modal
            && !self.show_reset_progress_modal
            && !self.show_factory_reset_modal
            && !self.show_pairing_modal
        {
            subs.push(iced::event::listen_with(practice_keyboard_event));
        }

        Subscription::batch(subs)
    }

    /// Processes UI messages and updates application state without crashing on recoverable errors.
    pub fn update(&mut self, message: Message) -> Task<Message> {
        let message = match self.handle_settings_message(message) {
            ControlFlow::Break(task) => return task,
            ControlFlow::Continue(msg) => msg,
        };
        let message = match self.handle_learn_message(message) {
            ControlFlow::Break(task) => return task,
            ControlFlow::Continue(msg) => msg,
        };
        let message = match self.handle_dashboard_message(message) {
            ControlFlow::Break(task) => return task,
            ControlFlow::Continue(msg) => msg,
        };
        let message = match self.handle_audio_message(message) {
            ControlFlow::Break(task) => return task,
            ControlFlow::Continue(msg) => msg,
        };
        let message = match self.handle_setup_message(message) {
            ControlFlow::Break(task) => return task,
            ControlFlow::Continue(msg) => msg,
        };
        let message = match self.handle_sync_message(message) {
            ControlFlow::Break(task) => return task,
            ControlFlow::Continue(msg) => msg,
        };
        match self.handle_practice_message(message) {
            ControlFlow::Break(task) => task,
            ControlFlow::Continue(_) => Task::none(),
        }
    }

    /// Builds the root Iced widget tree including navigation sidebar, top bar, active view, onboarding modal, and toast overlay.
    pub fn view(&self) -> Element<'_, Message> {
        let resolved_theme = self.resolved_theme();
        let colors = theme::tokens(resolved_theme);

        let sidebar = self.render_sidebar(colors);
        let top_bar = self.render_top_bar(resolved_theme, colors);

        let active_content = match self.active_tab {
            NavTab::Practice => practice::view(PracticeViewContext {
                state: &self.practice_state,
                settings: &self.settings,
                streak: &self.streak,
                deck_info: PracticeDeckStatus {
                    has_deck: self.deck_workspace.active_deck.is_some(),
                    active_card_count: self.active_card_count_for_active_deck(),
                    excluded_card_count: self.excluded_count_for_active_deck(),
                },
                mic_state: PracticeMicViewState {
                    is_recording: self.practice_recording.is_some(),
                    mic_level: self.practice_mic_level,
                    elapsed_ms: self
                        .practice_recording
                        .as_ref()
                        .map_or(0, RecordingSession::elapsed_ms),
                },
                phoneme_model_status: &self.phoneme_model_status,
                skill_profile: &self.skill_profile,
                daily_lesson: self.daily_lesson.as_ref(),
                is_deck_processing: self.is_deck_processing(),
                resolved_theme,
            }),
            NavTab::Learn => learn::view(LearnViewContext {
                resolved_theme,
                sub_tab: self.learn_sub_tab,
                selected_lesson_id: self.selected_lesson_id,
                selected_mora_category: self.selected_mora_category,
                selected_mora_kana: self.selected_mora_kana,
                cards: &self.loaded_cards,
                has_media_dir: self
                    .deck_workspace
                    .active_deck
                    .as_ref()
                    .and_then(|d| d.source.resolved_media_dir())
                    .is_some(),
                is_playing_audio: self.is_playing_learn_audio,
            }),
            NavTab::Dashboard => dashboard::view(
                &self.dashboard_state,
                &self.streak,
                &self.skill_profile,
                self.last_export_status.as_deref(),
                resolved_theme,
            ),
            NavTab::Settings => self.render_settings(resolved_theme, colors),
        };

        let content_area = scrollable(
            column![active_content]
                .spacing(20)
                .padding(28)
                .width(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill);

        let main_pane = container(
            column![top_bar, content_area]
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .style(theme::app_shell_style);

        let shell = row![sidebar, main_pane]
            .width(Length::Fill)
            .height(Length::Fill);

        let mut layers: Vec<Element<'_, Message>> = vec![shell.into()];
        if self.show_setup_modal {
            layers.push(opaque(self.render_setup_modal(resolved_theme, colors)));
        }
        if self.show_about_modal {
            layers.push(opaque(self.render_about_modal(colors)));
        }
        if self.show_reset_progress_modal {
            layers.push(opaque(self.render_reset_progress_modal(colors)));
        }
        if self.show_factory_reset_modal {
            layers.push(opaque(self.render_factory_reset_modal(colors)));
        }
        if self.show_pairing_modal {
            layers.push(opaque(self.render_pairing_modal(colors)));
        }
        if !self.toasts.is_empty() {
            layers.push(self.render_toast_overlay(colors));
        }

        if layers.len() == 1 {
            layers
                .pop()
                .unwrap_or_else(|| container(text("")).into())
        } else {
            stack(layers)
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        }
    }

    fn render_top_bar(
        &self,
        resolved_theme: ResolvedTheme,
        colors: &'static ThemeTokens,
    ) -> Element<'_, Message> {
        let toggle_label = match self.settings.theme_preference {
            ThemePreference::System => format!("Theme: System ({})", resolved_theme.label()),
            ThemePreference::Light => "Theme: Light".to_string(),
            ThemePreference::Dark => "Theme: Dark".to_string(),
        };

        let mut header_row = row![
            column![
                text(self.active_tab.label())
                    .size(22)
                    .color(colors.text_primary),
                text(self.active_tab.subtitle())
                    .size(13)
                    .color(colors.text_muted),
            ]
            .spacing(2)
            .width(Length::Fill),
        ]
        .spacing(12)
        .align_y(Alignment::Center);

        if let Some(bg) = &self.bg_verification_progress
            && bg.total > 0
        {
            header_row = header_row.push(
                container(
                    text(format!("Verifying audio {} / {}", bg.completed, bg.total))
                        .size(12)
                        .color(colors.text_muted),
                )
                .padding([5, 10])
                .style(theme::badge_style(colors.card_muted, colors.border)),
            );
        }

        header_row = header_row.push(
            button(text(toggle_label).size(13))
                .padding([8, 14])
                .style(theme::secondary_button_style)
                .on_press(Message::CycleThemePreference),
        );

        container(header_row)
            .width(Length::Fill)
            .padding([16, 28])
            .style(theme::top_bar_style)
            .into()
    }

    fn render_sidebar(&self, colors: &'static ThemeTokens) -> Element<'_, Message> {
        let locked = self.is_deck_processing();
        let nav_buttons = NavTab::ALL.iter().fold(column![].spacing(8), |col, &tab| {
            let is_active = tab == self.active_tab;
            let mut btn = button(text(tab.label()).size(15))
                .width(Length::Fill)
                .padding([12, 14])
                .style(theme::nav_button_style(is_active));
            if !locked {
                btn = btn.on_press(Message::SelectTab(tab));
            }
            col.push(btn)
        });

        let streak_days = self.streak.current_streak_days;
        let streak_unit = if streak_days == 1 { "day" } else { "days" };
        let streak_pill = container(
            column![
                text(format!("Streak: {streak_days} {streak_unit}"))
                    .size(14)
                    .color(colors.sage),
                text(self.settings.daily_goal.label())
                    .size(12)
                    .color(colors.text_muted),
            ]
            .spacing(2),
        )
        .width(Length::Fill)
        .padding(12)
        .style(theme::muted_card_style);

        container(
            column![
                column![
                    text("言霊 Kotodama").size(22).color(colors.coral_text),
                    text("Japanese Pronunciation")
                        .size(12)
                        .color(colors.text_muted),
                ]
                .spacing(2),
                nav_buttons,
                space().height(Length::Fill),
                streak_pill,
                button(text(format!("v{} · About", env!("CARGO_PKG_VERSION"))).size(12))
                    .padding([6, 8])
                    .style(theme::subtle_link_button_style)
                    .on_press(Message::OpenAboutModal),
            ]
            .spacing(20)
            .height(Length::Fill),
        )
        .width(220)
        .height(Length::Fill)
        .padding(18)
        .style(theme::sidebar_style)
        .into()
    }
}
