// SPDX-License-Identifier: MPL-2.0

use std::fs;
use std::path::Path;

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};

use kotodama_core::models::{PairRequest, PairingQrPayload};
use kotodama_core::scoring::fsrs_bridge::FsrsScheduler;
use kotodama_core::storage::db::KotodamaDb;
use kotodama_core::sync::client::LanSyncClient;

use crate::error::FfiError;
use crate::types::{FfiPairedHostInfo, FfiPairingQrInfo, FfiSyncSummary};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct PersistedPairingState {
    pub base_url: String,
    pub auth_token: String,
    pub host_name: String,
    pub server_device_id: String,
    pub paired_at: DateTime<Utc>,
    pub last_synced_at: Option<DateTime<Utc>>,
}

impl PersistedPairingState {
    pub(crate) fn to_ffi(&self) -> FfiPairedHostInfo {
        FfiPairedHostInfo {
            base_url: self.base_url.clone(),
            host_name: self.host_name.clone(),
            server_device_id: self.server_device_id.clone(),
            paired_at_iso: self.paired_at.to_rfc3339_opts(SecondsFormat::Secs, true),
            last_synced_iso: self
                .last_synced_at
                .map(|ts| ts.to_rfc3339_opts(SecondsFormat::Secs, true)),
        }
    }
}

pub(crate) fn load_pairing_state(path: &Path) -> Result<Option<PersistedPairingState>, FfiError> {
    if !path.is_file() {
        return Ok(None);
    }
    let raw = fs::read_to_string(path).map_err(FfiError::storage)?;
    let parsed: PersistedPairingState = serde_json::from_str(&raw).map_err(FfiError::storage)?;
    Ok(Some(parsed))
}

pub(crate) fn save_pairing_state(
    path: &Path,
    state: &PersistedPairingState,
) -> Result<(), FfiError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(FfiError::storage)?;
    }
    let json = serde_json::to_string_pretty(state).map_err(FfiError::storage)?;
    fs::write(path, json).map_err(FfiError::storage)
}

pub(crate) fn parse_qr_payload(raw_json: &str) -> Result<FfiPairingQrInfo, FfiError> {
    let payload = PairingQrPayload::from_qr_string(raw_json).map_err(FfiError::invalid)?;
    Ok(FfiPairingQrInfo {
        host: payload.host,
        port: payload.port,
        token: payload.token,
        host_name: payload.host_name,
        host_device_id: payload.device_id,
    })
}

pub(crate) fn format_base_url(host: &str, port: u16) -> Result<String, FfiError> {
    let trimmed = host.trim();
    if trimmed.is_empty() {
        return Err(FfiError::invalid("Desktop host address cannot be empty."));
    }
    if port == 0 {
        return Err(FfiError::invalid("Desktop sync port must be between 1 and 65535."));
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        let base = trimmed.trim_end_matches('/');
        return Ok(format!("{base}:{port}"));
    }
    if trimmed.contains(':') && !trimmed.starts_with('[') {
        Ok(format!("http://[{trimmed}]:{port}"))
    } else {
        Ok(format!("http://{trimmed}:{port}"))
    }
}

pub(crate) fn pair_with_desktop(
    db: &KotodamaDb,
    pairing_path: &Path,
    base_url: &str,
    pairing_token: &str,
    device_name: &str,
) -> Result<FfiPairedHostInfo, FfiError> {
    let token = pairing_token.trim();
    if token.is_empty() {
        return Err(FfiError::invalid("Pairing token cannot be empty."));
    }
    let clean_name = if device_name.trim().is_empty() {
        "Android Companion".to_string()
    } else {
        device_name.trim().to_string()
    };
    let device_id = db.device_id().map_err(FfiError::storage)?;
    let req = PairRequest {
        pairing_token: token.to_string(),
        device_id,
        device_name: clean_name,
    };
    let (client, resp) = LanSyncClient::pair(base_url, &req).map_err(FfiError::sync)?;
    let state = PersistedPairingState {
        base_url: client.base_url().to_string(),
        auth_token: client.auth_token().to_string(),
        host_name: resp.host_name,
        server_device_id: resp.server_device_id,
        paired_at: resp.paired_at,
        last_synced_at: None,
    };
    save_pairing_state(pairing_path, &state)?;
    Ok(state.to_ffi())
}

pub(crate) fn run_full_sync(
    db: &mut KotodamaDb,
    pairing_path: &Path,
    audio_cache_dir: &Path,
) -> Result<FfiSyncSummary, FfiError> {
    let mut state = load_pairing_state(pairing_path)?.ok_or_else(|| {
        FfiError::NotFound {
            message: "No paired Kotodama Desktop host is configured yet.".to_string(),
        }
    })?;

    let client = LanSyncClient::new(&state.base_url, &state.auth_token);
    let scheduler = FsrsScheduler::default_scheduler().map_err(FfiError::storage)?;
    let summary = client
        .full_bidirectional_sync(db, audio_cache_dir, &scheduler)
        .map_err(FfiError::sync)?;

    state.last_synced_at = Some(summary.review_sync.synced_at);
    save_pairing_state(pairing_path, &state)?;

    Ok(FfiSyncSummary {
        decks_synced: u32::try_from(summary.manifest_apply.decks_synced).unwrap_or(u32::MAX),
        cards_synced: u32::try_from(summary.manifest_apply.cards_synced).unwrap_or(u32::MAX),
        audio_files_downloaded: u32::try_from(summary.audio_files_downloaded).unwrap_or(u32::MAX),
        audio_files_cached: u32::try_from(summary.audio_files_cached).unwrap_or(u32::MAX),
        reviews_uploaded: u32::try_from(summary.review_sync.review_merge.inserted_reviews)
            .unwrap_or(u32::MAX),
        reviews_downloaded: u32::try_from(summary.manifest_apply.review_merge.inserted_reviews)
            .unwrap_or(u32::MAX),
        current_streak_days: summary.review_sync.streak.current_streak_days,
    })
}
