// SPDX-License-Identifier: MPL-2.0

/// Anki-card G2P and mora target resolution helpers.
pub mod card_targets;
/// Independent FSRS scheduling bridge mapping scores and overrides to local card intervals.
pub mod fsrs_bridge;
/// Practice score combination and review analytics helpers.
pub mod practice;
/// Canonical G2P and pitch-accent verification gate for Anki reference audio clips.
pub mod verifier;

pub use kotodama_scoring::assets as model_manager;
pub use kotodama_scoring::{assets, g2p, mora, pitch, text};
