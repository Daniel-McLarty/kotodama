// SPDX-License-Identifier: MPL-2.0

mod anki;
mod audio;
mod curriculum;
mod learn;
mod scoring;
mod storage;
mod sync;
mod ui;

pub use anki::*;
pub use audio::*;
pub use curriculum::*;
pub use learn::*;
pub use kotodama_scoring::models::*;
pub use scoring::*;
pub use storage::*;
pub use sync::*;
pub use ui::*;

/// Formats a concise human-readable label for preview badges, exclusion lists, and pitch history.
pub(crate) fn format_card_display_label(card_id: i64, word: &str, kana: &str) -> String {
    let word = word.trim();
    let kana = kana.trim();
    match (word.is_empty(), kana.is_empty()) {
        (false, false) if word != kana => format!("{word} ({kana})"),
        (false, _) => word.to_string(),
        (true, false) => kana.to_string(),
        (true, true) => format!("Card #{card_id}"),
    }
}

#[cfg(test)]
pub(crate) fn sample_time() -> chrono::DateTime<chrono::Utc> {
    use chrono::{TimeZone, Utc};

    Utc.with_ymd_and_hms(2026, 11, 26, 12, 0, 0)
        .single()
        .unwrap_or_else(Utc::now)
}
