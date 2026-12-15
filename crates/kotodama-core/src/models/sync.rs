// SPDX-License-Identifier: MPL-2.0

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::anki::{AudioQualityIssue, FieldMapping};
use super::curriculum::LearnerSkillProfile;
use super::storage::{
    DailyStreak, LwwExclusionRecord, LwwFieldMappingRecord, LwwMergeOutcome, LwwSettingRecord,
    ReviewMergeReport, SyncReviewEvent,
};

/// Wire protocol version for Kotodama LAN WiFi sync endpoints and QR pairing payloads.
pub const SYNC_PROTOCOL_VERSION: u32 = 1;

/// mDNS / DNS-SD service type advertised by Kotodama Desktop's LAN sync host.
pub const MDNS_SERVICE_TYPE: &str = "_kotodama-sync._tcp.local.";

/// Default TCP port preferred by Kotodama Desktop's local WiFi sync server.
pub const DEFAULT_LAN_SYNC_PORT: u16 = 48721;

/// Default time-to-live in seconds for single-use QR pairing tokens.
pub const DEFAULT_PAIRING_TOKEN_TTL_SECS: u64 = 300;

/// Serde default helper returning [`DEFAULT_LAN_SYNC_PORT`].
pub const fn default_lan_sync_port() -> u16 {
    DEFAULT_LAN_SYNC_PORT
}

/// Companion device record persisted on the desktop host after successful QR pairing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairedDevice {
    /// Persistent client-generated UUID identifying the companion device.
    pub device_id: String,
    /// Human-readable device label presented during pairing (e.g., `"Pixel 8"`).
    pub device_name: String,
    /// UTC timestamp when the device was paired.
    pub paired_at: DateTime<Utc>,
    /// UTC timestamp of the most recent authenticated sync request from this device.
    pub last_synced_at: Option<DateTime<Utc>>,
}

/// One-time QR pairing payload encoded for scanning by a companion device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingQrPayload {
    /// Sync protocol version (`SYNC_PROTOCOL_VERSION`).
    pub v: u32,
    /// LAN IPv4/IPv6 address or hostname where the desktop host is reachable.
    pub host: String,
    /// TCP port listening for LAN sync HTTP requests.
    pub port: u16,
    /// Single-use high-entropy pairing token exchanged at `POST /sync/pair`.
    pub token: String,
    /// Desktop host's persistent `device_id` UUID.
    pub device_id: String,
    /// Human-readable desktop host label displayed on the companion device.
    pub host_name: String,
}

impl PairingQrPayload {
    /// Validates all required pairing payload fields before display or network use.
    pub fn validate(&self) -> Result<()> {
        if self.v != SYNC_PROTOCOL_VERSION {
            bail!(
                "Unsupported sync protocol version {}; expected {}",
                self.v,
                SYNC_PROTOCOL_VERSION
            );
        }
        if self.host.trim().is_empty() {
            bail!("Pairing host cannot be empty");
        }
        if self.port == 0 {
            bail!("Pairing port cannot be zero");
        }
        if self.token.trim().is_empty() {
            bail!("Pairing token cannot be empty");
        }
        if self.device_id.trim().is_empty() {
            bail!("Host device_id cannot be empty");
        }
        if self.host_name.trim().is_empty() {
            bail!("Host display name cannot be empty");
        }
        Ok(())
    }

    /// Serializes this pairing payload into compact JSON suitable for QR encoding.
    pub fn to_qr_string(&self) -> Result<String> {
        self.validate()?;
        serde_json::to_string(self).context("Failed to serialize PairingQrPayload to JSON")
    }

    /// Parses and validates a QR pairing payload from scanned or pasted JSON text.
    pub fn from_qr_string(raw: &str) -> Result<Self> {
        let payload: Self = serde_json::from_str(raw.trim())
            .context("Failed to parse Kotodama pairing QR payload JSON")?;
        payload.validate()?;
        Ok(payload)
    }

    /// Formats the HTTP base URL for reaching the desktop sync host (`http://host:port`).
    pub fn base_url(&self) -> String {
        let trimmed = self.host.trim();
        if trimmed.contains(':') && !trimmed.starts_with('[') {
            format!("http://[{trimmed}]:{}", self.port)
        } else {
            format!("http://{trimmed}:{}", self.port)
        }
    }
}

/// Request body sent by a companion device to exchange a one-time QR token for a bearer token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairRequest {
    /// Single-use pairing token scanned from the desktop QR modal.
    pub pairing_token: String,
    /// Persistent client-generated UUID identifying the companion device.
    pub device_id: String,
    /// Human-readable companion device name (e.g., `"Android Phone"`).
    pub device_name: String,
}

/// Response returned by `POST /sync/pair` upon accepting a valid one-time pairing token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairResponse {
    /// Sync protocol version negotiated with the desktop host.
    pub protocol_version: u32,
    /// Desktop host's persistent `device_id` UUID.
    pub server_device_id: String,
    /// Human-readable desktop host display name.
    pub host_name: String,
    /// Long-lived bearer token scoped to this paired device until revoked.
    pub auth_token: String,
    /// UTC timestamp when pairing was recorded on the host.
    pub paired_at: DateTime<Utc>,
}

/// Portable deck configuration exported over LAN sync without desktop-only filesystem paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncedDeckConfig {
    /// Anki deck name.
    pub deck_name: String,
    /// Note field mappings used for display and scoring.
    pub field_mapping: FieldMapping,
    /// Timestamp of the last Anki sync on the desktop host.
    pub last_synced_at: Option<DateTime<Utc>>,
    /// Count of cards flagged during audio pre-flight validation.
    pub flagged_audio_count: usize,
    /// Whether this deck is currently active for practice.
    pub is_active: bool,
    /// Millisecond Unix timestamp of the last local modification.
    pub updated_at_ms: i64,
    /// Tombstone flag (`true` means the deck configuration was deleted).
    pub deleted: bool,
}

/// Portable card metadata and content-addressed audio hashes synced across devices.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncedCardRecord {
    /// Owning Anki deck name.
    pub deck_name: String,
    /// Anki card ID.
    pub card_id: i64,
    /// Anki note ID.
    pub note_id: i64,
    /// Target Japanese word or expression.
    pub word: String,
    /// Target kana reading.
    pub kana: String,
    /// Optional example sentence text.
    pub sentence: Option<String>,
    /// Optional example sentence kana or furigana reading.
    pub sentence_kana: Option<String>,
    /// Reference word audio filename.
    pub word_audio: String,
    /// Content SHA-256 hex digest of `word_audio`, when available.
    pub word_audio_sha256: Option<String>,
    /// Optional reference sentence audio filename.
    pub sentence_audio: Option<String>,
    /// Content SHA-256 hex digest of `sentence_audio`, when available.
    pub sentence_audio_sha256: Option<String>,
    /// Anki card queue value (`2` for graduated review cards).
    pub anki_queue: i32,
    /// Audio quality pre-flight flags detected on the desktop host.
    pub audio_issues: Vec<AudioQualityIssue>,
    /// Millisecond Unix timestamp of the last modification.
    pub updated_at_ms: i64,
    /// Tombstone flag (`true` means the card was removed from the active collection).
    pub deleted: bool,
}

/// Content-addressed audio asset advertised in [`SyncManifest`] for incremental companion download.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioManifestEntry {
    /// Lowercase hex SHA-256 digest identifying the audio clip bytes.
    pub sha256: String,
    /// Representative original filename (used for format/extension hints).
    pub filename: String,
    /// File size in bytes when present on the host's media directory.
    pub size_bytes: u64,
}

/// Complete deck, audio, LWW metadata, and review log snapshot returned by `GET /sync/manifest`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncManifest {
    /// Sync protocol version (`SYNC_PROTOCOL_VERSION`).
    pub protocol_version: u32,
    /// Desktop host's persistent `device_id` UUID.
    pub server_device_id: String,
    /// Human-readable desktop host display name.
    pub host_name: String,
    /// UTC timestamp when this manifest was generated.
    pub generated_at: DateTime<Utc>,
    /// Portable deck configurations and tombstones.
    pub decks: Vec<SyncedDeckConfig>,
    /// Portable card records with content-addressed audio SHA-256 digests.
    pub cards: Vec<SyncedCardRecord>,
    /// Unique audio clips referenced by non-deleted cards.
    pub audio_files: Vec<AudioManifestEntry>,
    /// LWW per-deck card exclusions and tombstones.
    pub exclusions: Vec<LwwExclusionRecord>,
    /// LWW per-deck field mappings and tombstones.
    pub field_mappings: Vec<LwwFieldMappingRecord>,
    /// LWW application setting entries and tombstones.
    pub settings: Vec<LwwSettingRecord>,
    /// Append-only pronunciation review events and child mora attempts.
    pub review_events: Vec<SyncReviewEvent>,
    /// Host daily streak summary at manifest generation time.
    pub streak: DailyStreak,
    /// Optional learner skill profile snapshot synced across devices.
    #[serde(default)]
    pub skill_profile: Option<LearnerSkillProfile>,
}

/// Request payload sent by a companion device to `POST /sync/reviews`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReviewSyncRequest {
    /// Companion device UUID submitting offline reviews and LWW mutations.
    pub device_id: String,
    /// Offline review events and child mora attempts recorded on the companion device.
    #[serde(default)]
    pub review_events: Vec<SyncReviewEvent>,
    /// LWW per-deck card exclusions or tombstones modified on the companion device.
    #[serde(default)]
    pub exclusions: Vec<LwwExclusionRecord>,
    /// LWW per-deck field mappings or tombstones modified on the companion device.
    #[serde(default)]
    pub field_mappings: Vec<LwwFieldMappingRecord>,
    /// LWW settings records or tombstones modified on the companion device.
    #[serde(default)]
    pub settings: Vec<LwwSettingRecord>,
    /// Optional companion learner skill profile merged via LWW per skill.
    #[serde(default)]
    pub skill_profile: Option<LearnerSkillProfile>,
}

/// Response returned by `POST /sync/reviews` containing merge counts and authoritative merged logs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReviewSyncResponse {
    /// Desktop host's persistent `device_id` UUID.
    pub server_device_id: String,
    /// UTC timestamp when the merge completed on the host.
    pub synced_at: DateTime<Utc>,
    /// Deduplication and FSRS replay counts for incoming review events.
    pub review_merge: ReviewMergeReport,
    /// LWW merge summary for card exclusions.
    pub exclusions_merge: LwwMergeOutcome,
    /// LWW merge summary for per-deck field mappings.
    pub field_mappings_merge: LwwMergeOutcome,
    /// LWW merge summary for synced settings.
    pub settings_merge: LwwMergeOutcome,
    /// Complete post-merge review event log from the desktop host for companion convergence.
    pub server_review_events: Vec<SyncReviewEvent>,
    /// Recomputed daily streak summary on the desktop host.
    pub streak: DailyStreak,
    /// Merged learner skill profile returned by the desktop host.
    #[serde(default)]
    pub skill_profile: Option<LearnerSkillProfile>,
}

/// Summary returned after applying a [`SyncManifest`] to a local SQLite database.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestApplyReport {
    /// Number of deck records inserted or updated.
    pub decks_synced: usize,
    /// Number of card records inserted, updated, or tombstoned.
    pub cards_synced: usize,
    /// Deduplication and FSRS replay report for manifest review events.
    pub review_merge: ReviewMergeReport,
    /// LWW merge summary for card exclusions.
    pub exclusions_merge: LwwMergeOutcome,
    /// LWW merge summary for field mappings.
    pub field_mappings_merge: LwwMergeOutcome,
    /// LWW merge summary for settings.
    pub settings_merge: LwwMergeOutcome,
}

/// End-to-end summary of a companion full bidirectional LAN sync cycle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FullSyncSummary {
    /// Result of applying the downloaded manifest to local SQLite.
    pub manifest_apply: ManifestApplyReport,
    /// Number of missing audio clips downloaded over HTTP.
    pub audio_files_downloaded: usize,
    /// Number of audio clips already present locally with matching SHA-256.
    pub audio_files_cached: usize,
    /// Result of pushing local reviews and merging host updates.
    pub review_sync: ReviewSyncResponse,
}

/// Runtime status of the embedded Desktop Local WiFi Sync HTTP & mDNS host.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum LanSyncServerStatus {
    /// Local WiFi sync server is disabled or stopped.
    #[default]
    Stopped,
    /// Local WiFi sync server is actively listening on the LAN.
    Running {
        /// LAN IP address advertised in QR codes and Settings.
        advertise_host: String,
        /// Bound TCP port.
        port: u16,
        /// Whether `_kotodama-sync._tcp.local.` mDNS advertisement succeeded.
        mdns_active: bool,
        /// Non-fatal mDNS initialization warning when multicast advertisement is unavailable.
        mdns_warning: Option<String>,
    },
    /// Server startup failed with a recoverable error message.
    Error(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::sample_time;

    #[test]
    fn pairing_qr_payload_round_trips_validates_and_formats_ipv4_and_ipv6_urls() -> Result<()> {
        let ipv4 = PairingQrPayload {
            v: SYNC_PROTOCOL_VERSION,
            host: "192.168.1.42".to_string(),
            port: DEFAULT_LAN_SYNC_PORT,
            token: "secret-token-123".to_string(),
            device_id: "desktop-uuid-1".to_string(),
            host_name: "Daniel Linux".to_string(),
        };
        let encoded = ipv4.to_qr_string()?;
        let decoded = PairingQrPayload::from_qr_string(&encoded)?;
        assert_eq!(decoded, ipv4);
        assert_eq!(decoded.base_url(), "http://192.168.1.42:48721");

        let ipv6 = PairingQrPayload {
            host: "fe80::1".to_string(),
            ..ipv4.clone()
        };
        assert_eq!(ipv6.base_url(), "http://[fe80::1]:48721");

        let mut bad_version = ipv4.clone();
        bad_version.v = 99;
        assert!(bad_version.validate().is_err());

        let mut blank_token = ipv4;
        blank_token.token = "   ".to_string();
        assert!(blank_token.validate().is_err());
        Ok(())
    }

    #[test]
    fn sync_dtos_round_trip_json() -> Result<()> {
        let now = sample_time();
        let req = ReviewSyncRequest {
            device_id: "android-1".to_string(),
            review_events: Vec::new(),
            exclusions: Vec::new(),
            field_mappings: Vec::new(),
            settings: Vec::new(),
            skill_profile: None,
        };
        let req_json = serde_json::to_string(&req)?;
        let decoded_req: ReviewSyncRequest = serde_json::from_str(&req_json)?;
        assert_eq!(decoded_req, req);

        let paired = PairedDevice {
            device_id: "android-1".to_string(),
            device_name: "Pixel 8".to_string(),
            paired_at: now,
            last_synced_at: Some(now),
        };
        let paired_json = serde_json::to_string(&paired)?;
        let decoded_paired: PairedDevice = serde_json::from_str(&paired_json)?;
        assert_eq!(decoded_paired, paired);
        Ok(())
    }
}
