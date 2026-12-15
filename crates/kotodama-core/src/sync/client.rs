// SPDX-License-Identifier: MPL-2.0

use std::fs;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::anki::validator::compute_file_sha256;
use crate::models::{
    FullSyncSummary, PairRequest, PairResponse, PairingQrPayload, ReviewSyncRequest,
    ReviewSyncResponse, SyncManifest,
};
use crate::scoring::fsrs_bridge::FsrsScheduler;
use crate::storage::db::KotodamaDb;
use crate::sync::auth::{is_valid_sha256_hex, sha256_hex};

const SYNC_MAX_JSON_BYTES: u64 = 64 * 1024 * 1024;
const SYNC_MAX_AUDIO_BYTES: u64 = 32 * 1024 * 1024;

/// Blocking HTTP client for Kotodama companion devices syncing with a desktop LAN host.
#[derive(Debug, Clone)]
pub struct LanSyncClient {
    base_url: String,
    auth_token: String,
    agent: ureq::Agent,
}

impl LanSyncClient {
    /// Creates an authenticated LAN sync client targeting `base_url` with bearer `auth_token`.
    pub fn new(base_url: impl Into<String>, auth_token: impl Into<String>) -> Self {
        Self {
            base_url: normalize_base_url(&base_url.into()),
            auth_token: auth_token.into(),
            agent: build_sync_agent(),
        }
    }

    /// Pairs with the desktop host described in `qr` and returns an authenticated client.
    pub fn pair_with_qr_payload(
        qr: &PairingQrPayload,
        device_id: &str,
        device_name: &str,
    ) -> Result<(Self, PairResponse)> {
        qr.validate()?;
        let req = PairRequest {
            pairing_token: qr.token.clone(),
            device_id: device_id.to_string(),
            device_name: device_name.to_string(),
        };
        Self::pair(&qr.base_url(), &req)
    }

    /// Exchanges a one-time pairing token at `POST /sync/pair` for a persistent device bearer token.
    pub fn pair(base_url: &str, request: &PairRequest) -> Result<(Self, PairResponse)> {
        let normalized = normalize_base_url(base_url);
        let url = format!("{normalized}/sync/pair");
        let agent = build_sync_agent();
        let mut response = agent
            .post(&url)
            .send_json(request)
            .with_context(|| format!("Pairing request to {url} failed"))?;
        let pair_resp: PairResponse = response
            .body_mut()
            .with_config()
            .limit(SYNC_MAX_JSON_BYTES)
            .read_json()
            .context("Failed to decode PairResponse JSON from desktop host")?;
        let client = Self {
            base_url: normalized,
            auth_token: pair_resp.auth_token.clone(),
            agent,
        };
        Ok((client, pair_resp))
    }

    /// Returns the desktop sync host base URL configured on this client.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Returns the bearer token held by this paired client.
    pub fn auth_token(&self) -> &str {
        &self.auth_token
    }

    /// Fetches the desktop host's [`SyncManifest`] via `GET /sync/manifest`.
    pub fn fetch_manifest(&self) -> Result<SyncManifest> {
        let url = format!("{}/sync/manifest", self.base_url);
        let mut response = self
            .agent
            .get(&url)
            .header("Authorization", &self.bearer_header())
            .call()
            .with_context(|| format!("GET {url} failed"))?;
        response
            .body_mut()
            .with_config()
            .limit(SYNC_MAX_JSON_BYTES)
            .read_json()
            .context("Failed to decode SyncManifest JSON from desktop host")
    }

    /// Downloads raw audio bytes by SHA-256 via `GET /sync/audio/:sha256` and verifies the digest.
    pub fn download_audio(&self, sha256: &str) -> Result<Vec<u8>> {
        let trimmed = sha256.trim();
        let url = format!("{}/sync/audio/{trimmed}", self.base_url);
        let mut response = self
            .agent
            .get(&url)
            .header("Authorization", &self.bearer_header())
            .call()
            .with_context(|| format!("GET {url} failed"))?;
        let bytes = response
            .body_mut()
            .with_config()
            .limit(SYNC_MAX_AUDIO_BYTES)
            .read_to_vec()
            .with_context(|| format!("Failed to read audio bytes from {url}"))?;
        let actual_sha = sha256_hex(&bytes);
        if actual_sha != trimmed {
            bail!(
                "Downloaded audio SHA-256 mismatch: expected {trimmed}, got {actual_sha}"
            );
        }
        Ok(bytes)
    }

    /// Downloads only audio clips missing (or hash-mismatched) in `local_audio_cache_dir`.
    pub fn sync_missing_audio(
        &self,
        manifest: &SyncManifest,
        local_audio_cache_dir: &Path,
    ) -> Result<(usize, usize)> {
        fs::create_dir_all(local_audio_cache_dir).with_context(|| {
            format!(
                "Failed to create audio cache directory at {}",
                local_audio_cache_dir.display()
            )
        })?;

        let mut downloaded = 0_usize;
        let mut cached = 0_usize;

        for entry in &manifest.audio_files {
            if !is_valid_sha256_hex(&entry.sha256) {
                continue;
            }
            let target_path = local_audio_cache_dir.join(&entry.sha256);
            if target_path.is_file()
                && compute_file_sha256(&target_path).is_ok_and(|digest| digest == entry.sha256)
            {
                cached = cached.saturating_add(1);
                continue;
            }

            let bytes = self.download_audio(&entry.sha256)?;
            fs::write(&target_path, &bytes).with_context(|| {
                format!("Failed to write cached audio clip {}", target_path.display())
            })?;
            downloaded = downloaded.saturating_add(1);
        }

        Ok((downloaded, cached))
    }

    /// Pushes local review events and LWW records to `POST /sync/reviews`.
    pub fn push_reviews(&self, request: &ReviewSyncRequest) -> Result<ReviewSyncResponse> {
        let url = format!("{}/sync/reviews", self.base_url);
        let mut response = self
            .agent
            .post(&url)
            .header("Authorization", &self.bearer_header())
            .send_json(request)
            .with_context(|| format!("POST {url} failed"))?;
        response
            .body_mut()
            .with_config()
            .limit(SYNC_MAX_JSON_BYTES)
            .read_json()
            .context("Failed to decode ReviewSyncResponse JSON from desktop host")
    }

    /// Runs a complete bidirectional sync cycle: fetch manifest, download missing audio, push reviews, and merge host updates.
    pub fn full_bidirectional_sync(
        &self,
        db: &mut KotodamaDb,
        local_audio_cache_dir: &Path,
        scheduler: &FsrsScheduler,
    ) -> Result<FullSyncSummary> {
        let manifest = self.fetch_manifest()?;
        let manifest_apply = db.apply_synced_manifest(&manifest, scheduler)?;
        let (audio_files_downloaded, audio_files_cached) =
            self.sync_missing_audio(&manifest, local_audio_cache_dir)?;

        let review_request = ReviewSyncRequest {
            device_id: db.device_id()?,
            review_events: db.export_review_events()?,
            exclusions: db.export_lww_exclusions()?,
            field_mappings: db.export_lww_field_mappings()?,
            settings: db.export_lww_settings()?,
            skill_profile: Some(db.load_skill_profile()?),
        };
        let review_sync = self.push_reviews(&review_request)?;
        db.merge_review_events(&review_sync.server_review_events, scheduler)?;
        if let Some(incoming_profile) = review_sync.skill_profile.as_ref() {
            let _ = db.merge_skill_profile(incoming_profile)?;
        }
        let _ = db.recompute_daily_streak_from_review_logs(chrono::Local::now().date_naive())?;

        Ok(FullSyncSummary {
            manifest_apply,
            audio_files_downloaded,
            audio_files_cached,
            review_sync,
        })
    }

    fn bearer_header(&self) -> String {
        format!("Bearer {}", self.auth_token)
    }
}

fn build_sync_agent() -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_global(Some(Duration::from_secs(30)))
        .build();
    config.into()
}

fn normalize_base_url(base_url: &str) -> String {
    base_url.trim().trim_end_matches('/').to_string()
}
