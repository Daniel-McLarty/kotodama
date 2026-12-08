// SPDX-License-Identifier: MPL-2.0

use std::fmt;
use std::net::IpAddr;

use anyhow::{Context, Result};
use mdns_sd::{ServiceDaemon, ServiceInfo};

use kotodama_core::models::{MDNS_SERVICE_TYPE, SYNC_PROTOCOL_VERSION};

/// Active mDNS / DNS-SD registration advertising Kotodama Desktop on the local network.
pub struct MdnsAdvertiser {
    daemon: ServiceDaemon,
    service_fullname: String,
}

impl fmt::Debug for MdnsAdvertiser {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MdnsAdvertiser")
            .field("service_fullname", &self.service_fullname)
            .finish()
    }
}

impl MdnsAdvertiser {
    /// Registers `_kotodama-sync._tcp.local.` with protocol and host metadata TXT records.
    pub fn register(
        instance_name: &str,
        host_display_name: &str,
        advertise_ip: IpAddr,
        port: u16,
        device_id: &str,
        app_version: &str,
    ) -> Result<Self> {
        let daemon = ServiceDaemon::new().context("Failed to start mDNS service daemon")?;

        let sanitized_host = sanitize_mdns_label(host_display_name);
        let fqdn_host = format!("{sanitized_host}.local.");
        let short_id: String = device_id.chars().take(8).collect();
        let clean_instance = format!(
            "{}-{}",
            sanitize_mdns_label(instance_name),
            if short_id.is_empty() {
                "host"
            } else {
                &short_id
            }
        );

        let protocol_ver = SYNC_PROTOCOL_VERSION.to_string();
        let properties = [
            ("v", protocol_ver.as_str()),
            ("device_id", device_id),
            ("host", host_display_name),
            ("app_version", app_version),
        ];

        let service_info = ServiceInfo::new(
            MDNS_SERVICE_TYPE,
            &clean_instance,
            &fqdn_host,
            advertise_ip,
            port,
            &properties[..],
        )
        .context("Failed to construct mDNS ServiceInfo")?;

        let service_fullname = service_info.get_fullname().to_string();
        daemon
            .register(service_info)
            .context("Failed to register Kotodama LAN sync mDNS service")?;

        Ok(Self {
            daemon,
            service_fullname,
        })
    }
}

impl Drop for MdnsAdvertiser {
    fn drop(&mut self) {
        let _ = self.daemon.unregister(&self.service_fullname);
        let _ = self.daemon.shutdown();
    }
}

fn sanitize_mdns_label(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' {
                ch
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('-');
    if trimmed.is_empty() {
        "kotodama-desktop".to_string()
    } else {
        trimmed.chars().take(48).collect()
    }
}
