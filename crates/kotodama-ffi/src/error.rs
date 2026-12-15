// SPDX-License-Identifier: MPL-2.0

use std::fmt;

/// Recoverable error surfaced across the UniFFI boundary to mobile clients.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Error)]
pub enum FfiError {
    /// Caller provided invalid arguments or malformed input.
    InvalidInput {
        /// Plain-English error detail.
        detail: String,
    },
    /// Requested card, deck, lesson, or audio clip was not found.
    NotFound {
        /// Plain-English error detail.
        detail: String,
    },
    /// Audio file decoding or microphone buffer processing failed.
    AudioError {
        /// Plain-English error detail.
        detail: String,
    },
    /// On-device speech scoring model has not been downloaded or failed to load.
    ModelNotReady {
        /// Plain-English error detail.
        detail: String,
    },
    /// LAN sync pairing or transfer with Kotodama Desktop failed.
    SyncFailed {
        /// Plain-English error detail.
        detail: String,
    },
    /// Local SQLite database or settings persistence failed.
    StorageError {
        /// Plain-English error detail.
        detail: String,
    },
    /// Unexpected internal error.
    Internal {
        /// Plain-English error detail.
        detail: String,
    },
}

impl fmt::Display for FfiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput { detail }
            | Self::NotFound { detail }
            | Self::AudioError { detail }
            | Self::ModelNotReady { detail }
            | Self::SyncFailed { detail }
            | Self::StorageError { detail }
            | Self::Internal { detail } => f.write_str(detail),
        }
    }
}

impl std::error::Error for FfiError {}

impl FfiError {
    pub(crate) fn invalid(err: impl fmt::Display) -> Self {
        Self::InvalidInput {
            detail: err.to_string(),
        }
    }

    pub(crate) fn not_found(err: impl fmt::Display) -> Self {
        Self::NotFound {
            detail: err.to_string(),
        }
    }

    pub(crate) fn audio(err: impl fmt::Display) -> Self {
        Self::AudioError {
            detail: err.to_string(),
        }
    }

    pub(crate) fn sync(err: impl fmt::Display) -> Self {
        Self::SyncFailed {
            detail: err.to_string(),
        }
    }

    pub(crate) fn storage(err: impl fmt::Display) -> Self {
        Self::StorageError {
            detail: err.to_string(),
        }
    }
}
