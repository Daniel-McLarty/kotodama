// SPDX-License-Identifier: MPL-2.0

//! Embedded Desktop Local WiFi Sync HTTP server and mDNS service advertiser.

/// mDNS / DNS-SD advertisement for `_kotodama-sync._tcp.local.`.
pub mod mdns;
/// Embedded Axum HTTP host exposing `/sync/pair`, `/sync/manifest`, `/sync/audio`, and `/sync/reviews`.
pub mod server;

pub use server::{LanSyncHostEvent, LanSyncServerConfig, LanSyncServerHandle};
