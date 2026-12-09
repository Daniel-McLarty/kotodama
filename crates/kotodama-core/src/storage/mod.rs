// SPDX-License-Identifier: MPL-2.0

/// Local SQLite database persistence for streaks, review logs, kana clarity, and FSRS states.
pub mod db;
/// CSV and JSON data exporters for review history, kana confusion matrices, and pitch logs.
pub mod export;

use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::models::{AppSettings, DeckWorkspaceConfig};

/// Resolves the platform-specific configuration file path for Kotodama settings.
pub fn default_settings_path() -> Result<PathBuf> {
    Ok(kotodama_config_dir("settings")?.join("settings.json"))
}

/// Resolves the platform-specific configuration file path for Kotodama deck workspace configs.
pub fn default_deck_config_path() -> Result<PathBuf> {
    Ok(kotodama_config_dir("deck configuration")?.join("deck_config.json"))
}

/// Resolves the platform-specific SQLite database path for Kotodama's local FSRS and analytics store.
pub fn default_database_path() -> Result<PathBuf> {
    Ok(kotodama_data_dir("database")?.join("kotodama.db"))
}

/// Resolves the platform-specific directory used to cache local ONNX phoneme models.
pub fn default_models_dir() -> Result<PathBuf> {
    Ok(kotodama_data_dir("models")?.join("models"))
}

/// Loads persisted [`AppSettings`] from `path`, returning defaults when no file exists yet.
pub fn load_settings(path: &Path) -> Result<AppSettings> {
    load_json_or_default(path, "settings")
}

/// Persists [`AppSettings`] as pretty-printed JSON at `path`, creating parent directories as needed.
pub fn save_settings(path: &Path, settings: &AppSettings) -> Result<()> {
    save_json_pretty(path, settings, "settings")
}

/// Loads persisted [`DeckWorkspaceConfig`] from `path`, returning an empty workspace when missing.
pub fn load_deck_workspace(path: &Path) -> Result<DeckWorkspaceConfig> {
    load_json_or_default(path, "deck workspace")
}

/// Persists [`DeckWorkspaceConfig`] as pretty-printed JSON at `path`, creating parent directories as needed.
pub fn save_deck_workspace(path: &Path, workspace: &DeckWorkspaceConfig) -> Result<()> {
    save_json_pretty(path, workspace, "deck workspace")
}

/// Paths deleted during a full Factory Reset operation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FactoryResetPaths {
    /// Local SQLite database file path (WAL/SHM/journal sidecars are also removed).
    pub db_path: Option<PathBuf>,
    /// Local JSON settings file path.
    pub settings_path: Option<PathBuf>,
    /// Legacy JSON deck configuration file path.
    pub deck_config_path: Option<PathBuf>,
    /// Local directory containing cached ONNX models and dictionary artifacts.
    pub models_dir: Option<PathBuf>,
}

/// Summary of paths removed during [`execute_factory_reset`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FactoryResetReport {
    /// Number of existing files removed (database, sidecars, configs).
    pub removed_files: usize,
    /// Whether the cached ONNX/dictionary directory was removed.
    pub removed_models_dir: bool,
}

/// Deletes all Kotodama databases, SQLite sidecars, settings, and deck configs, and optionally
/// removes cached ML model directories when `delete_models` is `true`.
pub fn execute_factory_reset(
    paths: &FactoryResetPaths,
    delete_models: bool,
) -> Result<FactoryResetReport> {
    let mut report = FactoryResetReport::default();

    if let Some(db_path) = paths.db_path.as_deref() {
        for candidate in sqlite_and_sidecar_paths(db_path) {
            if remove_file_if_present(&candidate)? {
                report.removed_files = report.removed_files.saturating_add(1);
            }
        }
    }

    for config_path in [
        paths.settings_path.as_deref(),
        paths.deck_config_path.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        if remove_file_if_present(config_path)? {
            report.removed_files = report.removed_files.saturating_add(1);
        }
    }

    if delete_models
        && let Some(models_dir) = paths.models_dir.as_deref()
        && remove_dir_all_if_present(models_dir)?
    {
        report.removed_models_dir = true;
    }

    Ok(report)
}

fn sqlite_and_sidecar_paths(db_path: &Path) -> [PathBuf; 4] {
    let append_suffix = |suffix: &str| -> PathBuf {
        let mut os: OsString = db_path.as_os_str().to_os_string();
        os.push(suffix);
        PathBuf::from(os)
    };
    [
        db_path.to_path_buf(),
        append_suffix("-wal"),
        append_suffix("-shm"),
        append_suffix("-journal"),
    ]
}

fn remove_file_if_present(path: &Path) -> Result<bool> {
    for attempt in 0..4 {
        match fs::remove_file(path) {
            Ok(()) => return Ok(true),
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(false),
            Err(err) if attempt < 3 && is_transient_lock_error(&err) => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(err) => {
                return Err(err).with_context(|| {
                    format!("Failed to delete local file at {}", path.display())
                });
            }
        }
    }
    Ok(false)
}

fn remove_dir_all_if_present(path: &Path) -> Result<bool> {
    for attempt in 0..4 {
        match fs::remove_dir_all(path) {
            Ok(()) => return Ok(true),
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(false),
            Err(err) if attempt < 3 && is_transient_lock_error(&err) => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(err) => {
                return Err(err).with_context(|| {
                    format!("Failed to delete cached directory at {}", path.display())
                });
            }
        }
    }
    Ok(false)
}

fn is_transient_lock_error(err: &std::io::Error) -> bool {
    err.kind() == ErrorKind::PermissionDenied || err.raw_os_error() == Some(32)
}

fn kotodama_data_dir(purpose: &str) -> Result<PathBuf> {
    let data_root = dirs::data_local_dir()
        .or_else(dirs::config_dir)
        .with_context(|| {
            format!("Could not determine the system data directory for Kotodama {purpose}")
        })?;
    Ok(data_root.join("kotodama"))
}

pub(crate) fn ensure_parent_dir(path: &Path, label: &str) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).with_context(|| {
            format!("Failed to create {label} directory at {}", parent.display())
        })?;
    }
    Ok(())
}

fn kotodama_config_dir(purpose: &str) -> Result<PathBuf> {
    let config_root = dirs::config_dir().with_context(|| {
        format!("Could not determine the system configuration directory for Kotodama {purpose}")
    })?;
    Ok(config_root.join("kotodama"))
}

fn load_json_or_default<T: Default + DeserializeOwned>(path: &Path, label: &str) -> Result<T> {
    let contents = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(T::default()),
        Err(err) => {
            return Err(err).with_context(|| {
                format!("Failed to read {label} file at {}", path.display())
            });
        }
    };

    serde_json::from_str::<T>(&contents).with_context(|| {
        format!(
            "Failed to parse {label} JSON at {}",
            path.display()
        )
    })
}

pub(crate) fn save_json_pretty<T: Serialize>(path: &Path, value: &T, label: &str) -> Result<()> {
    ensure_parent_dir(path, label)?;

    let serialized = serde_json::to_string_pretty(value)
        .with_context(|| format!("Failed to serialize Kotodama {label} to JSON"))?;

    fs::write(path, serialized).with_context(|| {
        format!("Failed to write {label} file at {}", path.display())
    })
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::atomic::{AtomicU64, Ordering};

    use chrono::Utc;

    use super::*;
    use crate::models::{DeckConfig, DeckSource, FieldMapping, ThemePreference};

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

    fn unique_temp_dir(label: &str) -> PathBuf {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "kotodama_test_{label}_{}_{}",
            std::process::id(),
            id
        ))
    }

    #[test]
    fn load_settings_returns_default_when_file_missing() -> Result<()> {
        let dir = unique_temp_dir("missing");
        let path = dir.join("settings.json");
        let loaded = load_settings(&path)?;
        assert_eq!(loaded, AppSettings::default());
        assert_eq!(loaded.theme_preference, ThemePreference::System);
        Ok(())
    }

    #[test]
    fn save_and_load_settings_round_trips_theme_preference() -> Result<()> {
        let dir = unique_temp_dir("roundtrip");
        let path = dir.join("nested").join("settings.json");
        let settings = AppSettings {
            theme_preference: ThemePreference::Dark,
            blind_mode: true,
            ..AppSettings::default()
        };

        save_settings(&path, &settings)?;
        let loaded = load_settings(&path)?;
        assert_eq!(loaded, settings);

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn load_settings_returns_error_on_corrupt_json() -> Result<()> {
        let dir = unique_temp_dir("corrupt");
        fs::create_dir_all(&dir)?;
        let path = dir.join("settings.json");
        fs::write(&path, "{ not valid json")?;

        let result = load_settings(&path);
        assert!(result.is_err());

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn deck_workspace_defaults_when_missing_and_round_trips_multiple_mappings() -> Result<()> {
        let dir = unique_temp_dir("deck_workspace");
        let path = dir.join("nested").join("deck_config.json");

        assert_eq!(load_deck_workspace(&path)?, DeckWorkspaceConfig::default());

        let core_mapping = FieldMapping {
            word_field: "Expression".to_string(),
            kana_field: "Reading".to_string(),
            sentence_field: Some("Sentence".to_string()),
            sentence_kana_field: None,
            word_audio_field: "WordAudio".to_string(),
            sentence_audio_field: Some("SentenceAudio".to_string()),
        };
        let jlpt_mapping = FieldMapping {
            word_field: "Word".to_string(),
            kana_field: "Kana".to_string(),
            sentence_field: None,
            sentence_kana_field: None,
            word_audio_field: "Audio".to_string(),
            sentence_audio_field: None,
        };

        let mut saved_mappings = BTreeMap::new();
        saved_mappings.insert("Core 2k".to_string(), core_mapping.clone());
        saved_mappings.insert("JLPT N4".to_string(), jlpt_mapping);

        let workspace = DeckWorkspaceConfig {
            active_deck: Some(DeckConfig {
                deck_name: "Core 2k".to_string(),
                source: DeckSource::LocalCollection {
                    collection_path: PathBuf::from("/tmp/collection.anki2"),
                    media_dir: PathBuf::from("/tmp/collection.media"),
                },
                field_mapping: core_mapping,
                last_synced_at: Some(Utc::now()),
                flagged_audio_count: 2,
            }),
            saved_mappings,
            excluded_card_ids: BTreeMap::from([(
                "Core 2k".to_string(),
                BTreeSet::from([5001_i64, 5003_i64]),
            )]),
            excluded_card_labels: BTreeMap::from([
                (5001_i64, "靴 (くつ)".to_string()),
                (5003_i64, "橋 (はし)".to_string()),
            ]),
            ..DeckWorkspaceConfig::default()
        };

        save_deck_workspace(&path, &workspace)?;
        let loaded = load_deck_workspace(&path)?;
        assert_eq!(loaded, workspace);

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn load_deck_workspace_returns_error_on_corrupt_json() -> Result<()> {
        let dir = unique_temp_dir("deck_corrupt");
        fs::create_dir_all(&dir)?;
        let path = dir.join("deck_config.json");
        fs::write(&path, "not valid json")?;

        assert!(load_deck_workspace(&path).is_err());

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn default_models_dir_targets_kotodama_models_directory() -> Result<()> {
        let dir = default_models_dir()?;
        assert_eq!(dir.file_name().and_then(|n| n.to_str()), Some("models"));
        assert_eq!(
            dir.parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str()),
            Some("kotodama")
        );
        Ok(())
    }

    #[test]
    fn execute_factory_reset_removes_db_and_configs_and_handles_models_conditionally() -> Result<()> {
        let dir = unique_temp_dir("factory_reset");
        fs::create_dir_all(&dir)?;

        let db_path = dir.join("kotodama.db");
        let wal_path = dir.join("kotodama.db-wal");
        let shm_path = dir.join("kotodama.db-shm");
        let settings_path = dir.join("settings.json");
        let deck_config_path = dir.join("deck_config.json");
        let models_dir = dir.join("models");
        let model_file = models_dir.join("hubert").join("model_q4.onnx");
        fs::create_dir_all(model_file.parent().expect("hubert dir"))?;

        for f in [&db_path, &wal_path, &shm_path, &settings_path, &deck_config_path, &model_file] {
            fs::write(f, b"data")?;
        }

        let paths = FactoryResetPaths {
            db_path: Some(db_path.clone()),
            settings_path: Some(settings_path.clone()),
            deck_config_path: Some(deck_config_path.clone()),
            models_dir: Some(models_dir.clone()),
        };

        // Case 1: delete_models = false removes DB/sidecars/configs but preserves ML models.
        let report_keep_models = execute_factory_reset(&paths, false)?;
        assert_eq!(report_keep_models.removed_files, 5);
        assert!(!report_keep_models.removed_models_dir);
        assert!(!db_path.exists() && !wal_path.exists() && !shm_path.exists());
        assert!(!settings_path.exists() && !deck_config_path.exists());
        assert!(model_file.exists());

        // Re-create DB + settings and verify delete_models = true also wipes models_dir.
        fs::write(&db_path, b"db2")?;
        fs::write(&settings_path, b"{}")?;
        let report_wipe_all = execute_factory_reset(&paths, true)?;
        assert_eq!(report_wipe_all.removed_files, 2);
        assert!(report_wipe_all.removed_models_dir);
        assert!(!db_path.exists());
        assert!(!settings_path.exists());
        assert!(!models_dir.exists());

        // Idempotent when everything is already absent.
        let report_empty = execute_factory_reset(&paths, true)?;
        assert_eq!(report_empty.removed_files, 0);
        assert!(!report_empty.removed_models_dir);

        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
