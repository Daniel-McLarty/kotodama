// SPDX-License-Identifier: MPL-2.0

//! UI-independent domain logic, Anki ingestion, audio DSP, scoring, and sync-safe storage for Kotodama.

pub use kotodama_scoring;

/// Safe Anki collection readers and audio quality pre-flight validators.
pub mod anki;
/// Pure-Rust audio decoding and digital signal processing (YIN, DTW, resampling, WSOLA).
pub mod audio;
/// Domain-scoped models for Anki decks, audio buffers, scoring, storage, and UI state.
pub mod models;
/// Built-in Japanese phonetics micro-lessons, mora chart, and deck example matching.
pub mod learn;
/// Japanese mora CTC-GOP scoring, pitch-accent analysis, model caching, and FSRS scheduling.
pub mod scoring;
/// Local SQLite persistence, settings/workspace config helpers, and CSV/JSON exporters.
pub mod storage;
/// Pure-Rust LAN WiFi sync authentication, protocol handlers, and companion HTTP client.
pub mod sync;
