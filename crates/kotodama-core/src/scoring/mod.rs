// SPDX-License-Identifier: MPL-2.0

/// Independent FSRS scheduling bridge mapping scores and overrides to local card intervals.
pub mod fsrs_bridge;
/// Pure-Rust canonical Japanese G2P and dictionary pitch extraction backed by `jpreprocess`.
pub mod g2p;
/// Local ONNX Japanese phoneme CTC model downloader, cache manager, and `ort` backend.
pub mod model_manager;
/// Mora clarity scoring, Japanese allophone/devoicing rules, and top-5 mistake aggregation.
pub mod mora;
/// Pitch accent error scoring and combined practice score aggregation.
pub mod pitch;
/// Canonical G2P and pitch-accent verification gate for Anki reference audio clips.
pub mod verifier;
