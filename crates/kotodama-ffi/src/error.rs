// SPDX-License-Identifier: MPL-2.0

use std::fmt;

/// Recoverable error surfaced across the UniFFI boundary to mobile clients.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Error)]
pub enum FfiError {
    /// Caller provided invalid arguments or malformed input.
    InvalidInput {
        /// Plain-English error detail.
        message: String,
    },
    /// Requested card, deck, lesson, or audio clip was not found.
    NotFound {
        /// Plain-English error detail.
        message: String,
    },
    /// Audio file decoding or microphone buffer processing failed.
    AudioError {
        /// Plain-English error detail.
        message: String,
    },
    /// On-device speech scoring model has not been downloaded or failed to load.
    ModelNotReady {
        /// Plain-English error detail.
        message: String,
    },
    /// LAN sync pairing or transfer with Kotodama Desktop failed.
    SyncFailed {
        /// Plain-English error detail.
        message: String,
    },
    /// Local SQLite database or settings persistence failed.
    StorageError {
        /// Plain-English error detail.
        message: String,
    },
    /// Unexpected internal error.
    Internal {
        /// Plain-English error detail.
        message: String,
    },
}

impl fmt::Display for FfiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput { message }
            | Self::NotFound { message }
            | Self::AudioError { message }
            | Self::ModelNotReady { message }
            | Self::SyncFailed { message }
            | Self::StorageError { message }
            | Self::Internal { message } => f.write_str(message),
        }
    }
}

impl std::error::Error for FfiError {}

impl FfiError {
    pub(crate) fn invalid(err: impl fmt::Display) -> Self {
        Self::InvalidInput {
            message: err.to_string(),
        }
    }

    pub(crate) fn not_found(err: impl fmt::Display) -> Self {
        Self::NotFound {
            message: err.to_string(),
        }
    }

    pub(crate) fn audio(err: impl fmt::Display) -> Self {
        Self::AudioError {
            message: err.to_string(),
        }
    }

    pub(crate) fn sync(err: impl fmt::Display) -> Self {
        Self::SyncFailed {
            message: err.to_string(),
        }
    }

    pub(crate) fn storage(err: impl fmt::Display) -> Self {
        Self::StorageError {
            message: err.to_string(),
        }
    }
}
