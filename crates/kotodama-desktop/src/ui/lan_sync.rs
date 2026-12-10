// SPDX-License-Identifier: MPL-2.0

use chrono::{Local, Utc};
use iced::alignment::Horizontal;
use iced::widget::{button, column, container, qr_code, row, space, text, toggler};
use iced::{Alignment, Border, Color, Element, Length, Theme, color};

use kotodama_core::models::LanSyncServerStatus;

use crate::ui::messages::Message;
use crate::ui::modals::render_modal_overlay;
use crate::ui::state::KotodamaApp;
use crate::ui::theme::{self, ThemeTokens};

impl KotodamaApp {
    pub(super) fn render_lan_sync_card(&self, colors: &'static ThemeTokens) -> Element<'_, Message> {
        let (badge_label, badge_text, badge_bg) = if self.is_starting_lan_sync {
            ("Starting...".to_string(), colors.amber, colors.amber_soft)
        } else {
            match &self.lan_sync_status {
                LanSyncServerStatus::Running { port, .. } => (
                    format!("Running · :{port}"),
                    colors.sage,
                    colors.sage_soft,
                ),
                LanSyncServerStatus::Stopped => (
                    "Stopped".to_string(),
                    colors.text_muted,
                    colors.card_muted,
                ),
                LanSyncServerStatus::Error(_) => (
                    "Error".to_string(),
                    colors.danger,
                    colors.danger_soft,
                ),
            }
        };

        let header = row![
            text("Local WiFi Sync")
                .size(18)
                .color(colors.text_primary),
            space().width(Length::Fill),
            container(text(badge_label).size(12).color(badge_text))
                .padding([4, 10])
                .style(theme::badge_style(badge_bg, badge_text)),
        ]
        .align_y(Alignment::Center);

        let mut body = column![
            header,
            text("Sync your decks, recordings from your deck, and learning progress directly with companion devices on the same WiFi network — no cloud servers.")
                .size(14)
                .color(colors.text_muted),
            toggler(self.settings.lan_sync_enabled)
                .label("Enable Local WiFi Sync Server")
                .on_toggle(Message::ToggleLanSync),
        ]
        .spacing(12);

        match &self.lan_sync_status {
            LanSyncServerStatus::Running {
                advertise_host,
                port,
                mdns_active,
                mdns_warning,
            } => {
                let endpoint = if advertise_host.contains(':') && !advertise_host.starts_with('[') {
                    format!("http://[{advertise_host}]:{port}")
                } else {
                    format!("http://{advertise_host}:{port}")
                };

                let mut info_col = column![
                    text(format!("Listening at {endpoint}"))
                        .size(13)
                        .color(colors.text_primary),
                    if *mdns_active {
                        text("mDNS discovery active (_kotodama-sync._tcp.local.)")
                            .size(12)
                            .color(colors.sage)
                    } else {
                        text(
                            mdns_warning
                                .as_deref()
                                .unwrap_or("mDNS discovery disabled; pair using the QR code."),
                        )
                        .size(12)
                        .color(colors.amber)
                    },
                ]
                .spacing(4);

                if let Some(activity) = &self.last_lan_sync_activity {
                    info_col = info_col.push(text(activity).size(12).color(colors.sage));
                }

                body = body
                    .push(
                        container(info_col)
                            .width(Length::Fill)
                            .padding([10, 14])
                            .style(theme::muted_card_style),
                    )
                    .push(
                        row![
                            button(text("Pair New Device (QR Code)").size(14))
                                .padding([10, 16])
                                .style(theme::primary_button_style)
                                .on_press(Message::OpenPairingModal),
                        ]
                        .spacing(10),
                    );
            }
            LanSyncServerStatus::Stopped => {
                if let Some(activity) = &self.last_lan_sync_activity {
                    body = body.push(
                        container(text(activity).size(12).color(colors.text_muted))
                            .width(Length::Fill)
                            .padding([8, 12])
                            .style(theme::muted_card_style),
                    );
                }
            }
            LanSyncServerStatus::Error(err_msg) => {
                body = body.push(
                    container(
                        column![
                            text(format!("LAN sync server error: {err_msg}"))
                                .size(13)
                                .color(colors.danger),
                            button(text("Retry Server Start").size(13))
                                .padding([8, 14])
                                .style(theme::secondary_button_style)
                                .on_press(Message::ToggleLanSync(true)),
                        ]
                        .spacing(8),
                    )
                    .width(Length::Fill)
                    .padding([10, 14])
                    .style(theme::muted_card_style),
                );
            }
        }

        let mut devices_col = column![
            row![
                text("Paired Devices").size(15).color(colors.text_primary),
                space().width(Length::Fill),
                text(format!("{} active", self.paired_devices.len()))
                    .size(12)
                    .color(colors.text_muted),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(8);

        if self.paired_devices.is_empty() {
            devices_col = devices_col.push(
                text("No companion devices paired yet. Enable Local WiFi Sync and scan the QR code from Kotodama Companion.")
                    .size(13)
                    .color(colors.text_muted),
            );
        } else {
            for device in &self.paired_devices {
                let short_id: String = device.device_id.chars().take(8).collect();
                let paired_label = device
                    .paired_at
                    .with_timezone(&Local)
                    .format("%Y-%m-%d %H:%M")
                    .to_string();
                let synced_label = device
                    .last_synced_at
                    .map(|ts| {
                        ts.with_timezone(&Local)
                            .format("%Y-%m-%d %H:%M")
                            .to_string()
                    })
                    .unwrap_or_else(|| "Never synced".to_string());

                devices_col = devices_col.push(
                    container(
                        row![
                            column![
                                text(format!("{} ({short_id})", device.device_name))
                                    .size(14)
                                    .color(colors.text_primary),
                                text(format!(
                                    "Paired {paired_label} · Last sync: {synced_label}"
                                ))
                                .size(12)
                                .color(colors.text_muted),
                            ]
                            .spacing(2)
                            .width(Length::Fill),
                            button(text("Revoke").size(12))
                                .padding([6, 12])
                                .style(theme::danger_button_style)
                                .on_press(Message::RevokePairedDevice(device.device_id.clone())),
                        ]
                        .spacing(12)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([10, 14])
                    .style(theme::muted_card_style),
                );
            }
        }

        body = body.push(devices_col);

        container(body)
            .width(Length::Fill)
            .padding(20)
            .style(theme::card_style)
            .into()
    }

    pub(super) fn render_pairing_modal(&self, colors: &'static ThemeTokens) -> Element<'_, Message> {
        let header = row![
            column![
                text("Pair Companion Device")
                    .size(20)
                    .color(colors.text_primary),
                text("Scan this single-use QR code from Kotodama Companion on the same WiFi network.")
                    .size(13)
                    .color(colors.text_muted),
            ]
            .spacing(4)
            .width(Length::Fill),
            button(text("Close").size(13))
                .padding([8, 16])
                .style(theme::secondary_button_style)
                .on_press(Message::ClosePairingModal),
        ]
        .spacing(12)
        .align_y(Alignment::Center);

        let qr_section: Element<'_, Message> = if let Some(qr_data) = &self.pairing_qr_data {
            let qr_widget = qr_code(qr_data)
                .cell_size(5)
                .style(|_theme: &Theme| qr_code::Style {
                    cell: color!(0x1C, 0x19, 0x17),
                    background: Color::WHITE,
                });
            container(qr_widget)
                .padding(16)
                .style(qr_quiet_zone_style)
                .into()
        } else {
            container(
                text("QR pairing payload unavailable.")
                    .size(14)
                    .color(colors.danger),
            )
            .padding(20)
            .style(theme::muted_card_style)
            .into()
        };

        let (expiry_label, expiry_color) = match self.pairing_expires_at {
            Some(expires_at) => {
                let remaining_secs = expires_at.signed_duration_since(Utc::now()).num_seconds();
                if remaining_secs > 0 {
                    let mins = remaining_secs / 60;
                    let secs = remaining_secs % 60;
                    (
                        format!("Expires in {mins}m {secs:02}s · Single-use token"),
                        colors.sage,
                    )
                } else {
                    (
                        "Pairing token expired — click Regenerate QR Code.".to_string(),
                        colors.danger,
                    )
                }
            }
            None => (
                "No active token — click Regenerate QR Code.".to_string(),
                colors.amber,
            ),
        };

        let copy_label = if self.pairing_code_copied {
            "Copied Pairing Code!"
        } else {
            "Copy Pairing Code"
        };

        let actions = row![
            button(text("Regenerate QR Code").size(13))
                .padding([8, 14])
                .style(theme::primary_button_style)
                .on_press(Message::RegeneratePairingToken),
            button(text(copy_label).size(13))
                .padding([8, 14])
                .style(theme::secondary_button_style)
                .on_press(Message::CopyPairingPayload),
        ]
        .spacing(10)
        .align_y(Alignment::Center);

        let mut content = column![
            header,
            container(
                column![
                    qr_section,
                    text(expiry_label).size(13).color(expiry_color),
                    actions,
                ]
                .spacing(12)
                .align_x(Horizontal::Center),
            )
            .width(Length::Fill)
            .align_x(Horizontal::Center),
        ]
        .spacing(16)
        .width(Length::Fill);

        if let Some(payload) = &self.pairing_payload {
            content = content.push(
                container(
                    column![
                        text("Manual Pairing Details")
                            .size(13)
                            .color(colors.text_primary),
                        text(format!("Host: {}:{}", payload.host, payload.port))
                            .size(12)
                            .color(colors.text_muted),
                        text(format!("Server Name: {}", payload.host_name))
                            .size(12)
                            .color(colors.text_muted),
                        text(format!("Token: {}", payload.token))
                            .size(11)
                            .color(colors.text_muted),
                    ]
                    .spacing(4),
                )
                .width(Length::Fill)
                .padding(14)
                .style(theme::muted_card_style),
            );
        }

        let dialog = container(content)
            .max_width(540)
            .width(Length::Fill)
            .padding(24)
            .style(theme::modal_dialog_style);

        render_modal_overlay(dialog.into())
    }
}

fn qr_quiet_zone_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Color::WHITE.into()),
        border: Border {
            color: color!(0xD6, 0xCE, 0xC2),
            width: 1.0,
            radius: 12.0.into(),
        },
        ..container::Style::default()
    }
}
