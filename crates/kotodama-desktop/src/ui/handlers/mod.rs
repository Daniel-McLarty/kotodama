// SPDX-License-Identifier: MPL-2.0

pub(super) mod audio;
pub(super) mod dashboard;
pub(super) mod learn;
pub(super) mod practice;
pub(super) mod settings;
pub(super) mod setup;
pub(super) mod sync;

use std::path::PathBuf;

use kotodama_core::anki::reader;
use kotodama_core::models::{
    AnkiCard, CachedAudioFileValidation, DeckAudioReport, DeckConfig, DeckSource, DeckSyncReport,
};
use kotodama_core::storage::db::KotodamaDb;
use crate::ui::setup::NONE_FIELD_OPTION;

pub(super) fn normalize_optional_field(value: String) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed == NONE_FIELD_OPTION {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub(super) fn resolve_media_dir_for_source(source: &DeckSource) -> Option<PathBuf> {
    match source {
        DeckSource::LocalCollection {
            collection_path, ..
        } => {
            let inferred = reader::infer_media_dir(collection_path);
            inferred.is_dir().then_some(inferred)
        }
        DeckSource::AnkiConnect { endpoint_url, .. } => reader::fetch_ankiconnect_media_dir(endpoint_url)
            .ok()
            .flatten(),
    }
}

pub(super) fn persist_or_fallback_deck_sync_with_cache(
    db_path: Option<&std::path::Path>,
    config: &DeckConfig,
    cards: &mut Vec<AnkiCard>,
    report: DeckAudioReport,
    audio_cache: &[CachedAudioFileValidation],
) -> anyhow::Result<DeckSyncReport> {
    if let Some(path) = db_path {
        let mut db = KotodamaDb::open(path)?;
        let sync_report = db.sync_imported_deck_with_audio_cache(config, cards, &report, audio_cache)?;
        *cards = db.load_imported_cards(&config.deck_name)?;
        let _ = db.index_byor_corpus_for_deck(&config.deck_name, cards);
        Ok(sync_report)
    } else {
        Ok(DeckSyncReport {
            deck_name: config.deck_name.clone(),
            added_cards: cards.len(),
            updated_cards: 0,
            removed_cards: 0,
            total_cards: cards.len(),
            preserved_exclusions: 0,
            preserved_fsrs_states: 0,
            audio_report: report,
        })
    }
}

pub(super) fn open_external_url(url: &str) -> anyhow::Result<()> {
    if !url.starts_with("https://") {
        anyhow::bail!("Refusing to open non-HTTPS URL: {url}");
    }

    #[cfg(target_os = "linux")]
    let mut cmd = {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(url);
        command
    };

    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut command = std::process::Command::new("open");
        command.arg(url);
        command
    };

    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut command = std::process::Command::new("cmd");
        command.args(["/C", "start", "", url]);
        command
    };

    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|err| anyhow::anyhow!("Could not launch system browser for {url}: {err}"))
}
