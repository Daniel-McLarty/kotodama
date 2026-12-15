// SPDX-License-Identifier: MPL-2.0

//! Platform-agnostic UniFFI bridge exposing Kotodama's domain, lesson, sync, and scoring engine.

uniffi::setup_scaffolding!();

/// Recoverable UniFFI error types surfaced to mobile clients.
pub mod error;
/// Stateful engine object managing SQLite storage, lessons, scoring, and LAN sync.
pub mod engine;
mod mapping;
mod sync;
/// Platform-agnostic UniFFI data transfer records, enums, and callbacks.
pub mod types;

#[cfg(test)]
mod tests;

pub use engine::KotodamaEngine;
pub use error::FfiError;
use kotodama_core::models::MicLevelSnapshot;
use kotodama_core::scoring::mora::segment_kana_into_morae;
pub use types::*;

/// Returns the Kotodama core/FFI semantic version string.
#[uniffi::export]
pub fn kotodama_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Parses and validates a Kotodama Desktop QR pairing JSON string.
#[uniffi::export]
pub fn parse_pairing_qr(raw_json: String) -> Result<FfiPairingQrInfo, FfiError> {
    sync::parse_qr_payload(&raw_json)
}

/// Computes live microphone RMS, peak, dBFS, speech, and clipping flags from mono PCM samples.
#[uniffi::export]
pub fn compute_mic_level_snapshot(
    samples: Vec<f32>,
    vad_rms_threshold: f32,
) -> FfiMicLevelSnapshot {
    let snap = MicLevelSnapshot::from_samples(&samples, vad_rms_threshold);
    FfiMicLevelSnapshot {
        rms: snap.rms,
        peak: snap.peak,
        meter_ratio: snap.meter_ratio,
        speech_detected: snap.is_speech,
        clipping: snap.is_clipping,
        db_fs: snap.db_fs,
    }
}

/// Segments a Japanese kana string into individual morae (preserving yoon glides and `っ`/`ん`).
#[uniffi::export]
pub fn segment_kana_morae(kana: String) -> Vec<String> {
    segment_kana_into_morae(&kana)
}
