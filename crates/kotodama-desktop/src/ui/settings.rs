// SPDX-License-Identifier: MPL-2.0

use std::cell::Cell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use chrono::Local;
use iced::widget::{
    button, canvas, column, container, pick_list, progress_bar, row, slider, space, text, toggler,
};
use iced::{Alignment, Color, Element, Length, Point, Rectangle, Renderer, Size, Theme, mouse};

use crate::audio::capture;
use kotodama_core::models::{
    DEFAULT_MIC_INPUT_GAIN, DailyGoal, DeckSource, MAX_MIC_INPUT_GAIN, MIN_MIC_INPUT_GAIN,
    PhonemeModelDownloadProgress, PhonemeModelStatus, PlaybackSpeed, ResolvedTheme,
    ScoreThresholds, ThemePreference,
};
use kotodama_core::scoring::model_manager;
use crate::ui::messages::Message;
use crate::ui::setup;
use crate::ui::state::{KotodamaApp, SYSTEM_DEFAULT_MIC_OPTION};
use crate::ui::theme::{self, ThemeTokens};

/// Renders shared phoneme model download progress text, bar, and cancel button.
pub(super) fn render_phoneme_download_progress<'a>(
    progress: &PhonemeModelDownloadProgress,
    expected_size_mb: u32,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let downloaded_mb = progress.bytes_downloaded as f64 / (1024.0 * 1024.0);
    let total_label = progress
        .total_bytes
        .map(|t| format!("{:.1} MB", t as f64 / (1024.0 * 1024.0)))
        .unwrap_or_else(|| format!("~{expected_size_mb} MB"));
    let file_label = if progress.current_file.is_empty() {
        "Connecting..."
    } else {
        progress.current_file.as_str()
    };

    column![
        row![
            text(format!(
                "Downloading {file_label} ({downloaded_mb:.1} / {total_label})"
            ))
            .size(13)
            .color(colors.text_primary),
            space().width(Length::Fill),
            text(format!("{:.0}%", progress.progress_ratio() * 100.0))
                .size(13)
                .color(colors.amber),
        ]
        .align_y(Alignment::Center),
        progress_bar(0.0..=1.0, progress.progress_ratio())
            .girth(8)
            .style(theme::progress_bar_style(colors.amber)),
        button(text("Cancel Download").size(13))
            .padding([8, 14])
            .style(theme::secondary_button_style)
            .on_press(Message::CancelPhonemeModelDownload),
    ]
    .spacing(10)
    .into()
}

impl KotodamaApp {
    pub(super) fn render_settings(
        &self,
        resolved_theme: ResolvedTheme,
        colors: &'static ThemeTokens,
    ) -> Element<'_, Message> {
        let theme_buttons = ThemePreference::ALL
            .into_iter()
            .fold(row![].spacing(10), |r, preference| {
                r.push(
                    button(text(preference.label()).size(14))
                        .padding([8, 16])
                        .style(theme::pill_button_style(
                            self.settings.theme_preference == preference,
                        ))
                        .on_press(Message::SetThemePreference(preference)),
                )
            });

        let appearance_status = match self.settings.theme_preference {
            ThemePreference::System => match self.system_is_dark {
                Some(_) => format!(
                    "Following OS color scheme (currently {} mode).",
                    resolved_theme.label()
                ),
                None => format!(
                    "Following OS color scheme (defaulting to {} until OS reports a preference).",
                    resolved_theme.label()
                ),
            },
            ThemePreference::Light => "Manual Light mode override active.".to_string(),
            ThemePreference::Dark => "Manual Dark mode override active.".to_string(),
        };

        let deck_sync_card = self.render_deck_sync_card(colors);
        let lan_sync_card = self.render_lan_sync_card(colors);
        let phoneme_model_card = self.render_phoneme_model_card(colors);

        let appearance_card = container(
            column![
                text("Appearance").size(18).color(colors.text_primary),
                text("Follow your operating system's Light/Dark setting automatically or pin a warm palette.")
                    .size(14)
                    .color(colors.text_muted),
                theme_buttons,
                text(appearance_status).size(13).color(colors.sage),
            ]
            .spacing(12),
        )
        .width(Length::Fill)
        .padding(20)
        .style(theme::card_style);

        let mic_calibration_card = self.render_mic_calibration_card(resolved_theme, colors);

        let speed_buttons = [PlaybackSpeed::Slow, PlaybackSpeed::Normal]
            .into_iter()
            .fold(row![].spacing(10), |r, speed| {
                r.push(
                    button(text(speed.label()).size(14))
                        .padding([8, 14])
                        .style(theme::pill_button_style(
                            self.settings.playback_speed == speed,
                        ))
                        .on_press(Message::SelectPlaybackSpeed(speed)),
                )
            });

        let goal_presets = [5_u32, 10, 20, 30].into_iter().fold(row![].spacing(10), |r, count| {
            let selected = self.settings.daily_goal == DailyGoal::Cards(count);
            r.push(
                button(text(format!("{count} cards")).size(14))
                    .padding([8, 14])
                    .style(theme::pill_button_style(selected))
                    .on_press(Message::SetDailyGoalCards(count)),
            )
        });

        let minute_goal_presets =
            [5_u32, 10, 15].into_iter().fold(row![].spacing(10), |r, minutes| {
                let selected = self.settings.daily_goal == DailyGoal::Minutes(minutes);
                r.push(
                    button(text(format!("{minutes} min")).size(14))
                        .padding([8, 14])
                        .style(theme::pill_button_style(selected))
                        .on_press(Message::SetDailyGoalMinutes(minutes)),
                )
            });

        let ergonomics_card = container(
            column![
                text("Practice Ergonomics").size(18).color(colors.text_primary),
                toggler(self.settings.auto_stop_vad)
                    .label(format!(
                        "Auto-stop recording after {}ms trailing silence (VAD)",
                        self.settings.vad_silence_ms
                    ))
                    .on_toggle(Message::ToggleAutoStopVad),
                toggler(self.settings.blind_mode)
                    .label("Blind / Audio-Only Mode (hide text until after speaking)")
                    .on_toggle(Message::ToggleBlindMode),
                toggler(self.settings.include_basic_short_words)
                    .label("Include basic 1-2 mora words (no sentence audio or hazards)")
                    .on_toggle(Message::ToggleIncludeBasicShortWords),
                column![
                    text("Reference Playback Speed")
                        .size(14)
                        .color(colors.text_muted),
                    speed_buttons,
                ]
                .spacing(8),
                column![
                    text("Daily Session Goal").size(14).color(colors.text_muted),
                    goal_presets,
                    minute_goal_presets,
                ]
                .spacing(8),
            ]
            .spacing(14),
        )
        .width(Length::Fill)
        .padding(20)
        .style(theme::card_style);

        let thresholds = &self.settings.score_thresholds;
        let threshold_presets = [
            ("Lenient (40/65/85)", ScoreThresholds::lenient()),
            ("Balanced (50/75/90)", ScoreThresholds::balanced()),
            ("Strict (60/80/92)", ScoreThresholds::strict()),
        ]
        .into_iter()
        .fold(row![].spacing(10), |r, (label, preset)| {
            let selected = thresholds == &preset;
            r.push(
                button(text(label).size(13))
                    .padding([8, 14])
                    .style(theme::pill_button_style(selected))
                    .on_press(Message::SetScoreThresholds(preset)),
            )
        });

        let fsrs_card = container(
            column![
                text("FSRS Score Thresholds").size(18).color(colors.text_primary),
                text("Choose how combined mora and pitch scores map automatically to FSRS ratings.")
                    .size(14)
                    .color(colors.text_muted),
                threshold_presets,
                text(format!(
                    "Again < {:.0}% · Hard >= {:.0}% · Good >= {:.0}% · Easy >= {:.0}%",
                    thresholds.hard_min, thresholds.hard_min, thresholds.good_min, thresholds.easy_min
                ))
                .size(13)
                .color(colors.sage),
            ]
            .spacing(12),
        )
        .width(Length::Fill)
        .padding(20)
        .style(theme::card_style);

        let min_reviews = kotodama_core::scoring::fsrs_bridge::MIN_REVIEWS_FOR_FSRS_OPTIMIZATION;
        let review_count = self.total_review_count;
        let can_optimize = review_count >= min_reviews && !self.is_optimizing_fsrs;
        let has_custom_weights = self.settings.fsrs_custom_weights.is_some();
        let weights_badge_label = if let Some(weights) = &self.settings.fsrs_custom_weights {
            format!("Personalized ({} params)", weights.len())
        } else {
            "Default Weights".to_string()
        };
        let optimize_btn_label = if self.is_optimizing_fsrs {
            "Optimizing...".to_string()
        } else if review_count < min_reviews {
            format!("Optimize FSRS Parameters ({review_count} / {min_reviews})")
        } else {
            "Optimize FSRS Parameters".to_string()
        };
        let mut optimize_btn = button(text(optimize_btn_label).size(13))
            .padding([8, 14])
            .style(theme::primary_button_style);
        if can_optimize {
            optimize_btn = optimize_btn.on_press(Message::OptimizeFsrsParameters);
        }
        let mut reset_weights_btn = button(text("Reset to Default Weights").size(13))
            .padding([8, 14])
            .style(theme::secondary_button_style);
        if has_custom_weights && !self.is_optimizing_fsrs {
            reset_weights_btn = reset_weights_btn.on_press(Message::ResetFsrsParameters);
        }
        let mut fsrs_optimizer_body = column![
            row![
                text("Optimize FSRS Parameters").size(18).color(colors.text_primary),
                space().width(Length::Fill),
                container(text(weights_badge_label).size(12).color(if has_custom_weights {
                    colors.sage
                } else {
                    colors.text_muted
                }))
                .padding([4, 10])
                .style(theme::badge_style(
                    if has_custom_weights { colors.sage_soft } else { colors.card_muted },
                    if has_custom_weights { colors.sage } else { colors.border },
                )),
            ]
            .align_y(Alignment::Center),
            text(format!(
                "Train personalized FSRS memory parameters from your local review history ({review_count} / {min_reviews} reviews)."
            ))
            .size(14)
            .color(colors.text_muted),
            row![optimize_btn, reset_weights_btn]
                .spacing(10)
                .align_y(Alignment::Center),
        ]
        .spacing(12);
        if let Some(status) = &self.last_fsrs_optimize_status {
            fsrs_optimizer_body = fsrs_optimizer_body.push(
                text(status).size(13).color(colors.sage),
            );
        }
        let fsrs_optimizer_card = container(fsrs_optimizer_body)
            .width(Length::Fill)
            .padding(20)
            .style(theme::card_style);

        let exclusions_card = if let Some(deck_name) = self.active_or_selected_deck_name() {
            let entries = self
                .deck_workspace
                .excluded_entries_with_reasons_for_deck(deck_name);
            let count = entries.len();
            let mut body = column![
                row![
                    text("Excluded Cards").size(18).color(colors.text_primary),
                    space().width(Length::Fill),
                    container(
                        text(format!("{count} excluded"))
                            .size(12)
                            .color(colors.text_muted),
                    )
                    .padding([4, 10])
                    .style(theme::badge_style(colors.card_muted, colors.border)),
                ]
                .align_y(Alignment::Center),
                text(format!(
                    "Cards skipped from Kotodama practice in '{deck_name}' without modifying Anki."
                ))
                .size(14)
                .color(colors.text_muted),
            ]
            .spacing(12);

            if !entries.is_empty() {
                body = body.push(
                    button(text("Restore All Excluded").size(13))
                        .padding([8, 14])
                        .style(theme::secondary_button_style)
                        .on_press(Message::RestoreAllExcludedCards(deck_name.to_string())),
                );
                body = body.push(setup::render_excluded_entries_list(
                    deck_name,
                    &entries,
                    colors,
                ));
            }

            container(body)
                .width(Length::Fill)
                .padding(20)
                .style(theme::card_style)
        } else {
            container(
                column![
                    text("Excluded Cards").size(18).color(colors.text_primary),
                    text("Connect a deck via Manage / Re-import Deck to manage cards excluded from pronunciation practice.")
                        .size(14)
                        .color(colors.text_muted),
                ]
                .spacing(8),
            )
            .width(Length::Fill)
            .padding(20)
            .style(theme::card_style)
        };

        let reset_progress_card = self.render_reset_progress_card(colors);
        let factory_reset_card = self.render_factory_reset_card(colors);

        column![
            deck_sync_card,
            lan_sync_card,
            phoneme_model_card,
            appearance_card,
            mic_calibration_card,
            ergonomics_card,
            fsrs_optimizer_card,
            exclusions_card,
            fsrs_card,
            reset_progress_card,
            factory_reset_card
        ]
        .spacing(18)
        .width(Length::Fill)
        .into()
    }

    fn render_phoneme_model_card(&self, colors: &'static ThemeTokens) -> Element<'_, Message> {
        let spec = model_manager::default_model_spec();
        let (badge_color, badge_bg, badge_border) = match &self.phoneme_model_status {
            PhonemeModelStatus::Ready { .. } => (colors.sage, colors.sage_soft, colors.sage),
            PhonemeModelStatus::Downloading(_) => (colors.amber, colors.amber_soft, colors.amber),
            PhonemeModelStatus::Error { .. } => (colors.danger, colors.danger_soft, colors.danger),
            PhonemeModelStatus::NotDownloaded => {
                (colors.text_muted, colors.card_muted, colors.border)
            }
        };

        let header = row![
            text("Japanese Phoneme Model (Local ONNX)")
                .size(18)
                .color(colors.text_primary),
            space().width(Length::Fill),
            container(
                text(self.phoneme_model_status.status_badge())
                    .size(12)
                    .color(badge_color),
            )
            .padding([4, 10])
            .style(theme::badge_style(badge_bg, badge_border)),
        ]
        .align_y(Alignment::Center);

        let mut body = column![
            header,
            text(format!(
                "{} · {} · ~{} MB · Runs 100% locally for Mora Purity and Combined Shadowing.",
                spec.display_name, spec.license, spec.expected_size_mb
            ))
            .size(14)
            .color(colors.text_muted),
        ]
        .spacing(12);

        match &self.phoneme_model_status {
            PhonemeModelStatus::NotDownloaded => {
                body = body.push(
                    button(
                        text(format!(
                            "Download Phoneme Model (~{} MB)",
                            spec.expected_size_mb
                        ))
                        .size(14),
                    )
                    .padding([10, 16])
                    .style(theme::primary_button_style)
                    .on_press(Message::DownloadPhonemeModel),
                );
            }
            PhonemeModelStatus::Downloading(progress) => {
                body = body.push(render_phoneme_download_progress(
                    progress,
                    spec.expected_size_mb,
                    colors,
                ));
            }
            PhonemeModelStatus::Ready {
                cache_dir,
                size_bytes,
                ..
            } => {
                let size_mb = *size_bytes as f64 / (1024.0 * 1024.0);
                let session_note = if self.phoneme_scorer.is_some() {
                    "ONNX session loaded"
                } else if self.is_loading_phoneme_session {
                    "Loading ONNX session..."
                } else {
                    "Ready to load on first evaluation"
                };

                body = body
                    .push(
                        container(
                            column![
                                text(format!("{size_mb:.1} MB cached locally · {session_note}"))
                                    .size(13)
                                    .color(colors.sage),
                                text(format!("Cache: {}", cache_dir.display()))
                                    .size(12)
                                    .color(colors.text_muted),
                            ]
                            .spacing(4),
                        )
                        .width(Length::Fill)
                        .padding([10, 14])
                        .style(theme::muted_card_style),
                    )
                    .push(
                        button(text("Re-download Model").size(13))
                            .padding([8, 14])
                            .style(theme::secondary_button_style)
                            .on_press(Message::RedownloadPhonemeModel),
                    );
            }
            PhonemeModelStatus::Error {
                message,
                is_offline,
            } => {
                let guidance = if *is_offline {
                    "Offline: Mora Purity and Combined Shadowing require the cached ~63 MB phoneme model, while Pitch Accent works offline."
                } else {
                    "Download or ONNX loading failed. Retry below to fetch a fresh copy."
                };
                body = body
                    .push(
                        container(
                            column![
                                text(guidance).size(13).color(colors.danger),
                                text(message).size(12).color(colors.text_muted),
                            ]
                            .spacing(4),
                        )
                        .width(Length::Fill)
                        .padding([10, 14])
                        .style(theme::muted_card_style),
                    )
                    .push(
                        button(text("Retry Download").size(14))
                            .padding([10, 16])
                            .style(theme::primary_button_style)
                            .on_press(Message::DownloadPhonemeModel),
                    );
            }
        }

        container(body)
            .width(Length::Fill)
            .padding(20)
            .style(theme::card_style)
            .into()
    }

    fn render_reset_progress_card(&self, colors: &'static ThemeTokens) -> Element<'_, Message> {
        let mut body = column![
            text("Reset Progress").size(18).color(colors.text_primary),
            text("Clear all pronunciation analytics, FSRS schedules, review history, and daily streaks while keeping your connected Anki deck, field mappings, and settings intact.")
                .size(14)
                .color(colors.text_muted),
        ]
        .spacing(12);

        if let Some(status) = &self.last_reset_status {
            body = body.push(
                container(text(status).size(13).color(colors.sage))
                    .width(Length::Fill)
                    .padding([8, 12])
                    .style(theme::muted_card_style),
            );
        }

        body = body.push(
            button(text("Reset All Progress...").size(14))
                .padding([10, 18])
                .style(theme::danger_button_style)
                .on_press(Message::OpenResetProgressModal),
        );

        container(body)
            .width(Length::Fill)
            .padding(20)
            .style(theme::card_style)
            .into()
    }

    fn render_factory_reset_card(&self, colors: &'static ThemeTokens) -> Element<'_, Message> {
        container(
            column![
                text("Factory Reset & Restart")
                    .size(18)
                    .color(colors.text_primary),
                text("Wipe all local SQLite databases, connected deck configurations, pairing tokens, verification caches, and settings, then restart Kotodama cleanly to the first-run setup screen.")
                    .size(14)
                    .color(colors.text_muted),
                button(text("Factory Reset & Restart...").size(14))
                    .padding([10, 18])
                    .style(theme::danger_button_style)
                    .on_press_maybe((!self.is_factory_resetting).then_some(Message::OpenFactoryResetModal)),
            ]
            .spacing(12),
        )
        .width(Length::Fill)
        .padding(20)
        .style(theme::card_style)
        .into()
    }

    fn render_deck_sync_card(&self, colors: &'static ThemeTokens) -> Element<'_, Message> {
        let mut header = row![
            text("Anki Deck & Incremental Sync")
                .size(18)
                .color(colors.text_primary),
            space().width(Length::Fill),
        ]
        .align_y(Alignment::Center);

        let mut body = column![].spacing(12);

        if let Some(active) = &self.deck_workspace.active_deck {
            let total_cards = self.loaded_cards.len();
            let active_cards = self
                .deck_workspace
                .active_card_count(&active.deck_name, &self.loaded_cards);
            let excluded_count = self
                .deck_workspace
                .excluded_count_for_deck(&active.deck_name);

            header = header.push(
                container(
                    text(format!("{} ({active_cards} active)", active.deck_name))
                        .size(12)
                        .color(colors.sage),
                )
                .padding([4, 10])
                .style(theme::badge_style(colors.sage_soft, colors.sage)),
            );

            let source_label = match &active.source {
                DeckSource::LocalCollection {
                    collection_path, ..
                } => format!("Local collection: {}", collection_path.display()),
                DeckSource::AnkiConnect { endpoint_url, .. } => {
                    format!("AnkiConnect: {endpoint_url}")
                }
            };

            let synced_label = active
                .last_synced_at
                .map(|utc_ts| {
                    utc_ts
                        .with_timezone(&Local)
                        .format("%Y-%m-%d %H:%M")
                        .to_string()
                })
                .unwrap_or_else(|| "Never synced".to_string());

            let sync_btn_label = if self.is_syncing_deck {
                "Syncing from Anki..."
            } else {
                "Sync / Update Deck from Anki"
            };

            body = body
                .push(header)
                .push(
                    text("Pull newly graduated (queue = 2) cards and updated audio from Anki without losing your FSRS intervals, review history, or excluded cards.")
                        .size(14)
                        .color(colors.text_muted),
                )
                .push(
                    container(
                        column![
                            text(source_label).size(13).color(colors.text_primary),
                            text(format!(
                                "{total_cards} learned cards saved locally · {excluded_count} excluded · Last synced {synced_label}"
                            ))
                            .size(12)
                            .color(colors.text_muted),
                        ]
                        .spacing(4),
                    )
                    .width(Length::Fill)
                    .padding([10, 14])
                    .style(theme::muted_card_style),
                )
                .push(
                    row![
                        button(text(sync_btn_label).size(14))
                            .padding([10, 16])
                            .style(theme::primary_button_style)
                            .on_press_maybe(
                                (!self.is_syncing_deck).then_some(Message::SyncActiveDeckFromAnki)
                            ),
                        button(text("Manage / Re-import Deck").size(14))
                            .padding([10, 16])
                            .style(theme::secondary_button_style)
                            .on_press(Message::OpenSetupModal),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .push(
                    toggler(self.settings.auto_sync_deck_on_launch)
                        .label("Auto-check Anki for newly learned cards on launch")
                        .on_toggle(Message::ToggleAutoSyncOnLaunch),
                );
        } else {
            header = header.push(
                container(text("No deck configured").size(12).color(colors.amber))
                    .padding([4, 10])
                    .style(theme::badge_style(colors.amber_soft, colors.amber)),
            );

            body = body
                .push(header)
                .push(
                    text("Connect an Anki deck to persist your learned cards locally and unlock incremental sync.")
                        .size(14)
                        .color(colors.text_muted),
                )
                .push(
                    button(text("Manage / Re-import Deck").size(14))
                        .padding([10, 18])
                        .style(theme::primary_button_style)
                        .on_press(Message::OpenSetupModal),
                );
        }

        if let Some(progress) = &self.sync_progress {
            body = body.push(setup::render_staged_progress_block(progress, colors));
        }

        if let Some(bg) = &self.bg_verification_progress
            && bg.total > 0
        {
            body = body.push(
                container(
                    row![
                        text(format!(
                            "Background reference verification: {} / {} cards",
                            bg.completed, bg.total
                        ))
                        .size(12)
                        .color(colors.text_muted),
                    ]
                    .align_y(Alignment::Center),
                )
                .padding([6, 12])
                .style(theme::badge_style(colors.card_muted, colors.border)),
            );
        }

        if let Some(status) = &self.last_deck_sync_status {
            body = body.push(
                container(text(status).size(12).color(colors.sage))
                    .width(Length::Fill)
                    .padding([8, 12])
                    .style(theme::muted_card_style),
            );
        }

        container(body)
            .width(Length::Fill)
            .padding(20)
            .style(theme::card_style)
            .into()
    }

    fn render_mic_calibration_card(
        &self,
        resolved_theme: ResolvedTheme,
        colors: &'static ThemeTokens,
    ) -> Element<'_, Message> {
        let mut device_options = vec![SYSTEM_DEFAULT_MIC_OPTION.to_string()];
        for device in &self.input_devices {
            if !device_options.contains(&device.name) {
                device_options.push(device.name.clone());
            }
        }
        if let Some(preferred) = &self.settings.preferred_input_device
            && !device_options.contains(preferred)
        {
            device_options.push(preferred.clone());
        }

        let selected_device = self
            .settings
            .preferred_input_device
            .clone()
            .unwrap_or_else(|| SYSTEM_DEFAULT_MIC_OPTION.to_string());

        let is_monitoring = self.mic_monitor.is_some();
        let is_recording = self.mic_recording.is_some();
        let is_active = is_monitoring || is_recording;

        let (status_label, status_color, status_bg, status_border) = if !is_active {
            (
                "Idle",
                colors.text_muted,
                colors.card_muted,
                colors.border,
            )
        } else if self.mic_level.is_clipping {
            (
                "Clipping!",
                colors.danger,
                colors.danger_soft,
                colors.danger,
            )
        } else if self.mic_level.is_speech {
            (
                "Speech Detected",
                colors.sage,
                colors.sage_soft,
                colors.sage,
            )
        } else {
            (
                "Below VAD",
                colors.amber,
                colors.amber_soft,
                colors.amber,
            )
        };

        let active_device_caption = if let Some(session) = &self.mic_recording {
            format!(
                "Recording on {} · {:.1}s",
                session.device_name(),
                session.elapsed_ms() as f32 / 1000.0
            )
        } else if let Some(monitor) = &self.mic_monitor {
            format!(
                "Monitoring {} ({} Hz)",
                monitor.device_name(),
                monitor.sample_rate()
            )
        } else if let Some(default_dev) = self.input_devices.iter().find(|d| d.is_default) {
            format!("Default mic: {}", default_dev.name)
        } else if self.input_devices.is_empty() {
            "No microphone detected yet — click Refresh Mics or connect an input device.".to_string()
        } else {
            format!("{} microphone(s) available.", self.input_devices.len())
        };

        let monitor_button_label = if is_monitoring {
            "Stop Mic Test"
        } else {
            "Start Mic Test"
        };
        let record_button_label = if is_recording {
            "Stop Recording"
        } else {
            "Record Test Take"
        };

        let mut play_take_button = button(
            text(if self.is_playing_test_take {
                "Playing Take..."
            } else {
                "Play Test Take"
            })
            .size(13),
        )
        .padding([8, 14])
        .style(theme::secondary_button_style);
        if self.last_test_take.is_some() && !self.is_playing_test_take && !is_recording {
            play_take_button = play_take_button.on_press(Message::PlayTestTake);
        }

        let silence_presets = [600_u64, 1000, 1500]
            .into_iter()
            .fold(row![].spacing(10), |r, ms| {
                let selected = self.settings.vad_silence_ms == ms;
                r.push(
                    button(text(format!("{ms} ms")).size(13))
                        .padding([6, 12])
                        .style(theme::pill_button_style(selected))
                        .on_press(Message::SetVadSilenceMs(ms)),
                )
            });

        let threshold_db = capture::rms_to_dbfs(self.settings.vad_rms_threshold);

        let mut body = column![
            row![
                text("Microphone & VAD Calibration")
                    .size(18)
                    .color(colors.text_primary),
                space().width(Length::Fill),
                container(text(status_label).size(12).color(status_color))
                    .padding([4, 10])
                    .style(theme::badge_style(status_bg, status_border)),
            ]
            .align_y(Alignment::Center),
            text("Verify your microphone gain stays green during normal speech without clipping, and tune the coral VAD speech threshold line.")
                .size(14)
                .color(colors.text_muted),
            row![
                pick_list(device_options, Some(selected_device), Message::SelectInputDevice)
                    .width(Length::Fill)
                    .style(theme::pick_list_style)
                    .menu_style(theme::pick_list_menu_style),
                button(text("Refresh Mics").size(13))
                    .padding([8, 14])
                    .style(theme::secondary_button_style)
                    .on_press(Message::RefreshInputDevices),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
            canvas(MicMeterProgram {
                meter_ratio: if is_active {
                    self.mic_level.meter_ratio
                } else {
                    0.0
                },
                vad_threshold_ratio: capture::vad_threshold_to_meter_ratio(
                    self.settings.vad_rms_threshold,
                ),
                is_speech: self.mic_level.is_speech,
                is_clipping: self.mic_level.is_clipping,
                is_active,
                resolved_theme,
            })
            .width(Length::Fill)
            .height(24),
            row![
                text(format!(
                    "{:.1} dBFS",
                    if is_active {
                        self.mic_level.db_fs
                    } else {
                        -60.0
                    }
                ))
                .size(13)
                .color(colors.text_primary),
                space().width(Length::Fill),
                text(active_device_caption)
                    .size(12)
                    .color(colors.text_muted),
            ]
            .align_y(Alignment::Center),
            row![
                button(text(monitor_button_label).size(13))
                    .padding([8, 14])
                    .style(theme::primary_button_style)
                    .on_press(Message::ToggleMicCalibration),
                button(text(record_button_label).size(13))
                    .padding([8, 14])
                    .style(theme::secondary_button_style)
                    .on_press(Message::ToggleTestRecording),
                play_take_button,
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        ]
        .spacing(12);

        if let Some(take) = &self.last_test_take {
            body = body.push(
                container(
                    text(format!(
                        "Last test take: {} ms raw · {} ms VAD-trimmed · peak {:.2} · {}",
                        take.raw_audio.duration_ms(),
                        take.trimmed_audio.duration_ms(),
                        take.peak_level,
                        take.stop_reason.label()
                    ))
                    .size(12)
                    .color(colors.text_muted),
                )
                .width(Length::Fill)
                .padding([8, 12])
                .style(theme::muted_card_style),
            );
        }

        let gain_db = capture::gain_to_db(self.settings.mic_input_gain);
        let gain_is_unity = (self.settings.mic_input_gain - DEFAULT_MIC_INPUT_GAIN).abs() <= 0.01;
        let mut gain_header = row![
            text("Microphone Gain / Sensitivity")
                .size(14)
                .color(colors.text_muted),
            space().width(Length::Fill),
            text(format!(
                "{:.2}x ({:+.1} dB)",
                self.settings.mic_input_gain, gain_db
            ))
            .size(13)
            .color(colors.sage),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        if !gain_is_unity {
            gain_header = gain_header.push(
                button(text("Reset 1.0x").size(11))
                    .padding([4, 10])
                    .style(theme::secondary_button_style)
                    .on_press(Message::ResetMicInputGain),
            );
        }

        body = body
            .push(
                column![
                    gain_header,
                    slider(
                        MIN_MIC_INPUT_GAIN..=MAX_MIC_INPUT_GAIN,
                        self.settings.mic_input_gain,
                        Message::SetMicInputGain,
                    )
                    .step(0.05_f32)
                    .style(theme::slider_style),
                ]
                .spacing(6),
            )
            .push(
                column![
                    row![
                        text("VAD Noise-Floor Threshold")
                            .size(14)
                            .color(colors.text_muted),
                        space().width(Length::Fill),
                        text(format!(
                            "RMS {:.3} ({:.1} dBFS)",
                            self.settings.vad_rms_threshold, threshold_db
                        ))
                        .size(13)
                        .color(colors.coral_text),
                    ]
                    .align_y(Alignment::Center),
                    slider(
                        0.005_f32..=0.15_f32,
                        self.settings.vad_rms_threshold,
                        Message::SetVadRmsThreshold,
                    )
                    .step(0.005_f32)
                    .style(theme::slider_style),
                ]
                .spacing(6),
            )
            .push(
                column![
                    text("Trailing Silence Auto-Stop")
                        .size(14)
                        .color(colors.text_muted),
                    silence_presets,
                ]
                .spacing(8),
            );

        container(body)
            .width(Length::Fill)
            .padding(20)
            .style(theme::card_style)
            .into()
    }
}

/// Cached Canvas state for the Settings live microphone level meter.
#[derive(Default)]
pub(crate) struct MicMeterCanvasState {
    cache: canvas::Cache,
    last_key: Cell<u64>,
}

/// Iced Canvas program drawing the live microphone level bar and VAD threshold marker.
pub(crate) struct MicMeterProgram {
    pub(crate) meter_ratio: f32,
    pub(crate) vad_threshold_ratio: f32,
    pub(crate) is_speech: bool,
    pub(crate) is_clipping: bool,
    pub(crate) is_active: bool,
    pub(crate) resolved_theme: ResolvedTheme,
}

impl MicMeterProgram {
    fn cache_key(&self, bounds: Rectangle) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.is_active.hash(&mut hasher);
        self.is_speech.hash(&mut hasher);
        self.is_clipping.hash(&mut hasher);
        match self.resolved_theme {
            ResolvedTheme::Light => 0_u8,
            ResolvedTheme::Dark => 1_u8,
        }
        .hash(&mut hasher);
        (self.meter_ratio.clamp(0.0, 1.0) * 200.0)
            .round()
            .to_bits()
            .hash(&mut hasher);
        (self.vad_threshold_ratio.clamp(0.0, 1.0) * 200.0)
            .round()
            .to_bits()
            .hash(&mut hasher);
        (bounds.width.round() as i32).hash(&mut hasher);
        (bounds.height.round() as i32).hash(&mut hasher);
        hasher.finish()
    }
}

impl canvas::Program<Message> for MicMeterProgram {
    type State = MicMeterCanvasState;

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let key = self.cache_key(bounds);
        if state.last_key.get() != key {
            state.last_key.set(key);
            state.cache.clear();
        }

        let geometry = state.cache.draw(renderer, bounds.size(), |frame| {
            let colors = theme::tokens(self.resolved_theme);
            let width = bounds.width.max(1.0);
            let height = bounds.height.max(1.0);

            let track =
                canvas::Path::rounded_rectangle(Point::ORIGIN, Size::new(width, height), 8.0.into());
            frame.fill(&track, colors.card_muted);
            frame.stroke(
                &track,
                canvas::Stroke::default()
                    .with_color(colors.border)
                    .with_width(1.0),
            );

            let clamped_level = self.meter_ratio.clamp(0.0, 1.0);
            if self.is_active && clamped_level > 0.005 {
                let fill_width = (width * clamped_level).max(4.0).min(width);
                let fill_color = if self.is_clipping {
                    colors.danger
                } else if self.is_speech {
                    colors.sage
                } else if clamped_level > 0.78 {
                    colors.amber
                } else {
                    Color::from_rgba(
                        colors.text_muted.r,
                        colors.text_muted.g,
                        colors.text_muted.b,
                        0.55,
                    )
                };
                let level_bar = canvas::Path::rounded_rectangle(
                    Point::new(1.0, 1.0),
                    Size::new((fill_width - 2.0).max(2.0), (height - 2.0).max(2.0)),
                    7.0.into(),
                );
                frame.fill(&level_bar, fill_color);
            }

            let marker_x =
                (width * self.vad_threshold_ratio.clamp(0.02, 0.98)).clamp(2.0, width - 2.0);
            let threshold_line = canvas::Path::line(
                Point::new(marker_x, 2.0),
                Point::new(marker_x, (height - 2.0).max(2.0)),
            );
            frame.stroke(
                &threshold_line,
                canvas::Stroke::default()
                    .with_color(colors.coral)
                    .with_width(2.5),
            );
        });

        vec![geometry]
    }
}
