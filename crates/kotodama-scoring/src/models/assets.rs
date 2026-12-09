// SPDX-License-Identifier: MPL-2.0

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Metadata describing a local ONNX Japanese phoneme CTC recognition model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhonemeModelSpec {
    /// Hugging Face repository or canonical identifier for the model.
    pub model_id: String,
    /// User-facing display name for Settings and status banners.
    pub display_name: String,
    /// Upstream open-source license identifier (e.g., `Apache-2.0`).
    pub license: String,
    /// Approximate download size in megabytes.
    pub expected_size_mb: u32,
}

/// Live progress snapshot reported while downloading local ONNX phoneme model assets.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhonemeModelDownloadProgress {
    /// Cumulative bytes written so far across all downloaded files.
    pub bytes_downloaded: u64,
    /// Expected total bytes for the active download when reported by `Content-Length`.
    pub total_bytes: Option<u64>,
    /// Name of the file currently being fetched.
    pub current_file: String,
    /// Number of files finished so far.
    pub completed_files: usize,
    /// Total number of model files required for local inference.
    pub total_files: usize,
}

impl PhonemeModelDownloadProgress {
    /// Returns normalized download progress clamped to `0.0..=1.0`.
    pub fn progress_ratio(&self) -> f32 {
        match self.total_bytes {
            Some(total) if total > 0 => (self.bytes_downloaded as f32 / total as f32).clamp(0.0, 1.0),
            _ if self.total_files > 0 => {
                (self.completed_files as f32 / self.total_files as f32).clamp(0.0, 1.0)
            }
            _ => 0.0,
        }
    }
}

/// Availability state of the local Japanese phoneme CTC ONNX model.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PhonemeModelStatus {
    /// Model files have not been downloaded to the local cache yet.
    #[default]
    NotDownloaded,
    /// Model files are currently downloading into the local cache.
    Downloading(PhonemeModelDownloadProgress),
    /// Model files are cached locally and ready for offline ONNX inference.
    Ready {
        /// Identifier of the cached phoneme model.
        model_id: String,
        /// Directory containing `model_q4.onnx`, `vocab.json`, and `preprocessor_config.json`.
        cache_dir: PathBuf,
        /// Combined size on disk in bytes across cached model files.
        size_bytes: u64,
    },
    /// Model download or loading failed with a recoverable explanation.
    Error {
        /// Human-readable description of what failed.
        message: String,
        /// Whether the failure indicates an offline or unreachable network condition.
        is_offline: bool,
    },
}

impl PhonemeModelStatus {
    /// Returns `true` when the phoneme model is cached and ready for inference.
    pub const fn is_ready(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }

    /// Returns `true` while a model download is actively running.
    pub const fn is_downloading(&self) -> bool {
        matches!(self, Self::Downloading(_))
    }

    /// Returns normalized progress in `0.0..=1.0` (`1.0` when `Ready`, `0.0` when idle/errored).
    pub fn progress_ratio(&self) -> f32 {
        match self {
            Self::Ready { .. } => 1.0,
            Self::Downloading(progress) => progress.progress_ratio(),
            Self::NotDownloaded | Self::Error { .. } => 0.0,
        }
    }

    /// Returns a concise status badge string suitable for UI pills.
    pub const fn status_badge(&self) -> &'static str {
        match self {
            Self::NotDownloaded => "Not Downloaded",
            Self::Downloading(_) => "Downloading",
            Self::Ready { .. } => "Ready (Offline)",
            Self::Error {
                is_offline: true, ..
            } => "Offline",
            Self::Error {
                is_offline: false, ..
            } => "Error",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phoneme_model_status_and_progress_compute_correctly() {
        let progress = PhonemeModelDownloadProgress {
            bytes_downloaded: 31_500_000,
            total_bytes: Some(63_000_000),
            current_file: "model_q4.onnx".to_string(),
            completed_files: 2,
            total_files: 3,
        };
        assert!((progress.progress_ratio() - 0.5).abs() < 1e-4);

        let fallback_progress = PhonemeModelDownloadProgress {
            bytes_downloaded: 500,
            total_bytes: None,
            current_file: "vocab.json".to_string(),
            completed_files: 1,
            total_files: 3,
        };
        assert!((fallback_progress.progress_ratio() - (1.0 / 3.0)).abs() < 1e-4);

        let idle = PhonemeModelStatus::default();
        assert!(!idle.is_ready());
        assert!(!idle.is_downloading());
        assert_eq!(idle.status_badge(), "Not Downloaded");

        let downloading = PhonemeModelStatus::Downloading(progress);
        assert!(downloading.is_downloading());
        assert_eq!(downloading.status_badge(), "Downloading");
        assert!((downloading.progress_ratio() - 0.5).abs() < 1e-4);

        let ready = PhonemeModelStatus::Ready {
            model_id: "air-air/japanese-hubert-base-phoneme-ctc-v4-ONNX".to_string(),
            cache_dir: PathBuf::from("/tmp/models"),
            size_bytes: 63_000_000,
        };
        assert!(ready.is_ready());
        assert_eq!(ready.status_badge(), "Ready (Offline)");
        assert!((ready.progress_ratio() - 1.0).abs() < 1e-6);

        let offline = PhonemeModelStatus::Error {
            message: "No network".to_string(),
            is_offline: true,
        };
        assert_eq!(offline.status_badge(), "Offline");
    }
}
