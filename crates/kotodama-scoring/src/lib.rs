// SPDX-License-Identifier: MPL-2.0

//! Pure-Rust Japanese pronunciation, G2P, pitch-accent DTW/Viterbi, and HuBERT phoneme CTC scoring.

/// Digital signal processing primitives (`YIN` F0, semitone normalization, DTW, WSOLA, resampling).
pub mod dsp;
/// Pure scoring, audio buffer, pitch-accent, and model-asset types.
pub mod models;
/// Pure-Rust Japanese markup cleaning and kana/furigana extraction helpers.
pub mod text;
