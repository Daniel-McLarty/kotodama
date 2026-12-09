# Agent Engineering Rules & Constraints — Kotodama

You are building **Kotodama**, a local-first Japanese pronunciation and pitch-accent trainer structured as a Rust Cargo workspace (desktop app, reusable core/scoring crates, and companion Android client). Follow these rules strictly on every commit and iteration.

## 1. Rust Style & Architecture
- **Idiomatic Rust:** Write clean, idiomatic Rust. Avoid `.unwrap()` and `.expect()` in production code.
- **Strict Crate Boundaries:**
  - `kotodama-scoring` (Phase 15.5+): Pure Rust G2P, DSP, phoneme CTC, and pitch-accent scoring library (`crates.io`-ready). Must have **zero** dependencies on `rusqlite`, `iced`, `cpal`, `rodio`, `rfd`, or `dirs` (accept explicit `cache_dir: &Path` and `&[f32]` PCM slices).
  - `kotodama-core`: App-level domain logic (Anki ingestion, reference-audio verification, sync-safe SQLite, FSRS scheduling, CSV/JSON export, LAN sync protocol). Must have **zero** dependencies on `iced`, `cpal`, `rodio`, or `rfd`.
  - `kotodama-desktop`: Iced desktop UI, `cpal`/`rodio`/`symphonia`/`opus-decoder` hardware audio I/O, and embedded LAN sync HTTP/mDNS host.
  - `kotodama-ffi` (Phase 16+): Thin UniFFI bindings exposing `kotodama-core` to mobile clients (`mobile/android`).
- **Domain-Scoped Models:** Group shared domain structs and enums into cohesive submodules under `models/` (e.g., `models/anki.rs`, `models/audio.rs`, `models/scoring.rs`, `models/storage.rs`, `models/sync.rs`, `models/ui.rs`) and re-export them from `models/mod.rs`. Keep single files under ~800–1,000 production lines; split by responsibility before a file becomes a monolith.
- **Modularization & Subtractive Discipline:** Split files when a module grows beyond a single clear responsibility. Prefer deleting superseded heuristics over layering workarounds, and never introduce single-use wrapper structs or functions that inflate code without reducing duplication.
- **Self-Documenting Code:** Use highly descriptive function, struct, and variable names so the code reads clearly without inline commentary.
- **Documentation Comments (`rustdoc`):**
  - Every public and module-level function, struct, and enum MUST have a `///` doc comment describing **WHAT** it does, never **HOW** it does it.
  - Format comments so `cargo doc --workspace --no-deps` builds with zero warnings.
- **Inline Comments:** Do NOT put comments inside function bodies unless explaining a non-obvious magic number, a DSP/mathematical invariant, or genuinely dense logic that cannot be simplified by renaming.
- **No Unjustified `#[allow(dead_code)]`:** Do not leave `#[allow(dead_code)]` on production items. Either wire the code into the live path, gate test-only helpers behind `#[cfg(test)]`, or remove unused items.

## 2. Error Handling Philosophy (Application Rust)
- Use `anyhow::Result` with descriptive `.context("...")` messages to propagate errors cleanly up to the application or FFI boundary.
- **Never crash on recoverable user errors:** File-not-found, invalid deck paths, missing/corrupt audio files, offline model/dictionary downloads, or disconnected microphones MUST be caught in Iced's `update` loop (or returned cleanly across FFI) and surfaced as a friendly, dismissible popup or toast explaining what went wrong.
- Reserve hard exits strictly for truly unrecoverable startup failures, printing a clear, human-readable error message.

## 3. Verification & Testing Gate
- Every non-trivial function MUST have unit tests (`#[cfg(test)]`) or `rustdoc` tests verifying its behavior.
- Use compile-time guarantees (strong newtypes, enums, `const` assertions) wherever possible.
- **Behavior-Preserving Refactors:** During refactoring phases, NEVER delete, weaken, or `#[ignore]` existing tests. Add characterization tests for uncovered modules before restructuring them.
- Before completing any milestone or pushing a release, you MUST run and pass across the entire workspace:
  1. `cargo test --workspace`
  2. `cargo clippy --workspace --all-targets -- -D warnings`
  3. `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps`
  4. `cargo deny check licenses` (from Phase 15.5 onward, once `deny.toml` is configured)

## 4. Git Workflow, Commits & Pushing
- **Atomic Commits:** Commit and push (`git push origin <branch>`) after any meaningful, self-contained unit of work (e.g., finishing a module, adding a UI view, implementing a scoring algorithm with tests). Never accumulate thousands of lines into a single mega-commit.
- **Conventional Commits:** Every commit message MUST follow the Conventional Commits specification:
  - `feat(scoring): integrate jpreprocess canonical G2P and pitch targets`
  - `fix(audio): trim leading silence before DTW scoring`
  - `refactor(scoring): extract kotodama-scoring crate for crates.io`
  - `docs(readme): add deck field-mapping guide`
  - `test(dsp): add minimal-pair duration ratio tests`
- **Versioning & Tagging:** Follow Semantic Versioning (`MAJOR.MINOR.PATCH`). At the end of each completed phase in `ROADMAP.md`, update the workspace version in `Cargo.toml` (and member crates), update `CHANGELOG.md` and `README.md`, commit the release, create an annotated GPG-signed git tag (e.g., `git tag -a v1.3.0 -m "Release v1.3.0"`), and push both commits and tags (`git push --follow-tags`).

## 5. Documentation, Licensing & Attribution
- **License:** Mozilla Public License 2.0 (`MPL-2.0`). Include the SPDX header `// SPDX-License-Identifier: MPL-2.0` at the top of every `.rs` file.
- **Third-Party Notices (Phase 15.5+):** Keep `THIRD_PARTY_NOTICES.md` and `deny.toml` up to date whenever dependencies, ML weights, or dictionary assets change, and ensure `LICENSE` and `THIRD_PARTY_NOTICES.md` are bundled in all release packages.
- **Changelog:** Maintain `CHANGELOG.md` following [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) (`Added`, `Changed`, `Fixed`, `Removed`), crediting external contributors where applicable.
- **README:** Maintain a clear, user-facing root `README.md` (and `crates/kotodama-scoring/README.md` from Phase 15.5 onward) covering features, Anki sync, keyboard shortcuts, licensing/attributions, and build/install instructions.

## 6. Project Directory Layout
Strictly adhere to this Cargo workspace layout so responsibilities remain cleanly separated and no single file grows into a monolith:
```text
kotodama/
├── .github/
│   └── workflows/
│       ├── ci.yml                 # GitHub Actions (workspace test, clippy, rustdoc, cargo-deny)
│       └── release.yml            # Automated cross-platform desktop (& Android APK in Phase 16+) builds
├── assets/                        # App icons (.svg, .png, .ico, .icns), .desktop, AppStream metainfo
├── packaging/
│   └── arch/                      # PKGBUILD & .SRCINFO for Arch Linux
├── AGENTS.md
├── SPEC.md
├── ROADMAP.md
├── CHANGELOG.md
├── THIRD_PARTY_NOTICES.md         # Generated transitive crate, model & dictionary notices (Phase 15.5+)
├── deny.toml                      # cargo-deny MPL-2.0 license & advisory policy (Phase 15.5+)
├── LICENSE                        # MPL-2.0
├── README.md
├── .gitignore                     # Ignore /target, *.db, *.sqlite, temp Anki copies, .env
├── Cargo.toml                     # Workspace root
└── crates/
    ├── kotodama-scoring/          # Standalone publishable scoring crate (extracted in Phase 15.5)
    │   ├── Cargo.toml             # crates.io metadata; zero SQLite/Anki/UI/dirs deps
    │   ├── README.md
    │   └── src/
    │       ├── lib.rs             # JapaneseScorer API (mora, pitch, combined) + asset builders
    │       ├── g2p.rs             # jpreprocess kana, phoneme & canonical H/L pitch targets
    │       ├── dsp.rs             # YIN F0, z-score norm, DTW, WSOLA, resampling
    │       ├── mora.rs            # CTC forward GOP, duration ratios, Japanese allophones
    │       ├── pitch.rs           # 2-state H/L Viterbi & pitch-accent error scoring
    │       └── models.rs          # Scorer config, asset management & output structs
    ├── kotodama-core/             # Pure-Rust application core (zero Iced/cpal/rodio/rfd deps)
    │   ├── Cargo.toml
    │   └── src/
    │       ├── lib.rs
    │       ├── models/            # Domain-scoped structs & enums (anki, audio, scoring, storage, sync)
    │       ├── anki/              # Safe SQLite temp-copy / AnkiConnect reader & audio validator
    │       ├── scoring/           # Reference audio self-verification & FSRS bridge (re-exports kotodama-scoring)
    │       ├── storage/           # Sync-safe SQLite (UUID events, tombstones, FSRS replay) & CSV/JSON export
    │       └── sync/              # LAN sync manifest, event deduplication & audio SHA-256 helpers
    ├── kotodama-desktop/          # Iced desktop binary crate
    │   ├── Cargo.toml             # Desktop deps + cargo-packager metadata
    │   ├── build.rs               # Windows icon/resource embedding
    │   └── src/
    │       ├── main.rs            # Entry point, Iced application bootstrap
    │       ├── audio/             # cpal mic capture + VAD, rodio/symphonia/opus-decoder playback
    │       ├── sync_server.rs     # Embedded LAN HTTP host, mDNS broadcaster & QR pairing
    │       └── ui/                # Thin coordinator (mod.rs), state, messages, handlers/, theme, views
    └── kotodama-ffi/              # UniFFI mobile bridge crate (added in Phase 16)
        ├── Cargo.toml
        └── src/
            └── lib.rs             # Platform-agnostic FFI surface for Android (and community iOS PRs)
```
*(Note: `mobile/android/` is added at the repo root in Phase 16 alongside `crates/kotodama-ffi/`.)*

## GitHub Remote, GPG Signing & CI/CD
-   **Remote & Branch:** The remote is GitHub (`origin`) and primary development/releases live on `main`.
-   **GPG Signing:** Commits and annotated tags use **GPG** signing. Do not pass `--no-gpg-sign` or override signing configs. Allow interactive time/retries if a **GPG** passphrase prompt appears, and pause to notify the user if **GPG** signing fails due to a locked keyring.
-   **Repository Hygiene & CI:**
    -   Maintain `.gitignore` (excluding `/target`, local `.db`/`.sqlite` files, temporary Anki copies, Android build artifacts, and OS/editor artifacts).
    -   Maintain `.github/workflows/ci.yml` to run `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps`, and (from Phase 15.5 onward) `cargo deny check licenses` on pushes and pull requests to `main` (installing `libasound2-dev` and `libxkbcommon-dev` on Ubuntu runners).
    -   If `gh` CLI is authenticated, create GitHub Releases corresponding to SemVer tags (`Kotodama vX.X.X`) using the matching `CHANGELOG.md` notes once CI and release workflows succeed.

## Phase Execution Protocol
Whenever the user says `Start Phase X` (e.g., `Start Phase 15` or `Start Phase 15.5`):
1.  Read `AGENTS.md`, `SPEC.md`, and `ROADMAP.md` (specifically Phase X).
2.  **Plan Gate (Mandatory First Step):** Do NOT modify any files yet. Create an implementation plan Artifact detailing:
    -   Exact files/crates to create, split, or modify
    -   Any dead-code, DRY, dependency-license, or schema migration items scoped to Phase X
    -   Verification and test cases to add/run Stop and ask the user to approve the plan before editing code.
3.  **Execution (After User Approval):**
    -   Execute strictly Phase X—never bleed work into Phase X+1.
    -   Commit and push atomically after each meaningful sub-unit using Conventional Commits.
    -   Run the full workspace verification gate (`cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps`, plus `cargo deny check licenses` from Phase 15.5 onward) before bumping `Cargo.toml`, updating `CHANGELOG.md` and `README.md`, and pushing the signed SemVer tag.
    -   Create/verify the GitHub Release (`Kotodama vX.X.X`) when all CI tests pass; if CI fails, diagnose and fix until all checks pass.
    -   Stop at the end of Phase X and summarize what shipped.
