// SPDX-License-Identifier: MPL-2.0

//! Pure-Rust Japanese pronunciation, G2P, pitch-accent DTW/Viterbi, and HuBERT phoneme CTC scoring.

/// Local ONNX Japanese phoneme CTC model downloader, cache manager, and `ort` backend.
pub mod assets;
/// Digital signal processing primitives (`YIN` F0, semitone normalization, DTW, WSOLA, resampling).
pub mod dsp;
/// Pure-Rust canonical Japanese G2P and dictionary pitch extraction backed by `jpreprocess`.
pub mod g2p;
/// Pure scoring, audio buffer, pitch-accent, and model-asset types.
pub mod models;
/// Mora clarity scoring, Japanese allophone/devoicing rules, and CTC-GOP evaluation.
pub mod mora;
/// Pitch accent error scoring (`F0` DTW and 2-state `H`/`L` Viterbi).
pub mod pitch;
/// Pure-Rust Japanese markup cleaning and kana/furigana extraction helpers.
pub mod text;
