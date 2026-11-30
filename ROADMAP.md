# Kotodama Build Roadmap (to v1.0.0)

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
