# Agent Engineering Rules & Constraints — Kotodama

You are building **Kotodama**, a local-first Japanese pronunciation and pitch-accent trainer structured as a Rust Cargo workspace (desktop app, reusable core/scoring crates, and companion Android client). Follow these rules strictly on every commit and iteration.

## 1. Rust Style & Architecture
- **Idiomatic Rust:** Write clean, idiomatic Rust. Avoid `.unwrap()` and `.expect()` in production code.
- **Strict Crate Boundaries:**
  - `kotodama-scoring`: Pure Rust G2P, DSP, phoneme CTC, phonetic hazard analysis, and pitch-accent scoring library (`crates.io`-ready). Zero dependencies on `rusqlite`, `iced`, `cpal`, `rodio`, `rfd`, or `dirs` (accept explicit `cache_dir: &Path` and `&[f32]` PCM slices). Do not make breaking changes to `kotodama-scoring`'s public API during `PATCH` (`0.0.x`) or `MINOR` (`0.x.0`) releases.
  - `kotodama-core`: App-level domain logic (Anki BYOR corpus indexing, reference-audio verification, sync-safe SQLite, Learner Skill Profile & Adaptive Daily Lesson Planner, CSV/JSON export, LAN sync protocol). Zero dependencies on `iced`, `cpal`, `rodio`, or `rfd`. All SQLite schema changes must use additive, backwards-compatible `ALTER TABLE` / `CREATE TABLE IF NOT EXISTS` migrations so existing user databases upgrade cleanly.
  - `kotodama-desktop`: Iced desktop UI, `cpal`/`rodio`/`symphonia`/`opus-decoder` hardware audio I/O, and embedded LAN sync HTTP/mDNS host.
  - `kotodama-ffi` (Phase 20+): Thin UniFFI bindings exposing `kotodama-core` to mobile clients (`mobile/android`).
- **Domain-Scoped Models & File Size:** Group domain structs/enums under `models/` and re-export from `models/mod.rs`. Keep single files under ~800–1,000 lines; delete superseded heuristics rather than layering workarounds.
- **Documentation & Comments:**
  - Require `///` rustdoc comments on **all `pub` items** (and module roots) in `kotodama-scoring` and `kotodama-core`, describing **WHAT** they do without broken bracket links. Internal `pub(crate)`/private items rely on self-documenting names instead of boilerplate docstrings.
  - Only add inline comments for non-obvious magic numbers or DSP/math invariants.
- **No Unjustified `#[allow(dead_code)]`:** Wire code into live paths, gate test helpers behind `#[cfg(test)]`, or delete dead items.

## 2. Error Handling Philosophy (Application Rust)
- Use `anyhow::Result` with descriptive `.context("...")` messages to propagate errors cleanly up to the application or FFI boundary.
- **Never crash on recoverable user errors:** File-not-found, invalid deck paths, missing/corrupt audio files, offline model/dictionary downloads, or disconnected microphones MUST be caught in Iced's `update` loop (or returned cleanly across FFI) and surfaced as a friendly, dismissible popup or toast explaining what went wrong.
- Reserve hard exits strictly for truly unrecoverable startup failures, printing a clear, human-readable error message.

## 3. UI Architecture & User-Facing Copy Rules
- **Make Illegal States Unrepresentable:** Model the active Practice flow as an explicit Rust `enum` (`Teaching`, `ListeningQuiz`, `SpeakingWarmup`, `SpeakingDrill`, `LessonComplete`). Audio capture, VAD timers, and recording hotkeys (`R`) MUST be structurally unreachable outside `SpeakingWarmup` and `SpeakingDrill`.
- **Delete Superseded Flows:** Never hide, layer over, or leave legacy card-queue / FSRS screens or handlers behind when replacing a workflow. Delete dead UI panels, dead messages, and dead state fields cleanly.
- **Calm, Human Product Copy (No Internal Jargon in UI):**
  - Write all UI labels, buttons, empty states, coaching cues, toasts, and `README.md` prose like a calm, modern language app—never like an engineering spec, lab report, or anime monologue.
  - **Never** expose internal architecture terms in user-facing text: ban `"BYOR"`, `"HVPT"`, `"Ear-First Gate"`, `"Teaching Intro"`, `"Perception Drill"`, `"Ceiling-Bounded"`, `"FSRS"`, `"VAD speech threshold"`, and `"exemplars"`. Use plain English instead (`"recordings from your deck"`, `"Listening Stage"`, `"Lesson Guide"`, `"Listening Practice"`, `"Max Sentence Length"`, `"Couldn't hear speech — try speaking a little louder"`).
  - Always use proper singular/plural grammar (`1 day`, `1 lesson` — never `1 days`, `1 lessons`).

## 4. Verification & Testing Gate
- Write focused unit tests (`#[cfg(test)]`) covering core algorithms, edge cases, and regressions (skip trivial getter/setter tests).
- **Fast Iteration vs. Final Gate:** While implementing/debugging, scope checks to the crate being edited (`cargo test -p <crate>` / `cargo clippy -p <crate> --all-targets -- -D warnings`). Run the full workspace gate **once** at the end of the phase before tagging:
  1. `cargo test --workspace`
  2. `cargo clippy --workspace --all-targets -- -D warnings`
  3. `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps`
  4. `cargo deny check licenses`
- **Behavior-Preserving Refactors:** Never delete, weaken, or `#[ignore]` existing tests during refactors.

## 4. Git Workflow, Commits & Pushing
- **Atomic Commits:** Commit and push (`git push origin <branch>`) after any meaningful, self-contained unit of work (e.g., finishing a module, adding a UI view, implementing a scoring algorithm with tests). Never accumulate thousands of lines into a single mega-commit.
- **Conventional Commits:** Every commit message MUST follow the Conventional Commits specification:
  - `feat(scoring): classify phonetic hazards and difficulty scores`
  - `fix(anki): sanitize A/B dialogue turns before G2P alignment`
  - `refactor(scoring): simplify short-utterance YIN windowing`
  - `docs(readme): document targeted challenge drills`
  - `test(dsp): add short-mora pitch verification guard tests`
- **Versioning & Tagging:** Follow Semantic Versioning (`MAJOR.MINOR.PATCH`). At the end of each completed phase in `ROADMAP.md`, update the workspace version in `Cargo.toml` (and member crates), update `CHANGELOG.md` and `README.md`, commit the release, create an annotated GPG-signed git tag (e.g., `git tag -a v1.3.3 -m "Release v1.3.3"`), and push both commits and tags (`git push --follow-tags`).

## 5. Documentation, Licensing & Attribution
- **License:** Mozilla Public License 2.0 (`MPL-2.0`). Include the SPDX header `// SPDX-License-Identifier: MPL-2.0` at the top of every `.rs` file.
- **Third-Party Notices & Dependencies:** Keep `THIRD_PARTY_NOTICES.md` and `deny.toml` up to date whenever dependencies, ML weights, or dictionary assets change, and ensure `LICENSE` and `THIRD_PARTY_NOTICES.md` are bundled in all release packages.
- **Changelog:** Maintain `CHANGELOG.md` following [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) (`Added`, `Changed`, `Fixed`, `Removed`), crediting external contributors where applicable.
- **README:** Maintain a clear, user-facing root `README.md` and `crates/kotodama-scoring/README.md` covering features, Anki sync, keyboard shortcuts, licensing/attributions, and build/install instructions.

## 6. Project Directory Layout
Strictly adhere to this Cargo workspace layout so responsibilities remain cleanly separated and no single file grows into a monolith:
```text
kotodama/
├── .github/
│   └── workflows/
│       ├── ci.yml                 # GitHub Actions (workspace test, clippy, rustdoc, cargo-deny)
│       └── release.yml            # Automated cross-platform desktop (& Android APK in Phase 20+) builds
├── assets/                        # App icons (.svg, .png, .ico, .icns), .desktop, AppStream metainfo
├── packaging/
│   └── arch/                      # PKGBUILD & .SRCINFO for Arch Linux
├── AGENTS.md
├── SPEC.md
├── ROADMAP.md
├── CHANGELOG.md
├── THIRD_PARTY_NOTICES.md         # Transitive crate, model & dictionary notices
├── deny.toml                      # cargo-deny MPL-2.0 license & advisory policy
├── LICENSE                        # MPL-2.0
├── README.md
├── .gitignore                     # Ignore /target, *.db, *.sqlite, temp Anki copies, .env
├── Cargo.toml                     # Workspace root
└── crates/
    ├── kotodama-scoring/          # Standalone publishable scoring crate (crates.io)
    │   ├── Cargo.toml             # crates.io metadata; zero SQLite/Anki/UI/dirs deps
    │   ├── README.md
    │   └── src/
    │       ├── lib.rs             # JapaneseScorer API (mora, pitch, combined, hazards) + asset builders
    │       ├── g2p.rs             # jpreprocess kana, phoneme & canonical H/L pitch targets
    │       ├── dsp.rs             # YIN F0, z-score norm, DTW, WSOLA, resampling
    │       ├── mora.rs            # CTC forward GOP, duration ratios, Japanese allophones
    │       ├── pitch.rs           # 2-state H/L Viterbi & pitch-accent error scoring
    │       └── models.rs          # Scorer config, asset management, hazard tags & output structs
    ├── kotodama-core/             # Pure-Rust application core (zero Iced/cpal/rodio/rfd deps)
    │   ├── Cargo.toml
    │   └── src/
    │       ├── lib.rs
    │       ├── models/            # Domain-scoped structs & enums (anki, audio, scoring, storage, sync)
    │       ├── anki/              # Safe SQLite temp-copy / AnkiConnect reader & audio validator
    │       ├── learn/             # Built-in micro-lessons, mora chart, BYOR example matching & Daily Lesson Planner
    │       ├── scoring/           # Reference audio self-verification & practice scoring helpers (re-exports kotodama-scoring)
    │       ├── storage/           # Sync-safe SQLite (UUID events, tombstones, Skill Profile, BYOR corpus) & export
    │       └── sync/              # LAN sync manifest, event deduplication & audio SHA-256 helpers
    ├── kotodama-desktop/          # Iced desktop binary crate
    │   ├── Cargo.toml             # Desktop deps + cargo-packager metadata
    │   ├── build.rs               # Windows icon/resource embedding
    │   └── src/
    │       ├── main.rs            # Entry point, Iced application bootstrap & desktop integration
    │       ├── audio/             # cpal mic capture + VAD, rodio/symphonia/opus-decoder playback
    │       ├── sync_server.rs     # Embedded LAN HTTP host, mDNS broadcaster & QR pairing
    │       └── ui/                # Thin coordinator (mod.rs), state, messages, handlers/, theme, views
    └── kotodama-ffi/              # UniFFI mobile bridge crate (added in Phase 20)
        ├── Cargo.toml
        └── src/
            └── lib.rs             # Platform-agnostic FFI surface for Android (and community iOS PRs)
```
*(Note: `mobile/android/` is added at the repo root in Phase 20 alongside `crates/kotodama-ffi/`.)*

## GitHub Remote, GPG Signing & CI/CD
-   **Remote & Branch:** The remote is GitHub (`origin`) and primary development/releases live on `main`.
-   **GPG Signing:** Commits and annotated tags use **GPG** signing. Do not pass `--no-gpg-sign` or override signing configs. Allow interactive time/retries if a **GPG** passphrase prompt appears, and pause to notify the user if **GPG** signing fails due to a locked keyring.
-   **Repository Hygiene & CI:**
    -   Maintain `.gitignore` (excluding `/target`, local `.db`/`.sqlite` files, temporary Anki copies, Android build artifacts, and OS/editor artifacts).
    -   Maintain `.github/workflows/ci.yml` to run `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps`, and (from Phase 15.5 onward) `cargo deny check licenses` on pushes and pull requests to `main` (installing `libasound2-dev` and `libxkbcommon-dev` on Ubuntu runners).
    -   If `gh` CLI is authenticated, create GitHub Releases corresponding to SemVer tags (`Kotodama vX.X.X`) using the matching `CHANGELOG.md` notes once CI and release workflows succeed.

## Phase Execution Protocol
Whenever the user says `Start Phase X`:
1. Read only the target Phase X section of `ROADMAP.md` (plus `SPEC.md` only if architecture/UI rules are needed).
2. **Plan Gate:** For `MINOR`/`MAJOR` feature phases, output a concise bulleted plan (files to touch + new tests) in chat—skip creating a separate Artifact file unless asked—and wait for approval. For small `PATCH` hotfixes (`vX.Y.Z` where `Z > 0`), execute directly without pausing for a Plan Gate unless requirements are ambiguous.
3. **Execution:**
   - Execute strictly Phase X—never bleed into Phase X+1.
   - Commit and push atomically after meaningful units of work using Conventional Commits (`git push origin main`).
   - Run the full workspace verification gate once all edits are complete, then bump `Cargo.toml`, update `CHANGELOG.md` and `README.md`, commit, tag (`git tag -a vX.X.X -m "Release vX.X.X"`), and `git push --follow-tags`.
   - Do **not** sleep/poll waiting for GitHub Actions CI workflows to finish; local workspace checks + `cargo deny` are the completion gate. Stop immediately after pushing `--follow-tags` and summarize what shipped.
4. **Low-Budget Checkpoint:** If the user says `Checkpoint` or `Pause`, stop starting new work immediately, leave the working tree clean/compilable, and print a concise handoff summary in chat listing completed commits, current state, and the exact next step.
