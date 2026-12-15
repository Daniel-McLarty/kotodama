// SPDX-License-Identifier: MPL-2.0

use iced::alignment::{Horizontal, Vertical};
use iced::widget::{button, checkbox, column, container, row, scrollable, space, text, text_input};
use iced::{Alignment, Element, Length};

use kotodama_core::models::ResolvedTheme;
use crate::ui::messages::Message;
use crate::ui::setup;
use crate::ui::state::{
    APP_CREATOR, APP_LICENSE, GITHUB_RELEASES_URL, KotodamaApp, RESET_CONFIRMATION_PHRASE,
};
use crate::ui::theme::{self, ThemeTokens};

pub(super) fn render_modal_overlay<'a>(dialog: Element<'a, Message>) -> Element<'a, Message> {
    container(dialog)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(32)
        .align_x(Horizontal::Center)
        .align_y(Vertical::Center)
        .style(theme::modal_backdrop_style)
        .into()
}

pub(super) const ABOUT_ACKNOWLEDGEMENTS: [&str; 4] = [
    "GUI & Storage: Iced, and bundled SQLite (rusqlite, Public Domain).",
    "Audio & Inference: CPAL, Rodio, Symphonia, Opus, and ONNX Runtime (ort, MIT).",
    "Japanese G2P & Dictionary: jpreprocess, Open JTalk, and NAIST-JDIC (BSD-3-Clause).",
    "Phoneme CTC Model: air-air/japanese-hubert-base-phoneme-ctc-v4-ONNX (Apache-2.0; derived from rinna/japanese-hubert-base and prj-beatrice). See THIRD_PARTY_NOTICES.md for full transitive crate and asset notices.",
];

impl KotodamaApp {
    pub(super) fn render_setup_modal(
        &self,
        resolved_theme: ResolvedTheme,
        colors: &'static ThemeTokens,
    ) -> Element<'_, Message> {
        let has_active_deck = self.deck_workspace.active_deck.is_some();
        let processing_progress = self.active_deck_processing_progress();
        let is_processing = processing_progress.is_some() || self.is_deck_processing();
        let (title, subtitle, close_label) = if has_active_deck {
            (
                "Manage / Re-import Anki Deck",
                "Switch decks, adjust field mappings, or re-verify reference audio.",
                "Close",
            )
        } else {
            (
                "Welcome to Kotodama — Connect Your Anki Deck",
                "Import your learned (queue = 2) Anki cards once; they stay saved locally across restarts.",
                "Skip for Now",
            )
        };

        let close_label = if is_processing {
            "Importing..."
        } else if !self.loaded_cards.is_empty() {
            "Done"
        } else {
            close_label
        };

        let mut close_btn = button(text(close_label).size(13))
            .padding([8, 16])
            .style(if has_active_deck {
                theme::primary_button_style
            } else {
                theme::secondary_button_style
            });
        if !is_processing {
            close_btn = close_btn.on_press(Message::CloseSetupModal);
        }

        let header = row![
            column![
                text(title).size(20).color(colors.text_primary),
                text(subtitle).size(13).color(colors.text_muted),
            ]
            .spacing(4)
            .width(Length::Fill),
            close_btn,
        ]
        .spacing(12)
        .align_y(Alignment::Center);

        let body = scrollable(
            column![setup::view(
                &self.setup_state,
                &self.deck_workspace,
                &self.loaded_cards,
                resolved_theme,
            )]
            .spacing(16)
            .padding([4, 8])
            .width(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill);

        let mut modal_col = column![header].spacing(16).width(Length::Fill).height(Length::Fill);
        if let Some(progress) = processing_progress {
            modal_col = modal_col.push(
                container(
                    column![
                        text("Preparing Your Deck")
                            .size(15)
                            .color(colors.text_primary),
                        setup::render_staged_progress_block(&progress, colors),
                        text("Please wait while Kotodama indexes your deck and verifies reference audio before starting Practice.")
                            .size(12)
                            .color(colors.text_muted),
                    ]
                    .spacing(8),
                )
                .width(Length::Fill)
                .padding(14)
                .style(theme::badge_style(colors.card_surface, colors.coral)),
            );
        }
        modal_col = modal_col.push(body);

        let dialog = container(modal_col)
            .max_width(940)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(24)
            .style(theme::modal_dialog_style);

        render_modal_overlay(dialog.into())
    }

    pub(super) fn render_about_modal(&self, colors: &'static ThemeTokens) -> Element<'_, Message> {
        let header = row![
            column![
                row![
                    text("言霊 Kotodama").size(22).color(colors.coral_text),
                    container(
                        text(format!("v{}", env!("CARGO_PKG_VERSION")))
                            .size(12)
                            .color(colors.sage),
                    )
                    .padding([4, 10])
                    .style(theme::badge_style(colors.sage_soft, colors.sage)),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
                text("Local-first Japanese pronunciation & pitch-accent trainer using recordings from your Anki decks.")
                    .size(13)
                    .color(colors.text_muted),
            ]
            .spacing(4)
            .width(Length::Fill),
            button(text("Close").size(13))
                .padding([8, 16])
                .style(theme::secondary_button_style)
                .on_press(Message::CloseAboutModal),
        ]
        .spacing(12)
        .align_y(Alignment::Center);

        let info_card = container(
            column![
                row![
                    text("Creator").size(13).color(colors.text_muted).width(120),
                    text(APP_CREATOR).size(14).color(colors.text_primary),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
                row![
                    text("License").size(13).color(colors.text_muted).width(120),
                    text(APP_LICENSE).size(14).color(colors.text_primary),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
                row![
                    text("Version").size(13).color(colors.text_muted).width(120),
                    text(format!("v{}", env!("CARGO_PKG_VERSION")))
                        .size(14)
                        .color(colors.text_primary),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
                row![
                    text("Releases").size(13).color(colors.text_muted).width(120),
                    button(text(GITHUB_RELEASES_URL).size(13))
                        .padding([2, 4])
                        .style(theme::subtle_link_button_style)
                        .on_press(Message::OpenExternalUrl(GITHUB_RELEASES_URL.to_string())),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
                row![
                    button(text("Open GitHub Releases").size(13))
                        .padding([8, 14])
                        .style(theme::primary_button_style)
                        .on_press(Message::OpenExternalUrl(GITHUB_RELEASES_URL.to_string())),
                    button(
                        text(if self.about_link_copied {
                            "Copied Releases URL!"
                        } else {
                            "Copy Releases URL"
                        })
                        .size(13),
                    )
                    .padding([8, 14])
                    .style(theme::secondary_button_style)
                    .on_press(Message::CopyReleasesUrl),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            ]
            .spacing(10),
        )
        .width(Length::Fill)
        .padding(16)
        .style(theme::muted_card_style);

        let db_display = self
            .db_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "System application data directory".to_string());
        let settings_display = self
            .settings_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "System application config directory".to_string());

        let privacy_card = container(
            column![
                text("Privacy & On-Device Processing")
                    .size(15)
                    .color(colors.text_primary),
                text("All microphone recordings, F0 pitch extraction, ONNX phoneme scoring, and skill mastery logs run locally on your device. No audio or telemetry leaves your computer.")
                    .size(13)
                    .color(colors.text_muted),
                text(format!("Database: {db_display}"))
                    .size(12)
                    .color(colors.text_muted),
                text(format!("Settings: {settings_display}"))
                    .size(12)
                    .color(colors.text_muted),
            ]
            .spacing(6),
        )
        .width(Length::Fill)
        .padding(16)
        .style(theme::card_style);

        let mut credits_col = column![
            text("Acknowledgements & Upstream Credits")
                .size(15)
                .color(colors.text_primary),
        ]
        .spacing(6);
        for line in ABOUT_ACKNOWLEDGEMENTS {
            credits_col = credits_col.push(text(line).size(12).color(colors.text_muted));
        }

        let credits_card = container(credits_col)
            .width(Length::Fill)
            .padding(16)
            .style(theme::card_style);

        let body = scrollable(
            column![info_card, privacy_card, credits_card]
                .spacing(14)
                .width(Length::Fill),
        )
        .width(Length::Fill);

        let dialog = container(column![header, body].spacing(16).width(Length::Fill))
            .max_width(680)
            .width(Length::Fill)
            .padding(24)
            .style(theme::modal_dialog_style);

        render_modal_overlay(dialog.into())
    }

    pub(super) fn render_reset_progress_modal(
        &self,
        colors: &'static ThemeTokens,
    ) -> Element<'_, Message> {
        let verified = self
            .reset_confirm_input
            .trim()
            .eq_ignore_ascii_case(RESET_CONFIRMATION_PHRASE);
        let confirm_label = if self.is_resetting_progress {
            "Resetting Progress..."
        } else {
            "Confirm Reset Progress"
        };
        let mut confirm_button = button(text(confirm_label).size(14))
            .padding([10, 18])
            .style(theme::danger_button_style);
        if verified && !self.is_resetting_progress {
            confirm_button = confirm_button.on_press(Message::ConfirmResetProgress);
        }

        let mut cancel_button = button(text("Cancel").size(14))
            .padding([10, 18])
            .style(theme::secondary_button_style);
        if !self.is_resetting_progress {
            cancel_button = cancel_button.on_press(Message::CloseResetProgressModal);
        }

        let warning_box = container(
            column![
                text("This permanently clears:").size(14).color(colors.danger),
                text("• Your learning progress, listening mastery, and max sentence length")
                    .size(13)
                    .color(colors.text_primary),
                text("• Every recorded practice take and history entry")
                    .size(13)
                    .color(colors.text_primary),
                text("• All per-kana accuracy scores and confusion-pair counts")
                    .size(13)
                    .color(colors.text_primary),
                text("• Current and longest daily practice streaks")
                    .size(13)
                    .color(colors.text_primary),
                space().height(4),
                text("Kept intact: your connected Anki deck, field mappings, card exclusions, downloaded phoneme model, and app preferences.")
                    .size(12)
                    .color(colors.text_muted),
            ]
            .spacing(6),
        )
        .width(Length::Fill)
        .padding(16)
        .style(theme::muted_card_style);

        let dialog = container(
            column![
                text("Reset All Pronunciation Progress?")
                    .size(20)
                    .color(colors.text_primary),
                text("This action cannot be undone unless you previously exported a backup from the Dashboard.")
                    .size(13)
                    .color(colors.text_muted),
                warning_box,
                column![
                    text(format!(
                        "Type {RESET_CONFIRMATION_PHRASE} below to confirm:"
                    ))
                    .size(13)
                    .color(colors.text_primary),
                    text_input(
                        "Type RESET to confirm...",
                        &self.reset_confirm_input,
                    )
                    .on_input(Message::ResetConfirmInputChanged)
                    .padding(10)
                    .style(theme::text_input_style),
                ]
                .spacing(6),
                row![space().width(Length::Fill), cancel_button, confirm_button]
                    .spacing(10)
                    .align_y(Alignment::Center),
            ]
            .spacing(16)
            .width(Length::Fill),
        )
        .max_width(560)
        .width(Length::Fill)
        .padding(24)
        .style(theme::modal_dialog_style);

        render_modal_overlay(dialog.into())
    }

    pub(super) fn render_factory_reset_modal(
        &self,
        colors: &'static ThemeTokens,
    ) -> Element<'_, Message> {
        let confirm_label = if self.is_factory_resetting {
            "Resetting & Restarting..."
        } else {
            "Confirm Factory Reset & Restart"
        };
        let mut confirm_button = button(text(confirm_label).size(14))
            .padding([10, 18])
            .style(theme::danger_button_style);
        if !self.is_factory_resetting {
            confirm_button = confirm_button.on_press(Message::ConfirmFactoryReset);
        }

        let mut cancel_button = button(text("Cancel").size(14))
            .padding([10, 18])
            .style(theme::secondary_button_style);
        if !self.is_factory_resetting {
            cancel_button = cancel_button.on_press(Message::CloseFactoryResetModal);
        }

        let warning_box = container(
            column![
                text("This permanently deletes:").size(14).color(colors.danger),
                text("• All SQLite databases (skill profile, review logs, kana stats, imported cards)")
                    .size(13)
                    .color(colors.text_primary),
                text("• Reference audio verification caches and file validation caches")
                    .size(13)
                    .color(colors.text_primary),
                text("• All settings, deck configurations, field mappings, and LAN sync pairing tokens")
                    .size(13)
                    .color(colors.text_primary),
            ]
            .spacing(6),
        )
        .width(Length::Fill)
        .padding(16)
        .style(theme::muted_card_style);

        let models_checkbox = checkbox(self.factory_reset_delete_models)
            .label("Also delete downloaded ML models & dictionary")
            .on_toggle(Message::ToggleFactoryResetDeleteModels);

        let dialog = container(
            column![
                text("Factory Reset & Restart Kotodama?")
                    .size(20)
                    .color(colors.text_primary),
                text("All local Kotodama data will be erased and the app will immediately relaunch into fresh first-run setup.")
                    .size(13)
                    .color(colors.text_muted),
                warning_box,
                models_checkbox,
                row![space().width(Length::Fill), cancel_button, confirm_button]
                    .spacing(10)
                    .align_y(Alignment::Center),
            ]
            .spacing(16)
            .width(Length::Fill),
        )
        .max_width(560)
        .width(Length::Fill)
        .padding(24)
        .style(theme::modal_dialog_style);

        render_modal_overlay(dialog.into())
    }

    pub(super) fn render_toast_overlay(&self, colors: &'static ThemeTokens) -> Element<'_, Message> {
        let mut toast_col = column![].spacing(10).width(380);

        if self.toasts.len() > 1 {
            toast_col = toast_col.push(
                row![
                    space().width(Length::Fill),
                    button(text("Dismiss all").size(12))
                        .padding([6, 12])
                        .style(theme::secondary_button_style)
                        .on_press(Message::ClearAllToasts),
                ]
                .align_y(Alignment::Center),
            );
        }

        for toast in &self.toasts {
            let mut body = column![
                row![
                    text(&toast.title).size(15).color(colors.text_primary),
                    space().width(Length::Fill),
                    button(text("Dismiss").size(12))
                        .padding([4, 10])
                        .style(theme::secondary_button_style)
                        .on_press(Message::DismissToast(toast.id)),
                ]
                .align_y(Alignment::Center),
                text(&toast.message).size(13).color(colors.text_primary),
            ]
            .spacing(6);

            if let Some(hint) = &toast.recovery_hint {
                body = body.push(text(hint).size(12).color(colors.text_muted));
            }

            toast_col = toast_col.push(
                container(body)
                    .width(Length::Fill)
                    .padding(14)
                    .style(theme::toast_card_style(toast.severity)),
            );
        }

        container(toast_col)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(20)
            .align_x(Horizontal::Right)
            .align_y(Vertical::Bottom)
            .into()
    }
}
