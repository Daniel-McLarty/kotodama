# Kotodama Build Roadmap (v1.3.3 → v2.0.0)

Execute one phase at a time following `AGENTS.md`. Commit and push atomically after each meaningful unit of work using Conventional Commits. At the end of each phase, run the full workspace verification gate (`cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps`, and `cargo deny check licenses`), update `CHANGELOG.md` and `README.md`, bump `Cargo.toml`, create a GPG-signed tag, and push with `--follow-tags`.

## Active & Upcoming Phases

- [x] **Phase 15.6: Kaishi Dialogue Parsing, Short-Word Pitch Guard & Wayland Icon Hotfix (`v1.3.3`)**
  - **Dialogue Turn & Parenthetical Sanitization (`kotodama-core` / `kotodama-scoring`):**
    - Strip speaker prefixes (`A:`, `B:`, `Ａ：`, `Ｂ：`) and parenthetical annotations (`(なに・なん)`, `（...）`) before running `jpreprocess` G2P so speaker letters are not phonetically read as `えい` / `びい`.
    - Split multi-turn dialogue prompts (`A: ... B: ...`) into individual turns and evaluate reference audio against both the full text and each individual turn (taking the best match) so cards whose audio only speaks line `B:` verify accurately.
  - **Short-Utterance Pitch Verification Guard:**
    - Tune short-utterance YIN windowing/voicing thresholds and skip automated pitch-mismatch auto-exclusion when an utterance has `< 3` voiced morae (1–2 mora isolated words or words with devoiced vowels like `すき`, `そこ`, `いつ`).
  - **Wayland Titlebar Icon & Desktop Integration (`kotodama-desktop`):**
    - Set `PlatformSpecific { application_id: String::from("kotodama"), ..Default::default() }` in `iced::window::Settings` and ensure `kotodama.desktop` and `kotodama.png` are installed into `$XDG_DATA_HOME/applications/` and `$XDG_DATA_HOME/icons/hicolor/` when missing system-wide so Wayland compositors display the Kotodama window icon.
  - **Tests & Release (`v1.3.3`):**
    - Add unit tests for multi-turn `A: ... B: ...` dialogue matching, parenthetical stripping, and `< 3` voiced-mora pitch exclusion guards.
    - Run workspace test, clippy, rustdoc, and `cargo deny check licenses`, bump version to `1.3.3`, update `CHANGELOG.md`, tag `v1.3.3`, and push with `--follow-tags`.

- [x] **Phase 16: Smart Pronunciation Curriculum, Challenge Drills, FSRS Optimizer & Scoring Fixes (`v1.4.0`)**
  - **Reference Verification & Allophone Fixes (`kotodama-scoring` & `kotodama-core`):**
    - Strip HTML tags/linebreaks (`<br>`, `<div>`, `&nbsp;`) and speaker prefixes (`A:`, `B:`, `Ａ：`, `Ｂ：`) before splitting multi-turn dialogue prompts, and always include the card's base word reading in the candidate verification target set so single-word audio clips (`はい`, `いいえ`, `お願いします`) verify against their word reading even when the sentence field contains a full dialogue.
    - Add spoken `いう` → `ゆう` (`[y u u]`) allophone equivalence for `言う` (`いう`) in `kotodama-scoring`.
    - Skip automated pitch-mismatch auto-exclusion when the detected voiced pitch contour in the reference audio has `< 3` voiced morae (including `0` voiced morae / `--` on short voiceless-heavy words like `ちょっと` or `世界`).
  - **Structural Phonetic Hazard Analyzer & Difficulty Scoring (`kotodama-scoring` & `kotodama-core`):**
    - Scan every imported card's canonical `jpreprocess` mora/phoneme sequence on import/sync (< 10 ms per deck, zero ONNX inference) and classify phonetic hazards (`PronunciationHazard`): geminate `っ` (*sokuon*), long vowels (*chōon* `おう`/`えい`/doubled vowels/`ー`), multi-mora pitch contours (`>= 3` voiced morae), tricky morae (`ふ`, `つ`/`す`/`ず`, `ら`-row, devoiced `い`/`う`, assimilated `ん`), and deck-internal minimal pairs (same kana reading with differing pitch accent or single-mora/vowel-length contrast).
    - Compute a deterministic **Phonetic Difficulty Score** for each card and introduce unseen cards in progressive difficulty order (clean multi-mora baseline → single-feature traps → minimal pairs & multi-hazard sentences) rather than raw Anki creation order.
    - Expose hazard tags and difficulty metadata in `kotodama-scoring` for external `crates.io` consumers.
  - **Auto-Promote 1–2 Mora Words to Sentence Shadowing:**
    - When a card's base word has `<= 2` morae (`はい`, `好き`, `どこ`, `ある`) and `Sentence Audio` is available, automatically default its practice mode to **Sentence Shadowing** so learners practice short words inside real prosodic context rather than isolated 2-mora clips.
    - When a `<= 2` mora card has **no** `Sentence Audio` and **no** phoneme hazards, mark it as low-priority/basic and hide it from the default drill queue unless *"Include basic 1–2 mora words"* is enabled in Settings.
  - **Targeted Focus Challenges in Practice (`kotodama-core` & `kotodama-desktop`):**
    - Add a **Practice Focus / Challenge** selector in the Practice view (usable anytime or after daily due reviews are completed) allowing targeted drills on: **Doubled Consonants (`っ`)**, **Long Vowels**, **Pitch Minimal Pairs**, **Tricky Morae** (`ふ`, `つ/す/ず`, `ら`-row, `ん`), or **Weakest Kana** (driven by `KanaStats`), plus subtle hazard badges on active Practice cards.
  - **Personalized FSRS Parameter Optimizer (`kotodama-core` & `kotodama-desktop`):**
    - Add an **"Optimize FSRS Parameters"** section in Settings backed by `fsrs`'s parameter optimizer over the local SQLite review log, unlocked once the user has logged enough reviews (e.g., `>= 400` reviews, with a live progress counter `X / 400`).
    - Run optimization asynchronously, persist custom FSRS weights in SQLite/config, apply them to scheduling/replay, and provide a **"Reset to Default Weights"** option.
  - **Tests & Release (`v1.4.0`):**
    - Add unit tests covering HTML/dialogue sanitization + word-reading verification fallback, `いう`/`ゆう` equivalence, `< 3` detected voiced-mora pitch guard, hazard classification, difficulty-ramp ordering, short-word auto-promotion to Sentence Shadowing, targeted challenge filtering, and FSRS weight optimization persistence/reset.
    - Run `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings && RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps && cargo deny check licenses`, bump workspace versions to `1.4.0`, update `CHANGELOG.md` and `README.md`, tag `v1.4.0`, and push with `--follow-tags`.

- [ ] **Phase 17: Android Companion App & Multi-Device Release (`v2.0.0`)**
  - Add `crates/kotodama-ffi` using **UniFFI** to expose `kotodama-core` (scoring, FSRS, sync-safe SQLite, and LAN sync client) with generated Kotlin bindings (keeping the FFI layer platform-agnostic so community iOS/SwiftUI PRs can reuse it directly).
  - Build the Android companion app (`mobile/android`, Kotlin + Jetpack Compose):
    - Native 16 kHz mono mic capture (`AudioRecord` / `Oboe`) and playback.
    - On-device quantized HuBERT phoneme CTC inference (`model_q4.onnx`) and shape-aware pitch scoring via `kotodama-core`.
    - Local WiFi discovery (`NsdManager` / mDNS), QR-code pairing with Kotodama Desktop, incremental card/audio sync, and offline review-log merging.
    - Practice views (Mora Purity, Pitch Accent, Combined Shadowing) and Dashboard streaks/kana breakdown.
  - Add Android build & unit-test jobs to `.github/workflows/ci.yml` and ship signed release `.apk` artifacts in `.github/workflows/release.yml` alongside desktop builds.
  - Document the `kotodama-ffi` contract and an explicit *"Android is officially maintained; iOS/SwiftUI community PRs are welcome"* note in `README.md` and `CONTRIBUTING.md`.

---

## Completed Milestones Archive (`v0.1.0` – `v1.3.2`)

<details>
<summary>Expand Completed Phases (Phases 1 – 15.5)</summary>

- [x] **Phase 1: Foundation & Centralized Models (`v0.1.0` / `v0.1.1`)** — Initialized Cargo project (`kotodama`), MPL-2.0 `LICENSE`, domain models, warm/playful Iced theme with adaptive OS Light/Dark mode (`System`, `Light`, `Dark`), navigation shell, and dismissible error toasts.
- [x] **Phase 2: Anki Ingestion & Field Mapper (`v0.2.0`)** — Implemented safe `collection.anki2` temp-copy reader (`queue = 2`), audio pre-flight validator, field-mapping UI, GIGO warning banner, and live sample card preview.
- [x] **Phase 3: Audio Pipeline & DSP Engine (`v0.3.0`)** — Implemented `cpal` mic capture, VAD silence trimming/auto-stop, `symphonia`/`rodio` playback (`0.75x`/`1.0x`), YIN $F_0$ extraction, semitone normalization, DTW pitch scoring, and Mic Calibration bar.
- [x] **Phase 4: Mora Scoring, FSRS Bridge & Local DB (`v0.4.0`)** — Implemented SQLite schema for streaks, review logs, kana confusion counts, independent FSRS states, and CSV/JSON export.
- [x] **Phase 5: Practice Views & Ergonomics (`v0.5.0`)** — Built Mora Purity, Pitch Testing (`Canvas` contour overlay), and Combined Shadowing screens with keyboard shortcuts (`Space`, `R`, `T`, `1–4`), Blind mode, and Daily Session Cap.
- [x] **Phase 6: Analytics Dashboard & Export UI (`v0.6.0`)** — Built Dashboard with streak badge, accuracy-over-time line graphs, per-kana top-5 mistake breakdowns, per-card pitch error history, and CSV/JSON export buttons.
- [x] **Phase 7: Persistence, Rollover & UX Flow Fixes (`v0.7.0`)** — Persisted deck configs/cards in SQLite, added incremental Anki sync, converted Setup to a first-launch modal, fixed local calendar date rollover, and added persisted mic gain and VAD noise sliders.
- [x] **Phase 8: Real Japanese Phoneme Mora Scoring (`v0.8.0`)** — Integrated local ONNX Japanese HuBERT phoneme CTC (`ort`) with per-mora GOP posteriors, Japanese allophone tolerances, first-run model download/caching, and strict non-Japanese speech rejection tests.
- [x] **Phase 9: End-to-End Integration Testing & Final Polish (`v0.9.0`)** — Audited recoverable error paths, added full end-to-end integration tests, added Progress Reset and About modal, fixed `collection.media` persistence across restarts, and fixed sentence-audio scoring targets.
- [x] **Phase 10: Cross-Platform CI/CD Packaging & Production Release (`v1.0.0`)** — Configured `.github/workflows/ci.yml` and `release.yml`, Linux `.desktop`/AppStream/icons, Arch `PKGBUILD`, Windows/macOS/Linux installers, and `v1.0.0` release.
- [x] **Phase 11: Codebase Audit, Modularization & DRY Refactor (`v1.0.1`)** — Split `models.rs` and `ui/mod.rs` into domain-scoped submodules, added setup characterization tests, and removed dead code.
- [x] **Phase 12: Shape-Aware & Mora-Aligned Pitch Scoring (`v1.1.0`)** — Added z-score pitch normalization, Sakoe-Chiba DTW with slope ($\Delta F_0$) weighting, and CTC frame-aligned per-mora pitch transition feedback.
- [x] **Phase 13: Cargo Workspace Extraction & Sync-Safe SQLite Schema (`v1.1.4`)** — Split workspace into `crates/kotodama-core` and `crates/kotodama-desktop`, added UUID event logs, LWW tombstones, `audio_sha256` hashing, and deterministic FSRS replay.
- [x] **Phase 14: Desktop Local WiFi Sync Server (`v1.2.0`)** — Implemented embedded LAN HTTP sync host (`/sync/manifest`, `/sync/audio/:sha256`, `/sync/reviews`), mDNS discovery, one-time QR pairing, and Settings UI.
- [x] **Phase 15: Canonical Dictionary G2P, Principled Scoring & Reference Audio Verification (`v1.3.0`)** — Integrated `jpreprocess` canonical G2P/pitch targets, CTC forward log-likelihood ratio GOP, duration ratios for `っ`/long vowels, 2-state `H`/`L` Viterbi pitch decoding, and reference audio verification.
- [x] **Phase 15.5: Extract `kotodama-scoring` (`crates.io`), SBOM & License Compliance (`v1.3.1` / `v1.3.2`)** — Extracted standalone `crates/kotodama-scoring`, configured `deny.toml` and `THIRD_PARTY_NOTICES.md`, batched Anki import transactions with staged progress UI, added dual-target (`Canonical ∪ Reference`) verification, and added Factory Reset & Restart.

</details>
