// SPDX-License-Identifier: MPL-2.0

use std::collections::BTreeMap;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::path::Path;

use anyhow::{Context, Result, bail};
use chrono::{Local, Utc};

use crate::models::{
    AudioManifestEntry, ReviewSyncRequest, ReviewSyncResponse, SYNC_PROTOCOL_VERSION, SyncManifest,
};
use crate::scoring::fsrs_bridge::FsrsScheduler;
use crate::storage::db::KotodamaDb;
use crate::sync::auth::{is_valid_sha256_hex, resolve_safe_media_path, sha256_hex};

/// Builds a complete [`SyncManifest`] snapshot from `db` and optional `media_dir` for LAN sync.
pub fn build_sync_manifest(
    db: &KotodamaDb,
    media_dir: Option<&Path>,
    host_name: &str,
) -> Result<SyncManifest> {
    let server_device_id = db.device_id()?;
    let decks = db.export_synced_decks()?;
    let cards = db.export_synced_cards()?;
    let exclusions = db.export_lww_exclusions()?;
    let field_mappings = db.export_lww_field_mappings()?;
    let settings = db.export_lww_settings()?;
    let review_events = db.export_review_events()?;
    let streak = db.load_daily_streak_for_date(Local::now().date_naive())?;
    let skill_profile = Some(db.load_skill_profile()?);

    let mut unique_audio: BTreeMap<String, AudioManifestEntry> = BTreeMap::new();
    for card in cards.iter().filter(|c| !c.deleted) {
        insert_audio_entry(
            &mut unique_audio,
            card.word_audio_sha256.as_deref(),
            &card.word_audio,
            media_dir,
        );
        if let Some(sentence_audio) = card.sentence_audio.as_deref() {
            insert_audio_entry(
                &mut unique_audio,
                card.sentence_audio_sha256.as_deref(),
                sentence_audio,
                media_dir,
            );
        }
    }

    let resolved_host = if host_name.trim().is_empty() {
        default_host_display_name()
    } else {
        host_name.trim().to_string()
    };

    Ok(SyncManifest {
        protocol_version: SYNC_PROTOCOL_VERSION,
        server_device_id,
        host_name: resolved_host,
        generated_at: Utc::now(),
        decks,
        cards,
        audio_files: unique_audio.into_values().collect(),
        exclusions,
        field_mappings,
        settings,
        review_events,
        streak,
        skill_profile,
    })
}

fn insert_audio_entry(
    unique_audio: &mut BTreeMap<String, AudioManifestEntry>,
    sha_opt: Option<&str>,
    filename: &str,
    media_dir: Option<&Path>,
) {
    let Some(sha) = sha_opt.map(str::trim).filter(|s| is_valid_sha256_hex(s)) else {
        return;
    };
    if unique_audio.contains_key(sha) {
        return;
    }

    let size_bytes = media_dir
        .and_then(|dir| resolve_safe_media_path(dir, filename).ok())
        .and_then(|path| fs::metadata(path).ok())
        .map_or(0, |meta| meta.len());

    unique_audio.insert(
        sha.to_string(),
        AudioManifestEntry {
            sha256: sha.to_string(),
            filename: filename.trim().to_string(),
            size_bytes,
        },
    );
}

/// Resolves and reads audio bytes for `sha256`, verifying content integrity before serving.
pub fn resolve_audio_bytes_by_sha256(
    db: &KotodamaDb,
    media_dir: Option<&Path>,
    sha256: &str,
) -> Result<Option<(String, Vec<u8>)>> {
    let normalized = sha256.trim();
    if !is_valid_sha256_hex(normalized) {
        bail!("Invalid audio SHA-256 digest");
    }

    let Some(filename) = db.find_audio_filename_by_sha256(normalized)? else {
        return Ok(None);
    };
    let Some(dir) = media_dir else {
        return Ok(None);
    };
    let Ok(safe_path) = resolve_safe_media_path(dir, &filename) else {
        return Ok(None);
    };

    let bytes = fs::read(&safe_path)
        .with_context(|| format!("Failed to read synced audio file at {}", safe_path.display()))?;
    if sha256_hex(&bytes) != normalized {
        return Ok(None);
    }

    Ok(Some((filename, bytes)))
}

/// Merges incoming companion review events and LWW mutations, replays FSRS, and returns host state.
pub fn process_review_sync(
    db: &mut KotodamaDb,
    request: &ReviewSyncRequest,
    scheduler: &FsrsScheduler,
) -> Result<ReviewSyncResponse> {
    if request.device_id.trim().is_empty() {
        bail!("ReviewSyncRequest device_id cannot be empty");
    }

    let server_device_id = db.device_id()?;
    let review_merge = db.merge_review_events(&request.review_events, scheduler)?;
    let exclusions_merge = db.merge_excluded_cards_lww(&request.exclusions)?;
    let field_mappings_merge = db.merge_field_mappings_lww(&request.field_mappings)?;
    let settings_merge = db.merge_app_settings_lww(&request.settings)?;
    if let Some(incoming_profile) = request.skill_profile.as_ref() {
        let _ = db.merge_skill_profile(incoming_profile)?;
    }
    let skill_profile = Some(db.load_skill_profile()?);
    let streak = db.recompute_daily_streak_from_review_logs(Local::now().date_naive())?;
    let server_review_events = db.export_review_events()?;

    Ok(ReviewSyncResponse {
        server_device_id,
        synced_at: Utc::now(),
        review_merge,
        exclusions_merge,
        field_mappings_merge,
        settings_merge,
        server_review_events,
        streak,
        skill_profile,
    })
}

/// Detects the host's primary outbound LAN IP address via UDP socket routing, or falls back to loopback.
pub fn detect_local_lan_ip() -> IpAddr {
    for probe in ["192.0.2.1:80", "10.255.255.255:1"] {
        if let Ok(socket) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
            && socket.connect(probe).is_ok()
            && let Ok(addr) = socket.local_addr()
        {
            let ip = addr.ip();
            if !ip.is_unspecified() {
                return ip;
            }
        }
    }
    IpAddr::V4(Ipv4Addr::LOCALHOST)
}

/// Resolves a human-readable host name from environment variables, defaulting to `"Kotodama Desktop"`.
pub fn default_host_display_name() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Kotodama Desktop".to_string())
}

/// Maps an audio clip filename extension to an HTTP `Content-Type` header value.
pub fn content_type_for_audio_filename(filename: &str) -> &'static str {
    let ext = Path::new(filename)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("mp3") => "audio/mpeg",
        Some("ogg") => "audio/ogg",
        Some("opus") => "audio/opus",
        Some("wav") => "audio/wav",
        Some("flac") => "audio/flac",
        Some("m4a" | "aac") => "audio/mp4",
        _ => "application/octet-stream",
    }
}
