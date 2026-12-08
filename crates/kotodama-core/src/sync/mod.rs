// SPDX-License-Identifier: MPL-2.0

//! Pure-Rust local WiFi sync authentication, protocol handlers, and HTTP companion client.

/// Token generation, SHA-256 hashing, single-use QR pairing manager, and media path guards.
pub mod auth;
/// Blocking `ureq` companion sync client reusable across desktop tests and FFI mobile targets.
pub mod client;
/// Protocol builders and processors for `/sync/manifest`, `/sync/audio`, and `/sync/reviews`.
pub mod protocol;
