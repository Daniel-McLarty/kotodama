// SPDX-License-Identifier: MPL-2.0

use std::ops::ControlFlow;
use std::sync::Arc;

use chrono::Utc;
use iced::Task;
use iced::widget::qr_code;

use kotodama_core::models::{
    DEFAULT_PAIRING_TOKEN_TTL_SECS, LanSyncServerStatus, PairedDevice,
};
use kotodama_core::storage::db::KotodamaDb;
use kotodama_core::sync::protocol::default_host_display_name;

use crate::sync::{LanSyncHostEvent, LanSyncServerConfig, LanSyncServerHandle};
use crate::ui::messages::Message;
use crate::ui::state::{KotodamaApp, run_blocking};

impl KotodamaApp {
    pub(crate) fn handle_sync_message(
        &mut self,
        message: Message,
    ) -> ControlFlow<Task<Message>, Message> {
        match message {
            Message::ToggleLanSync(enabled) => {
                self.settings.lan_sync_enabled = enabled;
                self.persist_settings();
                if enabled {
                    return ControlFlow::Break(self.launch_start_lan_sync_server());
                }
                self.stop_lan_sync_server();
            }
            Message::LanSyncServerStarted(result) => {
                self.is_starting_lan_sync = false;
                if !self.settings.lan_sync_enabled {
                    if let Ok(handle) = result {
                        handle.stop();
                    }
                    self.lan_sync_status = LanSyncServerStatus::Stopped;
                    return ControlFlow::Break(Task::none());
                }

                match result {
                    Ok(handle) => {
                        handle.update_media_dir(self.resolve_active_media_dir());
                        self.lan_sync_status = handle.status();
                        self.lan_sync_handle = Some(handle);
                        return ControlFlow::Break(self.launch_refresh_paired_devices());
                    }
                    Err(err_msg) => {
                        self.lan_sync_handle = None;
                        self.lan_sync_status = LanSyncServerStatus::Error(err_msg.clone());
                        self.report_error_message(
                            "Local WiFi Sync Server Failed",
                            err_msg,
                            Some("Check local firewall/network settings and toggle Local WiFi Sync to retry.".to_string()),
                        );
                    }
                }
            }
            Message::OpenPairingModal => {
                if self.lan_sync_handle.is_none() {
                    self.report_warning(
                        "Local WiFi Sync Is Stopped",
                        "Enable Local WiFi Sync before generating a pairing QR code.",
                        None,
                    );
                    return ControlFlow::Break(Task::none());
                }
                if self.refresh_pairing_qr_state() {
                    self.show_pairing_modal = true;
                }
            }
            Message::ClosePairingModal => {
                self.clear_pairing_modal_state();
            }
            Message::RegeneratePairingToken => {
                self.refresh_pairing_qr_state();
            }
            Message::CopyPairingPayload => {
                if let Some(payload) = &self.pairing_payload {
                    match payload.to_qr_string() {
                        Ok(json) => {
                            self.pairing_code_copied = true;
                            return ControlFlow::Break(iced::clipboard::write(json));
                        }
                        Err(err) => {
                            self.report_error(
                                "Could Not Encode Pairing Payload",
                                &err,
                                None,
                            );
                        }
                    }
                }
            }
            Message::RevokePairedDevice(device_id) => {
                let db_path = match self.resolve_db_path() {
                    Ok(path) => path,
                    Err(err) => {
                        self.report_error("Database Unavailable", &err, None);
                        return ControlFlow::Break(Task::none());
                    }
                };
                return ControlFlow::Break(Task::perform(
                    run_blocking(move || {
                        let mut db = KotodamaDb::open(&db_path)?;
                        db.revoke_paired_device(&device_id, Utc::now())?;
                        db.list_paired_devices()
                    }),
                    Message::PairedDevicesLoaded,
                ));
            }
            Message::PairedDevicesLoaded(result) => match result {
                Ok(devices) => {
                    self.paired_devices = devices;
                }
                Err(err_msg) => {
                    self.report_warning("Could Not Refresh Paired Devices", err_msg, None);
                }
            },
            Message::LanSyncPollTick => {
                let events = self
                    .lan_sync_handle
                    .as_ref()
                    .map(|handle| handle.drain_events())
                    .unwrap_or_default();

                if events.is_empty() {
                    return ControlFlow::Break(Task::none());
                }

                let mut tasks = vec![self.launch_refresh_paired_devices()];
                let mut needs_dashboard_refresh = false;
                for event in events {
                    match event {
                        LanSyncHostEvent::DevicePaired { device_name, .. } => {
                            self.last_lan_sync_activity =
                                Some(format!("Paired companion device '{device_name}'."));
                            if self.show_pairing_modal {
                                self.clear_pairing_modal_state();
                            }
                        }
                        LanSyncHostEvent::ReviewsMerged {
                            device_name,
                            inserted_reviews,
                            replayed_cards,
                        } => {
                            self.last_lan_sync_activity = Some(format!(
                                "Synced {inserted_reviews} review(s) from '{device_name}' ({replayed_cards} card(s) replayed)."
                            ));
                            needs_dashboard_refresh = true;
                        }
                    }
                }
                if needs_dashboard_refresh {
                    tasks.push(self.launch_dashboard_refresh());
                }
                return ControlFlow::Break(Task::batch(tasks));
            }
            other => return ControlFlow::Continue(other),
        }
        ControlFlow::Break(Task::none())
    }

    pub(crate) fn launch_start_lan_sync_server(&mut self) -> Task<Message> {
        if self.is_starting_lan_sync || self.lan_sync_handle.is_some() {
            return Task::none();
        }
        let db_path = match self.resolve_db_path() {
            Ok(path) => path,
            Err(err) => {
                self.lan_sync_status = LanSyncServerStatus::Error(format!("{err:#}"));
                self.report_error(
                    "Local WiFi Sync Unavailable",
                    &err,
                    Some("A writable local database directory is required for LAN sync.".to_string()),
                );
                return Task::none();
            }
        };

        let mut config = LanSyncServerConfig::for_lan(
            db_path,
            self.resolve_active_media_dir(),
            self.settings.lan_sync_port,
        );
        config.pairing_ttl_secs = DEFAULT_PAIRING_TOKEN_TTL_SECS;
        if let Some(custom_host) = self
            .settings
            .lan_sync_host_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            config.host_name = custom_host.to_string();
        } else {
            config.host_name = default_host_display_name();
        }

        self.is_starting_lan_sync = true;
        self.lan_sync_status = LanSyncServerStatus::Stopped;
        Task::perform(
            async move {
                LanSyncServerHandle::start(config)
                    .await
                    .map(Arc::new)
                    .map_err(|err| format!("{err:#}"))
            },
            Message::LanSyncServerStarted,
        )
    }

    pub(super) fn stop_lan_sync_server(&mut self) {
        self.is_starting_lan_sync = false;
        self.clear_pairing_modal_state();
        if let Some(handle) = self.lan_sync_handle.take() {
            handle.stop();
        }
        self.lan_sync_status = LanSyncServerStatus::Stopped;
    }

    pub(super) fn sync_lan_server_media_dir(&self) {
        if let Some(handle) = &self.lan_sync_handle {
            handle.update_media_dir(self.resolve_active_media_dir());
        }
    }

    fn launch_refresh_paired_devices(&self) -> Task<Message> {
        let Some(db_path) = self.resolve_db_path_opt() else {
            return Task::none();
        };
        Task::perform(
            run_blocking(move || -> anyhow::Result<Vec<PairedDevice>> {
                let db = KotodamaDb::open(&db_path)?;
                db.list_paired_devices()
            }),
            Message::PairedDevicesLoaded,
        )
    }

    fn refresh_pairing_qr_state(&mut self) -> bool {
        let Some(handle) = &self.lan_sync_handle else {
            return false;
        };
        match handle.issue_pairing_qr() {
            Ok((payload, expires_at)) => match payload.to_qr_string() {
                Ok(qr_json) => match qr_code::Data::new(&qr_json) {
                    Ok(data) => {
                        self.pairing_qr_data = Some(data);
                        self.pairing_payload = Some(payload);
                        self.pairing_expires_at = Some(expires_at);
                        self.pairing_code_copied = false;
                        true
                    }
                    Err(err) => {
                        self.report_error_message(
                            "QR Code Generation Failed",
                            format!("{err}"),
                            None,
                        );
                        false
                    }
                },
                Err(err) => {
                    self.report_error("Invalid Pairing Payload", &err, None);
                    false
                }
            },
            Err(err) => {
                self.report_error("Could Not Issue Pairing Token", &err, None);
                false
            }
        }
    }

    pub(super) fn clear_pairing_modal_state(&mut self) {
        if let Some(handle) = &self.lan_sync_handle {
            handle.invalidate_pairing_token();
        }
        self.show_pairing_modal = false;
        self.pairing_qr_data = None;
        self.pairing_payload = None;
        self.pairing_expires_at = None;
        self.pairing_code_copied = false;
    }
}
