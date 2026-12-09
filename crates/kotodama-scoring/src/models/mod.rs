// SPDX-License-Identifier: MPL-2.0

//! Domain-scoped scoring, audio buffer, pitch-accent, and model-asset types.

mod assets;
mod audio;
mod scoring;

pub use assets::*;
pub use audio::*;
pub use scoring::*;

#[cfg(test)]
pub(crate) fn sample_time() -> chrono::DateTime<chrono::Utc> {
    use chrono::{TimeZone, Utc};

    Utc.with_ymd_and_hms(2026, 11, 26, 12, 0, 0)
        .single()
        .unwrap_or_else(Utc::now)
}
