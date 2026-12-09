# Kotodama Build Roadmap (v1.0.0 → v2.0.0)

Execute one phase at a time. Commit and push logically after each meaningful unit of work using Conventional Commits. At the end of each phase, run `cargo test`, `cargo clippy --all-targets -- -D warnings`, and `cargo doc --no-deps`, update `CHANGELOG.md` and `README.md`, bump `Cargo.toml`, tag the version, and push with `--follow-tags`.

- [x] **Phase 1: Foundation & Centralized Models (`v0.1.0`)**
  - Initialize Cargo project (`kotodama`), MPL-2.0 `LICENSE`, `CHANGELOG.md`, and initial `README.md`.
  - Define core domain structs and enums in `src/models.rs` (`DeckConfig`, `FieldMapping`, `AnkiCard`, `PracticeMode`, `PitchAnalysis`, `MoraAttempt`, `KanaStats`, `FsrsCardState`, `DailyStreak`, `AppErrorToast`).
  - Set up the warm/playful Iced theme in `src/ui/theme.rs`, basic navigation shell (Setup, Practice, Dashboard, Settings), and dismissible error toast/popup handling.
  - Add adaptive cross-platform Light/Dark mode (`v0.1.1`) with `ThemePreference` (`System`, `Light`, `Dark`), live OS detection, top-bar toggle, and persisted Settings selector.

- [x] **Phase 2: Anki Ingestion & Field Mapper (`v0.2.0`)**
  - Implement safe `collection.anki2` temp-copy reader in `src/anki/reader.rs` filtering for learned/review cards (`queue = 2`).
  - Implement audio pre-flight validator in `src/anki/validator.rs` (missing files, `< 200ms`, clipping).
  - Build the Setup UI with deck picker, field-mapping dropdowns, GIGO warning banner, live card preview, and graceful file-picker error popups.

- [x] **Phase 3: Audio Pipeline & DSP Engine (`v0.3.0`)**
  - Implement `cpal` mic capture, VAD silence trimming, auto-stop silence detection, and `symphonia`/`rodio` playback (including `0.75x` / `1.0x` speed toggle).
  - Implement $F_0$ pitch extraction, semitone median normalization, and DTW pitch error % in `src/audio/dsp.rs` with synthetic sine-wave unit tests.
  - Add a Mic Calibration bar in Settings.

- [x] **Phase 4: Mora Scoring, FSRS Bridge & Local DB (`v0.4.0`)**
  - Implement local SQLite schema in `src/storage/db.rs` for streaks, review logs, per-kana confusion counts, and independent FSRS states.
  - Implement `src/scoring/mora.rs` (pluggable scorer + top-5 mistakes aggregation) and `src/scoring/fsrs_bridge.rs` (configurable score-to-rating thresholds + manual override).
  - Implement CSV and JSON exporters in `src/storage/export.rs`.

- [x] **Phase 5: Practice Views & Ergonomics (`v0.5.0`)**
  - Build Mora Purity, Pitch Testing (with Iced `Canvas` pitch contour overlay), and Combined Shadowing screens.
  - Wire up keyboard-first shortcuts (`Space`, `R`, `T`, `1–4`), Blind/Audio-Only mode, and Daily Session Cap tracking.

- [x] **Phase 6: Analytics Dashboard & Export UI (`v0.6.0`)**
  - Build Dashboard with daily streak badge, daily goal progress, and accuracy-over-time line graphs (mora clarity % and pitch error %).
  - Build per-kana breakdown view displaying accuracy % and top-5 most common mistakes per kana, plus per-card pitch error history and CSV/JSON export buttons.

- [x] **Phase 7: Persistence, Rollover & UX Flow Fixes (`v0.7.0`)**
  - Persist imported deck metadata, field mappings, and learned cards in SQLite so they survive app restarts without re-importing.
  - Add a **"Sync / Update Deck from Anki"** button in Settings (and optional auto-check on launch) that merges newly learned Anki cards while preserving existing FSRS states and card exclusions.
  - Convert Setup from a permanent sidebar tab into a **first-launch modal onboarding dialog** (when no deck is saved), accessible later via Settings.
  - Fix date-rollover logic using local calendar dates: reset daily goal progress at midnight and break/reset the streak to `0` if an entire calendar day was missed.
  - Add persisted **Microphone Gain / Sensitivity** and **VAD Noise Threshold** sliders to Settings with live meter feedback.
  - Remove the debug `"Preview Recoverable Error Toast"` button from Settings.
  - Add unit tests for deck persistence, incremental Anki sync, daily goal rollover, missed-day streak reset, and mic gain scaling.

- [x] **Phase 8: Real Japanese Phoneme Mora Scoring (`v0.8.0`)**
  - Replace the heuristic/envelope mora scorer in `src/scoring/mora.rs` with genuine Japanese phoneme/CTC recognition (e.g., local ONNX Japanese `wav2vec2` phoneme CTC model via `ort` or equivalent pure/local phonetic aligner) computing per-mora Goodness-of-Pronunciation (GOP) posteriors.
  - Preserve Japanese allophone tolerances (`[g]`/`[ŋ]` for `が`-row, devoiced `い`/`う` in voiceless contexts and `です`/`ます`, assimilated `ん`).
  - Handle first-run model download/caching gracefully with a progress bar and clear offline error handling.
  - Add strict regression tests confirming mismatched speech (e.g., `"something else"` for `日本語`) fails near `0%` while accurate Japanese audio passes.

- [x] **Phase 9: End-to-End Integration Testing & Final Polish (`v0.9.0`)**
  - [x] Audit all error paths to verify zero panics on missing files, changed Anki schemas, offline model checks, or unplugged audio devices.
  - [x] Add end-to-end integration tests covering first-run deck import -> restart persistence -> incremental Anki sync -> audio scoring -> FSRS update -> date rollover -> CSV/JSON export.
  - [x] Refine UI spacing, warm micro-copy, and `Canvas` rendering performance across Light and Dark modes.
  - [x] Add a progress reset option in the settings with verification that resets all app progress.
  - [x] Start the app on the Dashboard tab, with the Practice tab under it, followed by Settings.
  - [x] Fix bug where when starting practice with a formerly imported deck the collection.media path is not saved/recreated and you get an error asking you to verify the collection.media path.
  - [x] Fix bug where when you try to do sentance audio instead of word audio for Combined Shadowing or Mora Purity the Mora scoring still only has the base word, not the sentance.
  - [x] Add an about/info section for when you click on the version string at the bottom of the window that then pops up the app name, link to the github repo (https://github.com/Daniel-McLarty/kotodama/releases), my name (Daniel McLarty) as the creator, the Licnese (MPL), the app version, and anything else important for an about/info page.

- [x] **Phase 10: Cross-Platform CI/CD Packaging & Production Release (`v1.0.0`)**
  - Add `.github/workflows/ci.yml` to run `cargo test`, `cargo clippy --all-targets -- -D warnings`, and `cargo doc --no-deps` on every push and pull request across Linux, macOS, and Windows.
  - Add desktop metadata & assets (`assets/kotodama.desktop`, SVG/PNG icons, AppStream metainfo) for clean Linux desktop integration.
  - Add `packaging/arch/PKGBUILD` (and `.SRCINFO`) configured to build Kotodama via `makepkg` with `alsa-lib` dependencies.
  - Add `.github/workflows/release.yml` triggered on `v*` tags (and `workflow_dispatch`) to build and upload release artifacts to the GitHub Release:
    - **Linux:** `.deb`, `.rpm`, and `.AppImage` packages (built with `libasound2-dev`), plus Arch Linux `.pkg.tar.zst` verified inside an `archlinux:base-devel` container via `makepkg`.
    - **Windows:** `.msi` / NSIS `.exe` installer and `.zip` archive (`x86_64-pc-windows-msvc`).
    - **macOS:** `.dmg` application bundle (`aarch64-apple-darwin` and `x86_64-apple-darwin`).
    - Auto-populate release notes from `CHANGELOG.md` and generate SHA256 checksums (`SHA256SUMS.txt`).
    - Make sure to use an optimized release profile for all executible builds.
  - **App Icon & Cross-Platform Asset Pipeline:**
    - Design a clean vector master icon at `assets/icon.svg` matching Kotodama's warm palette (coral/sage/cream acoustic wave + pitch-accent motif) and render multi-resolution PNGs (`16x16` through `512x512`), `assets/icon.ico` (Windows), and `assets/icon.icns` (macOS).
    - Embed the window icon at runtime via `iced::window::icon` and configure `build.rs` (`winres`) plus `cargo-packager` / `.desktop` / `PKGBUILD` metadata so Windows `.exe`/`.msi`, macOS `.app`/`.dmg`, and Linux `.deb`/`.rpm`/`.AppImage`/`makepkg` builds all ship with the icon.
  - Finalize user-facing `README.md` (download & install instructions for Windows, macOS, `.deb`, `.rpm`, `AppImage`, and Arch `makepkg`, first-run onboarding guide, Anki sync workflow, mic calibration, keyboard shortcuts).
  - Finalize `CHANGELOG.md` for `1.0.0`, verify all local and CI checks pass, and push the signed `v1.0.0` tag to trigger the automated cross-platform release.

- [x] **Phase 11: Codebase Audit, Modularization & DRY Refactor (`v1.0.1`)**
  - [x] Produce a read-only audit of DRY violations, unnecessary `.clone()` hot paths, visibility leaks, and all `#[allow(dead_code)]` annotations across `src/`.
  - [x] Add characterization unit tests for `src/ui/setup.rs` before refactoring it.
  - [x] Split `src/models.rs` into domain-scoped submodules under `src/models/` with clean re-exports.
  - [x] Decompose `src/ui/mod.rs` into a thin coordinator + `state.rs`, `messages.rs`, `settings.rs`, and domain-scoped `handlers/`.
  - [x] Remove unjustified `#[allow(dead_code)]` items (wire `scoring/pitch.rs` cleanly or remove dead wrappers) and apply approved DRY cleanups without changing user-facing behavior.

- [x] **Phase 12: Shape-Aware & Mora-Aligned Pitch Scoring (`v1.1.0`)**
  - [x] Add variance / z-score normalization (with a minimum semitone floor so monotone speech doesn't amplify noise) to `src/audio/dsp.rs` so calm speakers aren't penalized against expressive voice actors.
  - [x] Add a Sakoe-Chiba warping band (e.g., 15–25% of contour length) and slope ($\Delta F_0$) weighting to `dtw_pitch_distance` so DTW rewards matching where pitch rises/drops and can't warp a wrong accent into a passing score.
  - [x] Add mora-aligned pitch evaluation by projecting HuBERT CTC forced-alignment frame spans from `src/scoring/mora.rs` onto the $F_0$ contour, comparing per-mora median pitch transitions (rise / flat / drop) between reference and user audio, and surfacing which mora dropped early or late in the Practice UI.
  - [x] Add synthetic and fixture-based unit tests verifying that (a) identical accent shapes at different expressiveness ranges score highly, and (b) swapped accent patterns (e.g., High-Low vs. Low-High) are decisively penalized.

- [x] **Phase 13: Cargo Workspace Extraction & Sync-Safe SQLite Schema (`v1.1.4`)**
  - [x] Convert the repo into a Cargo workspace: `crates/kotodama-core` (pure Rust library: `models`, `anki`, `dsp`, `scoring`, `storage`) and `crates/kotodama-desktop` (`ui`, `audio/capture`, `audio/playback`, packaging). Verify CI, `PKGBUILD`, and release workflows stay green.
  - [x] Add a backwards-compatible SQLite migration adding `event_id` (UUID), `device_id`, `updated_at_ms` + `deleted` tombstones on mutable tables, and `audio_sha256` on imported cards.
  - [x] Implement deterministic FSRS state replay from the append-only review log with migration and merge unit tests.

- [x] **Phase 14: Desktop Local WiFi Sync Server (`v1.2.0`)**
  - [x] Implement a local LAN sync module (`sync/` in `kotodama-core` + embedded HTTP host in `kotodama-desktop`) with mDNS discovery and one-time QR pairing token auth.
  - [x] Expose `GET /sync/manifest`, `GET /sync/audio/:sha256`, and `POST /sync/reviews` with idempotent `event_id` deduplication and deterministic FSRS merge.
  - [x] Add a "Local WiFi Sync" section in Desktop Settings (enable/disable toggle, QR code pairing modal, paired devices list, revoke button) plus end-to-end two-device sync integration tests.
  - [x] Acknowledge in the CHANGELOG for this version what mattias did in his two commits which made some bug fixes that were then upstreamed.

- [x] **Phase 15: Canonical Dictionary G2P, Principled Scoring & Reference Audio Verification (`v1.3.0`)**
  - **Pure-Rust Japanese G2P & Dictionary Pitch (`jpreprocess` in `kotodama-core`):**
    - [x] Integrate `jpreprocess` (with bundled/first-run cached dictionary assets) to convert raw Japanese text (kanji, kana, particles, conjugations) into canonical mora readings, OpenJTalk phoneme sequences, and per-mora `H` / `L` dictionary pitch-accent patterns—replacing ad-hoc text/particle heuristics.
  - **Principled Mora, Timing & Pitch Algorithms (Replacing Heuristic Glue):**
    - [x] **Duration Ratios for `っ` & Long Vowels:** Compute self-normalized frame duration ratios from CTC forced alignment (`~1.7x–2.2x` regular vowel duration for long vowels; sustained silent/low-RMS closure ratio for geminate `っ`) to catch timing minimal pairs (*obasan* vs. *obaasan*, *kite* vs. *kitte*) independent of speaking speed.
    - [x] **CTC Log-Likelihood Ratio GOP:** Replace hand-tuned frame-probability rules with the standard CTC forward-algorithm log-likelihood ratio ($\log P(L_{\text{canonical}} \mid X) - \log P(L_{\text{perturbed}} \mid X)$) to score minimal pairs (`つ` vs. `す`, `じ` vs. `ず`, `ん` drop) cleanly.
    - [x] **2-State (`H` / `L`) Viterbi Pitch-Accent Decoding:** Decode voiced per-mora median semitones (skipping devoiced/unvoiced morae) into `H`/`L` states via a 2-state Viterbi pass and verify whether the downstep (`H → L`) matches the canonical `jpreprocess` accent pattern, decoupled from speaker expressiveness.
  - **Reference Audio Self-Verification Gate on Import & Sync:**
    - [x] During Anki deck import and incremental sync, score each card's reference audio against its `jpreprocess` canonical mora and `H`/`L` pitch targets using the exact same scorer used for learner takes.
    - [x] Automatically flag and non-destructively auto-exclude cards whose reference audio fails canonical verification (e.g., mismatched reading/audio clip, wrong pitch pattern, or noisy/BGM-corrupted audio), surfacing the failure reason in Setup/Settings so the user can inspect or manually override if desired.
    - [x] Persist verification status in SQLite (`kotodama-core`) so re-syncs don't re-run inference on already verified audio hashes (`audio_sha256`).
  - **Subtractive Cleanup & Verification:**
    - [x] Delete superseded text/particle/threshold heuristic code in `scoring/` so the module shrinks in net line count while passing all existing and new minimal-pair, timing, and bad-reference-rejection tests.
    - [x] Run `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo doc --workspace --no-deps`, update `CHANGELOG.md` and `README.md`, bump version to `1.3.0`, tag `v1.3.0`, and push with `--follow-tags`.

- [ ] **Phase 15.5: Extract `kotodama-scoring` (`crates.io`), SBOM & License Compliance (`v1.3.1`)**
  - **Extract Standalone `crates/kotodama-scoring` Library Crate:**
    - Split pure Japanese pronunciation, DSP, G2P, and ML scoring (`jpreprocess`, YIN $F_0$, z-score DTW, 2-state `H`/`L` Viterbi pitch scoring, `ort` HuBERT phoneme CTC, CTC-GOP minimal-pair scoring, and `っ`/long-vowel duration ratios) out of `kotodama-core` into `crates/kotodama-scoring` with zero SQLite, Anki, FSRS, or UI dependencies.
    - Design a clean, ergonomic public API for external `crates.io` consumers:
      - `ScorerAssets` / `JapaneseScorer` constructors with explicit caller-supplied `cache_dir: &Path`, first-run model/dictionary download helpers (with progress callbacks), and offline local-path constructors.
      - Direct methods for **Mora-only**, **Pitch-only** (canonical `jpreprocess` `H`/`L` targets with optional reference audio), and **Combined Mora + Pitch** scoring taking plain `&[f32]` PCM buffers and sample rates.
      - Complete crate-level `README.md`, runnable `rustdoc` examples, and `Cargo.toml` metadata (`MPL-2.0`, description, repository, keywords, categories).
    - Re-export `kotodama-scoring` types from `kotodama-core` so `kotodama-desktop` and future `kotodama-ffi` remain seamless.
  - **Transitive Dependency & Asset Audit (`cargo-deny` / `cargo-about`):**
    - Generate a full SBOM and audit every direct and transitive crate in `Cargo.lock`, plus bundled/downloaded assets (`jpreprocess` / NAIST-JDIC dictionary data, `japanese-hubert-base-phoneme-ctc-v4-ONNX` weights, and bundled SQLite), for `MPL-2.0` compatibility.
    - Flag and replace or isolate any incompatible, copyleft-incompatible (`GPL`/`AGPL`), or non-commercial (`CC-BY-NC`) dependencies or assets.
  - **Third-Party Notices, Packaging & In-App Attribution:**
    - Generate and commit `THIRD_PARTY_NOTICES.md` covering all transitive Rust dependencies, ML weights, and dictionary assets, and bundle `LICENSE` + `THIRD_PARTY_NOTICES.md` into all Windows, macOS, and Linux release packages.
    - Update the in-app **About / Info** modal and root `README.md` to credit upstream libraries, models, and dictionaries.
  - **CI License Gate, `crates.io` Dry-Run & Release (`v1.3.1`):**
    - Add `deny.toml` and `cargo deny check licenses` to `.github/workflows/ci.yml`.
    - Verify `cargo publish --dry-run -p kotodama-scoring` (confirming package size is well under `crates.io`'s 10 MB limit and zero path/git dependencies exist).
    - Run `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo doc --workspace --no-deps`, update `CHANGELOG.md`, bump workspace versions to `1.3.1`, tag `v1.3.1`, and push with `--follow-tags` (ready for `cargo publish -p kotodama-scoring`).

- [ ] **Phase 16: Android Companion App & Multi-Device Release (`v2.0.0`)**
  - Add `crates/kotodama-ffi` using **UniFFI** to expose `kotodama-core` (scoring, FSRS, sync-safe SQLite, and LAN sync client) with generated Kotlin bindings (keeping the FFI layer platform-agnostic so community iOS/SwiftUI PRs can reuse it directly).
  - Build the Android companion app (`mobile/android`, Kotlin + Jetpack Compose):
    - Native 16 kHz mono mic capture (`AudioRecord` / `Oboe`) and playback.
    - On-device quantized HuBERT phoneme CTC inference (`model_q4.onnx`) and shape-aware pitch scoring via `kotodama-core`.
    - Local WiFi discovery (`NsdManager` / mDNS), QR-code pairing with Kotodama Desktop, incremental card/audio sync, and offline review-log merging.
    - Practice views (Mora Purity, Pitch Accent, Combined Shadowing) and Dashboard streaks/kana breakdown.
  - Add Android build & unit-test jobs to `.github/workflows/ci.yml` and ship signed release `.apk` artifacts in `.github/workflows/release.yml` alongside desktop builds.
  - Document the `kotodama-ffi` contract and an explicit *"Android is officially maintained; iOS/SwiftUI community PRs are welcome"* note in `README.md` and `CONTRIBUTING.md`.
