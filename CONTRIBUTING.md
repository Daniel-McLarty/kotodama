# Contributing to Kotodama

Thank you for your interest in contributing to **Kotodama**!

> **Mobile Platform Support:** **Android is officially maintained; iOS/SwiftUI community PRs are welcome.** `crates/kotodama-ffi` is intentionally platform-agnostic so both Kotlin (Android) and Swift (iOS/macOS) clients can share the exact same Rust core, lesson planner, scoring engine, and LAN sync protocol.

## Workspace Architecture

- `crates/kotodama-scoring` — Pure-Rust Japanese G2P (`jpreprocess` + NAIST-JDIC), $F_0$ DTW/Viterbi pitch analysis, phonetic hazard classification, coaching cues, and HuBERT phoneme CTC (`ort`) scoring. Must have zero dependencies on `rusqlite`, `iced`, `cpal`, `rodio`, `rfd`, `dirs`, or `uniffi`.
- `crates/kotodama-core` — Pure-Rust application domain logic, Anki readers/validators, Symphonia/Opus audio decoding, adaptive daily lesson planner, Learn guides & 106-entry Mora Chart, sync-safe SQLite storage, and LAN sync protocol/client. Must have zero dependencies on `iced`, `cpal`, `rodio`, or `rfd`.
- `crates/kotodama-desktop` — Iced desktop application, `cpal`/`rodio` audio I/O, and embedded `axum`/`mdns-sd` Local WiFi Sync host.
- `crates/kotodama-ffi` — Thin UniFFI bridge exposing `KotodamaEngine`, DTOs, and pure helper functions to mobile clients without platform-specific JNI/Swift code.
- `mobile/android` — Official Kotlin + Jetpack Compose Android companion app (`minSdk = 26`, `targetSdk = 35`, 64-bit `arm64-v8a` and `x86_64`).

## `kotodama-ffi` UniFFI Contract

All mobile client interactions flow through `KotodamaEngine` and plain records/enums defined in `crates/kotodama-ffi/src/`:

- **Initialization & Models:** `KotodamaEngine::new(data_dir, cache_dir)`, `model_status()`, `preload_phoneme_model()`, `ensure_phoneme_model(callback)`, `is_scorer_loaded()`.
- **Lessons & Practice:** `generate_today_lesson()`, `generate_focused_lesson(kind)`, `generate_placement_check()`, `load_item_reference_audio(...)`, `record_listening_answer(...)`, `evaluate_speaking_take(...)` (returns mora clarity, rhythm ratios, loudness warning, coaching cues, both **Actual Timing** and **Aligned to Native** pitch contours, and optional `Native → 300ms → Your Take` A/B PCM audio), and `complete_daily_lesson(...)`.
- **Learn Reference Library:** `list_micro_lessons()`, `list_mora_chart(category)`, `find_deck_examples_for_lesson(...)`, `find_deck_examples_for_mora(...)`, `load_example_audio(...)`.
- **Dashboard, Settings & Sync:** `get_dashboard_snapshot()`, `get_active_deck_summary()`, `get_settings()`, `update_settings(...)`, `reset_progress()`, `factory_reset(delete_models)`, `export_progress_json(...)`, `export_progress_csv(...)`, `parse_pairing_qr(...)`, `pair_with_qr_json(...)`, `pair_manual(...)`, `sync_with_host()`, `unpair_host()`.
- **Copy & Mic Isolation Rules:** All user-facing strings returned by `kotodama-ffi` use calm, plain English (zero internal jargon) with proper singular/plural grammar (`1 day`, `1 lesson`). Mobile UIs must isolate microphone capture strictly to `SpeakingWarmup` and `SpeakingDrill` steps.

### Generating Bindings

```bash
# Build Android .so libraries (arm64-v8a, x86_64) + Kotlin UniFFI bindings
./scripts/build-android-ffi.sh --debug

# Or generate Swift bindings for a community iOS/SwiftUI PR (example on macOS)
cargo build --release -p kotodama-ffi --lib --target aarch64-apple-ios
cargo run -p kotodama-ffi --features bindgen-cli --bin uniffi-bindgen -- \
  generate --library target/aarch64-apple-ios/release/libkotodama_ffi.a \
  --language swift --out-dir mobile/ios/Generated
```

## Verification Gate

Before opening a PR, please ensure every check passes:

```bash
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
cargo deny check licenses

# Android unit tests & debug APK
./scripts/build-android-ffi.sh --debug
(cd mobile/android && ./gradlew testDebugUnitTest assembleDebug)
```

All commits must follow [Conventional Commits](https://www.conventionalcommits.org/), all `.rs`/`.kt` source files must start with `// SPDX-License-Identifier: MPL-2.0`, and all dependencies must comply with our `MPL-2.0` policy in `deny.toml`.
