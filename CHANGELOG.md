# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [2.0.0] - 2026-12-15

### Added
- **Platform-Agnostic UniFFI Bridge (`crates/kotodama-ffi`):** Added a standalone UniFFI crate (`KotodamaEngine`, flat DTOs, `bindgen-cli` feature gate, and end-to-end tests) exposing the 3-Stage Learning Path, Adaptive Daily Lesson Planner, Focused Practice drills, Placement Check, 6 Micro-Lessons, 106-entry Mora Pronunciation Chart, word + particle audio slicing, on-device HuBERT/G2P/pitch/rhythm scoring, sync-safe SQLite storage, CSV/JSON export, and Local WiFi Sync client with plain-English copy for Kotlin (Android) and Swift (community iOS PRs).
- **Android Companion App (`mobile/android`):** Added the official Kotlin + Jetpack Compose Android app (`minSdk = 26`, `targetSdk = 35`, `arm64-v8a` & `x86_64`) featuring Kotodama's adaptive Light/Dark warm theme (`System`, `Light`, `Dark`), matching adaptive vector launcher icon, native 16 kHz `AudioRecord` capture with configurable gain & silence auto-stop, `AudioTrack` `0.75x`/`1.0x` + automatic `Native → 300ms → Your Take` A/B playback, on-device HuBERT ONNX model download/caching, `NsdManager` + CameraX/ZXing QR WiFi pairing, Lesson-First Practice (`Teaching`, `ListeningQuiz`, `SpeakingWarmup`, `SpeakingDrill`, `LessonComplete` with **Actual Timing** vs. **Aligned to Native** pitch contour toggle), Learn guides & Mora Chart, Dashboard analytics, Settings mic calibration, About modal, and JUnit unit tests.
- **Skill Profile LAN Sync Convergence (`kotodama-core`):** Added optional backwards-compatible `skill_profile` snapshots to `SyncManifest`, `ReviewSyncRequest`, and `ReviewSyncResponse` with deterministic LWW merging, post-manifest corpus indexing on companion devices, and extension-aware SHA-256 cached audio decoding + A/B PCM assembly helpers.
- **Android CI/CD & Documentation:** Added Android FFI, JUnit test, and APK build checks to `.github/workflows/ci.yml`, signed `Kotodama_<version>_android.apk` release packaging with `apksigner` verification to `.github/workflows/release.yml`, and created [CONTRIBUTING.md](CONTRIBUTING.md) alongside updated [README.md](README.md) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## [1.7.1] - 2026-12-15

### Added
- **Word + Particle Phrase Slicing (`kotodama-core`, `kotodama-desktop`):** Automatically matches a target word followed immediately by a Japanese particle (`が`, `を`, `に`, `は`, `も`, `へ`, `で`, `と`, `から`, `まで`, `の`), computes ~150 ms pre-pad and ~250 ms post-pad PCM window bounds from HuBERT CTC mora spans during verification, highlights the target word + particle phrase in Teaching and Listening prompts, and plays only the sliced phrase window (falling back cleanly to the full clip when spans are unavailable).
- **Adaptive Pitch-Contrast Scoring (`kotodama-scoring`, `kotodama-core`):** Added `pitch::compute_pitch_contrast_semitones` to measure semitone pitch prominence across verified reference recordings and store `pitch_contrast_st` alongside word + particle slice bounds in SQLite (additive schema v7 migration). Listening quizzes scale selection from clear high-contrast clips below `65%` accuracy to subtler native prosody at `85%`+.
- **Honest Pitch Contour Timing Toggle & Focused Pitch Accent Drill (`kotodama-desktop`, `kotodama-core`):** Updated the live pitch contour graph to default to **Actual Timing** (unwarped real-time contour and true utterance duration) with an `[ Actual Timing ] | [ Aligned to Native ]` toggle directly above the graph, and added **Pitch Accent** (`FocusedPracticeKind::PitchAccent`) under Focused Practice for immediate multi-pattern speaking drills.
- **Foreground Deck Import & Verification Progress (`kotodama-desktop`):** Shows a live staged progress panel with `X / N` progress inside the Setup workflow during deck import and reference audio verification while locking navigation, closing, and starting lessons until processing completes.

### Changed
- **Equal 4-Pattern Teaching, 20-Item Pitch Pattern Listening & Speaking Unlock Mastery (`kotodama-core`, `kotodama-desktop`):** Updated Pitch Pattern Lesson Guides to loop **8 items** (2 each for *Heiban*, *Atamadaka*, *Nakadaka*, and *Odaka*), updated **Pitch Pattern Listening** quizzes to show all **4 pitch-pattern options** (`Heiban`, `Atamadaka`, `Nakadaka`, `Odaka`), set default quiz length to **20 items**, named mixed-pattern listening drills `"Pitch Pattern Listening"`, and required at least `100` passed listening items at `85%`+ overall accuracy (or passing the optional Placement Check) to unlock Word Pronunciation.

### Fixed
- **`Heiban` vs. `Odaka` Pitch Nucleus Disambiguation (`kotodama-scoring`):** Fixed `g2p` analysis so isolated *Heiban* words whose `jpreprocess` fullcontext tags report `accent_position == mora_count` (such as `車`, `桜`, `魚`) are disambiguated cleanly via particle attachment instead of being misclassified as *Odaka*.

## [1.7.0] - 2026-12-09

### Added
- **Strict `LessonStep` Practice State Machine (`kotodama-desktop`):** Replaced the monolithic `ui/practice.rs` screen with modular views under `ui/practice/` (`lobby.rs`, `lesson.rs`, `speaking.rs`, `contour.rs`, `complete.rs`, `state.rs`) driven by `PracticePhase` and `LessonStep` (`Teaching`, `ListeningQuiz`, `SpeakingWarmup`, `SpeakingDrill`, `LessonComplete`). Microphone capture, auto-stop timers, 3-2-1 countdowns, and `R` / `T` shortcuts are unreachable outside speaking steps.
- **Teaching Guides with Pitch Diagrams (`kotodama-core`, `kotodama-desktop`):** Added `TeachingPromptInfo` with pattern labels, pitch diagrams drawn directly over kana, plain-English listening tips, and a default preference for clear 3–4 mora words.
- **Contrasting Listening Quizzes (`kotodama-core`, `kotodama-desktop`):** Updated `generate_daily_lesson` to interleave contrasting pitch patterns (*Atamadaka*, *Nakadaka*, *Flat*) across 3–4 mora words rather than repeating the same answer consecutively.
- **3-Stage Learning Path, Focused Practice & Lesson Complete (`kotodama-core`, `kotodama-desktop`):** Added a 3-stage Learning Path bar (**1. Pitch Listening** -> **2. Word Pronunciation** -> **3. Sentence Shadowing**) on Practice and Dashboard, an on-demand Focused Practice launcher (*Pitch Listening*, *Mora Rhythm*, *Sentence Shadowing*, *Weakest Kana*), and a dedicated `LessonComplete` summary view with pattern accuracy breakdown and zero FSRS fallback.

### Changed
- **Plain-English Copy Rewrite (`kotodama-scoring`, `kotodama-core`, `kotodama-desktop`, `README.md`, Packaging):** Rewrote coaching cues in `kotodama-scoring/src/coaching.rs`, UI labels, empty states, toasts, `README.md`, `.desktop`/AppStream metadata, and Arch packaging descriptions in calm, plain English with proper singular/plural grammar (`1 day`, `1 lesson`) while preserving `kotodama-scoring`'s public API and SQLite backwards compatibility.
- **Speaking Drill Analytics Without FSRS Mutation (`kotodama-core`):** Added `KotodamaDb::record_speaking_drill_analytics` to log mora attempts and review analytics for speaking drills without modifying legacy FSRS card-queue state.

### Removed
- **Legacy Card-Queue & FSRS UI (`kotodama-desktop`):** Removed the legacy card-queue practice mode switcher, `All Due` / `Extra Study` queues, `1–4` FSRS manual rating buttons, `"All Due Cards Caught Up"` fallback screen, and `Per-Card Pitch Accent Error History` dashboard card from the active UI.

## [1.6.0] - 2026-12-09

### Added
- **Learner Skill Profile & BYOR Corpus Index (`kotodama-core`):** Replaced per-card FSRS scheduling and card-count goals in active practice with a sync-safe `LearnerSkillProfile` (`skill_mastery`, `learner_profile_state`) tracking rolling mastery across Pitch Perception (`Atamadaka`, `Nakadaka`, isolated `Flat (Heiban/Odaka)`, particle `Heiban vs. Odaka`, `っ`/long-vowel contrast), Pitch Production (including standard vs. heavy-initial *Heiban*), Mora Purity & Rhythm (per-kana, phonetic hazards, duration isochrony, loudness-vs-pitch control), and a dynamically scaled **Sentence Length Ceiling** (starting `<= 8` morae). Indexed imported Anki decks as a **BYOR** media corpus (`byor_corpus_index`) for HVPT exemplar variety.
- **Adaptive Daily Lesson Planner (`kotodama-core`):** Added `learn::generate_daily_lesson` and `learn::generate_placement_check` building deterministic Teach → Perceive → Warmup → Produce → Shadowing lessons separating ungraded teaching/warmup from graded drills, with Kotu-style `1`–`4` pitch-shape perception distractors (collapsing *Heiban* + *Odaka* on isolated words and separating them on particle phrases) and an `>= 85%` perception gate (or Placement Test-Out Check) before Production.
- **Lesson-First Practice UI, Kotu-Style Perception Bank & Skill Dashboard (`kotodama-desktop`):** Replaced the card-queue Practice lobby with **Today's Adaptive Lesson** featuring `Teaching · Ungraded` / `Warmup · Ungraded` / `Graded` state badges, Kotu-style `1`–`4` pitch-shape choice cards rendered with `pitch_shape_card`, **Automatic A/B Playback** (`Native → 300ms → Your Take`) on failed production takes, **Skill Mastery Bars** and **Daily Lesson Streak** on the Dashboard, and cleaned FSRS/card-count controls out of Settings and About.

### Changed
- **Documentation & Spec Overhaul:** Updated `README.md`, `SPEC.md`, `AGENTS.md`, and `ROADMAP.md` (including Phase 19's mobile sync spec) to reflect the BYOR corpus architecture, Learner Skill Profile, Teach-Before-Grade Daily Lesson Planner, and removal of FSRS card-queue scheduling.

## [1.5.1] - 2026-12-09

### Fixed
- **CI & Release `--locked` Build Failures:** Regenerated and committed `Cargo.lock` matching workspace version `1.5.1` so `--locked` CI checks and cross-platform Release workflows (Linux `.deb`/`.rpm`/`.AppImage`, Arch `.pkg.tar.zst`, Windows `.msi`/`.exe`/`.zip`, macOS `.dmg`) build cleanly.
- **Documentation & Packaging Version Sync:** Updated [README.md](README.md), [crates/kotodama-scoring/README.md](crates/kotodama-scoring/README.md), and [packaging/arch/PKGBUILD](packaging/arch/PKGBUILD) / [packaging/arch/.SRCINFO](packaging/arch/.SRCINFO) to `1.5.1` and documented the Phase 17 Learn view, interactive Mora Chart, and rhythm/phrase/loudness coaching features.

## [1.5.0] - 2026-12-09

### Added
- **Built-In Phonetics Micro-Lessons & Mora Pronunciation Reference (`kotodama-core`):** Authored and bundled 6 complete, zero-dependency micro-lessons (*Mora Timing & Pitch vs. English Stress*, *The Four Pitch Patterns*, *Particle Attachment Rules*, *Vowel Devoicing*, *Long Vowels, Geminates & Assimilated `ん`*, and *Verb & i-Adjective Conjugation Pitch Shifts*) alongside the complete 106-entry Kana & Mora Pronunciation Reference Table (45 gojūon, 25 dakuten/handakuten, 33 yōon, `っ`, `ん`, `ー`) with IPA, articulation mechanics, English-speaker traps, native allophones/variations, and `find_deck_examples_for_mora` / `find_deck_examples_for_lesson` BYOR deck audio matching.
- **Mora Rhythm Grading, Phrase-Scoped Pitch & Loudness Coaching (`kotodama-scoring`, `kotodama-core`, `kotodama-desktop`):** Added `coaching::evaluate_mora_rhythm` (flagging rushed *chōon* `< 1.5x` average mora duration and clipped `っ` geminates), `coaching::detect_rms_loudness_spikes` (*"Keep volume steady—change pitch, not loudness"*), `coaching::generate_pattern_coaching_cues`, and phrase-scoped (*bunsetsu*) local z-score normalization in `decode_hl_viterbi` so natural sentence downdrift does not penalize later accent phrases.
- **Learn Sidebar View & Reusable Kana Pitch-Shape Widget (`kotodama-desktop`):** Added `NavTab::Learn` housing the 6 Phonetics Micro-Lessons, interactive Mora Pronunciation Chart with playable deck audio examples, and the reusable `KanaPitchShapeCanvas` widget drawing high/low overlines and drop bars directly above kana.

## [1.4.0] - 2026-12-09

### Added
- **Structural Phonetic Hazard Analyzer & Progressive Curriculum (`kotodama-scoring`, `kotodama-core`, `kotodama-desktop`):** Added `hazards::analyze_utterance_hazards`, `PronunciationHazard` (`Sokuon`, `LongVowel`, `MultiMoraPitch`, `TrickyMora`, `MinimalPair`), `PhoneticProfile`, and `detect_minimal_pair_indices` to classify card hazards and compute deterministic difficulty scores on import/sync with zero ONNX inference; unseen cards now introduce in progressive difficulty order (`list_due_card_ids_curriculum`).
- **Targeted Focus Challenges & Card Hazard Badges (`kotodama-core`, `kotodama-desktop`):** Added `PracticeFocus` (`All Due`, `Doubled Consonants (っ)`, `Long Vowels`, `Minimal Pairs`, `Tricky Morae`, `Weakest Kana`) selectors in the Practice Lobby and Session Complete views, along with subtle hazard badges on active Practice cards.
- **Auto-Promotion for 1–2 Mora Words (`kotodama-core`, `kotodama-desktop`):** Automatically defaults `<= 2`-mora base words with `Sentence Audio` to Sentence Shadowing (`PracticeTargetClip::Sentence`), and hides basic `<= 2`-mora cards without sentence audio or phonetic hazards unless *"Include basic 1-2 mora words"* is enabled in Settings.
- **Personalized FSRS Parameter Optimizer (`kotodama-core`, `kotodama-desktop`):** Added async `optimize_fsrs_parameters` over local SQLite `review_logs` (unlocked at `>= 400` logged reviews with a live `X / 400` progress counter), `FsrsScheduler::with_weights`, persisted `fsrs_custom_weights` in `AppSettings`, and **"Optimize FSRS Parameters"** / **"Reset to Default Weights"** controls in Settings.

### Fixed
- **HTML/Dialogue Sanitization, Word Fallback & `いう`/`ゆう` Equivalence (`kotodama-scoring`, `kotodama-core`):** Cleaned HTML markup (`<br>`, `<div>`, `&nbsp;`) and speaker prefixes before splitting multi-turn dialogues in `card_targets`, always included the card's base word reading in sentence verification candidates, added spoken `いう` → `ゆう` (`[y u u]`) allophone equivalence, and skipped automated pitch-mismatch auto-exclusion when detected voiced morae `< 3` (including `0` voiced morae / `···`).

## [1.3.3] - 2026-12-09

### Fixed
- **Kaishi Dialogue Turn & Parenthetical Sanitization (`kotodama-scoring`, `kotodama-core`):** Stripped speaker prefixes (`A:`, `B:`, `Ａ：`, `Ｂ：`) and balanced parenthetical annotations (`(なに・なん)`, `（...）`) before `jpreprocess` G2P so speaker letters are not read as `えい`/`びい`, and evaluated multi-turn `A: ... B: ...` sentence reference audio against both the full text and each individual turn (taking the best match).
- **Short-Utterance YIN & Pitch Auto-Exclusion Guard (`kotodama-scoring`, `kotodama-core`, `kotodama-desktop`):** Tuned short-utterance YIN voicing thresholds (`yin_threshold: 0.18`, `min_voiced_rms: 0.005`, full-frame RMS check) and skipped automated pitch-mismatch auto-exclusion for utterances with `< 3` voiced morae (1–2 mora isolated words or words with devoiced vowels such as `すき`, `そこ`, `いつ`).
- **Wayland Titlebar Icon & Desktop Integration (`kotodama-desktop`):** Configured `PlatformSpecific { application_id: String::from("kotodama"), ..Default::default() }` in `iced::window::Settings` and auto-installed `kotodama.desktop` and `kotodama.png` into `$XDG_DATA_HOME/applications/` and `$XDG_DATA_HOME/icons/hicolor/128x128/apps/` when missing system-wide.

## [1.3.2] - 2026-12-09

### Added
- **Staged Import & Sync Progress Bars (`kotodama-desktop`, `kotodama-core`):** Added `ImportProgress` (`stage_label`, `completed`, `total`) streamed live via `iced::Task::run` to render progress bars and item counters in both the Setup onboarding modal and Settings (`"Sync / Update Deck from Anki"`), alongside a non-blocking `"Verifying audio X / Y"` status pill during background reference verification.
- **Dual-Target Union Realization (`kotodama-scoring`, `kotodama-core`, `kotodama-desktop`):** Added `ReferenceRealization` (`reference_kana`, `mora_units`, `pitch_levels`) persisted per `audio_sha256` in SQLite schema v5 and used by `MoraScorer::score_morae_dual_target` and union pitch scoring so learners match if their take aligns with **either** `jpreprocess` canonical G2P or the verified native reference clip.
- **True Factory Reset & Automatic Restart (`kotodama-core`, `kotodama-desktop`):** Added `"Factory Reset & Restart..."` in Settings with a confirmation modal and `"Also delete downloaded ML models & dictionary"` checkbox; gracefully stops background verification and the embedded LAN sync server, wipes SQLite databases (plus WAL/SHM/journal sidecars), settings, deck configs, pairing tokens, and verification caches (and cached models when checked), relaunches the current executable, and exits cleanly.

### Changed
- **Fast Batched Anki Import & Parallel File Validation (`kotodama-core`):** Wrapped deck import/sync card upserts in a single `rusqlite::Transaction` (`sync_imported_deck_with_audio_cache`), moved `audio_sha256` computation to buffered raw file bytes with metadata fingerprint caching (`audio_file_cache`), parallelized file-level pre-flight validation using `rayon`, and deferred HuBERT ONNX reference verification off the import path to lazy on-load verification plus low-priority background verification.
- **GIGO-Only Reference Verification Gate (`kotodama-core`):** Restricted automatic card exclusion to genuine garbage-in inputs (missing/corrupt/`< 200ms`/clipped audio, `< 50%` LCS phoneme overlap with canonical kana, degenerate unvoiced contours, or `Word Audio` pitch contour contradictions with `> 60%` error), while preserving valid alternative kanji readings (`なに`/`なん`), flat/calm *Heiban* words, and natural `Sentence Audio` intonation.

## [1.3.1] - 2026-12-08

### Added
- **Standalone `kotodama-scoring` Library Crate (`crates/kotodama-scoring/`)**:
  - Extracted pure-Rust Japanese G2P (`jpreprocess` + bundled NAIST-JDIC), DSP (YIN `F0`, semitone/z-score normalization, Sakoe-Chiba DTW, WSOLA, resampling), HuBERT phoneme CTC LLR-GOP scoring (`ort`), and 2-state `H`/`L` Viterbi pitch-accent decoding into a `crates.io`-ready library crate with zero SQLite, Anki, FSRS, UI, or `dirs` dependencies.
  - Added ergonomic `ScorerAssets` (`status`, `from_local_dir`, `download_default` with progress callbacks) and `JapaneseScorer` (`new`, `with_backend`, `score_mora`, `score_pitch`, `score_combined`) entrypoints, crate-level `README.md`, runnable offline `rustdoc` examples, and `MoraJudgement` separation from sync/storage `MoraAttempt`.
- **SBOM, License Compliance & Third-Party Notices (`deny.toml`, `packaging/about/`, `THIRD_PARTY_NOTICES.md`)**:
  - Audited all direct and transitive crates plus ML weights (`air-air/japanese-hubert-base-phoneme-ctc-v4-ONNX`, Apache-2.0), dictionary assets (`jpreprocess` / Open JTalk / NAIST-JDIC, BSD-3-Clause), ONNX Runtime (MIT), and bundled SQLite (Public Domain) for `MPL-2.0` compatibility.
  - Added `deny.toml`, `cargo deny check licenses` CI job, `kotodama-scoring` dependency purity check, `cargo publish --dry-run -p kotodama-scoring` CI verification, and generated `THIRD_PARTY_NOTICES.md` via `cargo-about`.
- **In-App & Package Attribution (`crates/kotodama-desktop/src/ui/modals.rs`, `Cargo.toml`, `packaging/arch/PKGBUILD`, `.github/workflows/release.yml`)**:
  - Updated the Desktop **About** modal and root `README.md` with upstream library, dictionary, and model credits.
  - Bundled `LICENSE` and `THIRD_PARTY_NOTICES.md` into Windows (`.msi`, `.exe`, `.zip`), macOS (`.dmg`), and Linux (`.deb`, `.rpm`, `.AppImage`, Arch `.pkg.tar.zst`) release packages.

### Changed
- **Core Re-Exports & App-Coupled Split (`crates/kotodama-core/src/scoring/{mod.rs, card_targets.rs, practice.rs}`)**:
  - Re-exported `kotodama-scoring` modules and models from `kotodama-core` and moved Anki-card target resolution (`card_targets.rs`) and FSRS score combination (`practice.rs`) out of the pure scoring crate.

## [1.3.0] - 2026-12-08

### Added
- **Pure-Rust Canonical Japanese G2P & Dictionary Pitch (`crates/kotodama-core/src/scoring/g2p.rs`, `models/scoring.rs`)**:
  - Integrated `jpreprocess` (`naist-jdic` feature) to convert kanji, kana, particles (`は` → `わ`, `へ` → `え`, `を` → `お`), conjugations, and full sentences directly into canonical hiragana morae, OpenJTalk phonemes, devoicing flags, accent phrase boundaries, and per-mora canonical `H`/`L` pitch patterns (`CanonicalUtterance`, `CanonicalMora`, `PitchLevel`).
- **Canonical Reference Audio Self-Verification & SHA-256 SQLite Cache (`crates/kotodama-core/src/scoring/verifier.rs`, `storage/db/migrations.rs`, `storage/db/mod.rs`)**:
  - Added `verify_reference_audio_clip` and `verify_deck_reference_audio` to grade Anki word and sentence reference audio against canonical `jpreprocess` mora and Viterbi `H`/`L` pitch targets during deck import and incremental sync (`AudioQualityIssue::CanonicalMoraMismatch` and `AudioQualityIssue::CanonicalPitchMismatch`).
  - Upgraded SQLite schema to version `4` with `reference_audio_verifications` (keyed by `(audio_sha256, canonical_target_key)`) and `excluded_cards.exclusion_reason`, enabling instant cached re-syncs for unchanged audio while automatically re-verifying changed files and respecting manual user restores (`deleted = 1`).
  - Exposed failure reasons and canonical mismatch counts across Desktop Setup and Settings exclusion lists (`render_excluded_entries_list`) and refreshed active exclusions after import/sync (`handlers/setup.rs`).

### Changed
- **Principled CTC LLR-GOP, Duration Ratios & Modular Scorer (`crates/kotodama-core/src/scoring/mora/{mod.rs, kana.rs, ctc.rs}`)**:
  - Split monolithic `scoring/mora.rs` (`3,471` lines) into focused submodules (`mod.rs`, `kana.rs`, `ctc.rs`) and reduced total `scoring/` size from `6,241` to `6,209` lines (even after adding `g2p.rs` and `verifier.rs`).
  - Replaced frame-level thresholding with full CTC forward-algorithm log-likelihood ratio Goodness-of-Pronunciation (`LLR-GOP`) including explicit devoiced-vowel CV paths and utterance explanation normalization.
  - Added self-normalized duration and closure-RMS ratios to accurately separate long vowels and geminate `っ` from short vowels across speaking speeds.
- **2-State (`H`/`L`) Viterbi Pitch-Accent Decoding (`crates/kotodama-core/src/scoring/pitch.rs`, `crates/kotodama-desktop/src/ui/practice.rs`)**:
  - Replaced local adjacent transition rules with a 2-state (`H`/`L`) Viterbi decoder over voiced per-mora median pitch (`decode_hl_viterbi` with monotone contrast guard and phrase-boundary re-rise handling), anchored against canonical `jpreprocess` patterns (`evaluate_canonical_pitch_alignment`, `score_pitch_with_canonical_mora_alignment`).
  - Updated Practice mora pitch feedback chips to display compact canonical and observed `H`/`L` states.

### Removed
- **Superseded Heuristic Mora & Pitch Rules (`crates/kotodama-core/src/scoring/`)**:
  - Removed ad-hoc `reference_mora_phonemes` matching, `analyze_reference_morae`, greedy frame-probability rules, and manual adjacent-delta pitch classification.

## [1.2.0] - 2026-12-08

### Added
- **Pure-Rust LAN Sync Core & Companion Client (`crates/kotodama-core/src/sync/`, `models/sync.rs`, `storage/db/migrations.rs`, `storage/db/sync.rs`)**:
  - Added portable sync DTOs (`PairingQrPayload`, `PairRequest`/`PairResponse`, `SyncedDeckConfig`, `SyncedCardRecord`, `AudioManifestEntry`, `SyncManifest`, `ReviewSyncRequest`/`ReviewSyncResponse`, `PairedDevice`, `LanSyncServerStatus`) and backwards-compatible `AppSettings` fields (`lan_sync_enabled`, `lan_sync_port`, `lan_sync_host_name`).
  - Upgraded SQLite schema to version `3` with the `paired_devices` table (`device_id`, `device_name`, hashed `token_hash`, `paired_at`, `last_synced_at`, `revoked_at`) and added paired-device lifecycle queries, SHA-256 media lookup, manifest export/apply, and deterministic multi-device daily streak recomputation.
  - Implemented `sync::auth` (OS-CSPRNG token generation, SHA-256 token hashing, constant-time comparison, thread-safe single-use TTL `PairingTokenManager`, strict SHA-256 hex & canonical path-traversal guards), `sync::protocol`, and the `ureq`-based `LanSyncClient` ready for Phase 15 FFI/Android reuse.
- **Desktop Embedded HTTP Sync Host & mDNS Discovery (`crates/kotodama-desktop/src/sync/`)**:
  - Added an embedded `axum` HTTP host exposing `POST /sync/pair`, `GET /sync/manifest`, `GET /sync/audio/{sha256}`, and `POST /sync/reviews` with bearer token verification, ephemeral port fallback, `ETag`/immutable caching headers, and graceful shutdown.
  - Added pure-Rust `mdns-sd` advertisement for `_kotodama-sync._tcp.local.` with non-fatal fallback if multicast is unavailable.
- **Local WiFi Sync Settings UI, QR Pairing Modal & Two-Device E2E Tests (`crates/kotodama-desktop/src/ui/lan_sync.rs`, `ui/handlers/sync.rs`, `main.rs`, `ui/tests.rs`)**:
  - Added a **Local WiFi Sync** card in **Settings** with enable/disable toggle, live LAN endpoint and mDNS status, **Pair New Device (QR Code)** modal rendered via `iced::widget::qr_code` in a high-contrast quiet zone with expiry countdown, token regeneration, payload copy, and paired-device revocation.
  - Added end-to-end two-device HTTP sync integration tests (QR pairing, single-use/expiry/revocation auth enforcement, content-addressed audio caching, idempotent review retry, and exact FSRS/`KanaStats` convergence) and Light/Dark UI tests.

### Fixed
- **Ogg/Opus Playback, Large AnkiConnect Decks, Mic Xruns & Setup Wrapping** *(contributed by **mattias** in PR #1, commits `69e21a9` and `eacec36`)*:
  - Added pure-Rust Ogg/Opus audio decoding via `opus-decoder` (`crates/kotodama-core/src/audio/decode.rs`) so `.opus` clips in Anki decks decode and play cleanly alongside `.mp3`, `.ogg`, and `.wav`.
  - Raised `ureq`'s response body limit and lowered the AnkiConnect `cardsInfo` batch size to `100` (`crates/kotodama-core/src/anki/reader.rs`) to prevent response size errors on large decks.
  - Ignored benign `cpal` stream errors (`StreamError::Xrun`, `RealtimeDenied`, `DeviceChanged`) during microphone monitoring (`crates/kotodama-desktop/src/audio/capture.rs`) so live mic calibration no longer aborts on transient audio glitches.
  - Wrapped long audio filenames and quality warnings cleanly in the Setup preview card (`crates/kotodama-desktop/src/ui/setup.rs`) and dropped an unused local-path Opus smoke test (`eacec36`).

## [1.1.4] - 2026-12-06

### Added
- **Cargo Workspace Architecture (`crates/kotodama-core`, `crates/kotodama-desktop`)**:
  - Extracted all UI-independent domain logic (`models`, `anki`, `audio::decode`, `audio::dsp`, `scoring`, `storage`) into `kotodama-core` with zero dependencies on `iced`, `cpal`, `rodio`, or `rfd`.
  - Moved the Iced desktop application and `cpal`/`rodio` audio I/O into `kotodama-desktop` (`[[bin]] name = "kotodama"`), preserving release binary paths and packaging metadata.
- **Sync-Safe SQLite Schema & Audio Content Hashing (`crates/kotodama-core/src/storage/db/`, `crates/kotodama-core/src/anki/validator.rs`)**:
  - Added backwards-compatible SQLite migrations introducing `sync_meta` (persistent client `device_id` UUID v4), `app_settings`, `event_id` + `device_id` on `review_logs` and `mora_attempts` (with `review_event_id` linkage and unique indexes), `updated_at_ms` + `deleted` tombstones on mutable tables, and `audio_sha256` / `sentence_audio_sha256` on `imported_cards`.
  - Added SHA-256 content hashing (`compute_file_sha256`) during audio pre-flight validation so incremental Anki syncs detect updated audio files even when filenames stay the same.
- **Deterministic FSRS Replay & Multi-Device Merge (`crates/kotodama-core/src/scoring/fsrs_bridge.rs`, `crates/kotodama-core/src/storage/db/sync.rs`)**:
  - Extracted shared `FsrsScheduler::apply_rating` and added `replay_card_history`, `replay_all_cards`, `KotodamaDb::rebuild_fsrs_states_from_review_logs`, and `KotodamaDb::rebuild_kana_confusion_counts`.
  - Added idempotent `KotodamaDb::merge_review_events` (deduplicating by `event_id` and replaying affected cards deterministically) and Last-Write-Wins (LWW) tombstone merge helpers for exclusions, field mappings, and settings.

### Changed
- **Storage Modularization & CI/Packaging Workflows**:
  - Split `storage/db.rs` into `storage/db/{mod.rs, migrations.rs, sync.rs}`.
  - Updated `.github/workflows/ci.yml`, `.github/workflows/release.yml`, and `packaging/arch/PKGBUILD` for `--workspace` / `-p kotodama-desktop` builds and added an automated `kotodama-core` dependency purity check in CI.

## [1.1.3] - 2026-12-05

### Fixed
- **Reference-Audio HuBERT CTC Sentence Target Derivation (`src/scoring/mora.rs`, `src/models/scoring.rs`, `src/ui/handlers/practice.rs`, `src/ui/practice.rs`)**:
  - Removed the `word_kana` fallback when practicing `Sentence Audio` on sentences without inline furigana or mapped `Sentence Kana`, replacing `MissingSentenceKana` with `MoraTargetResolution::DeriveFromReferenceAudio`.
  - Added `MoraScorer::derive_reference_mora_target`, `group_ctc_phonemes_into_mora_units`, and `MoraScorer::align_derived_morae` so HuBERT CTC decodes native reference sentence audio (`greedy_ctc_decode` -> `phonemes_to_kana`, falling back directly to CTC phoneme clusters when a cluster lacks a 1:1 kana mapping) to score the full sentence automatically—capturing particles (`は` → `わ`, `へ` → `え`, `を` → `お`), conjugations, and kanji readings with zero text heuristics.
- **Restored Mora-Aligned Pitch Transition Tracking (`src/ui/handlers/practice.rs`, `src/scoring/pitch.rs`, `src/ui/practice.rs`)**:
  - Wired CTC-derived reference and user `MoraTimeSpan` projections into `score_pitch_with_mora_alignment` across both `PitchAccent` and `CombinedShadowing` modes on `Word Audio` and `Sentence Audio` (including unannotated kanji sentences), restoring per-mora pitch transition badges and `Mora-Aligned Pitch Feedback`.

## [1.1.2] - 2026-12-05

### Fixed
- **Pitch Extraction Octave Spikes & Voicing Boundary Glitches (`src/audio/dsp.rs`, `src/scoring/pitch.rs`)**:
  - Rejected isolated 1–2 frame YIN onset, offset, and interior octave jumps (`> 7` semitones) so breathy vowel onsets and subharmonic offsets no longer produce false `"Dropped early"` diagnostics or corrupt pitch contours.
  - Winsorized semitone outliers beyond `±8` semitones from the speaker median before computing z-score standard deviation so tracker glitches do not inflate `Shape DTW`.
- **Skipped-Unvoiced Mora Transitions & Devoicing (`src/scoring/pitch.rs`, `src/scoring/mora.rs`)**:
  - Stopped bridging pitch comparisons across unvoiced (`○`) morae such as `ほ`, `っ`, or devoiced high-vowel morae (`し`, `す`, `く`, `た` after `し`), marking adjacent transitions neutral instead of fabricating false pitch jumps or drop errors.
- **DTW-Aligned Canvas Pitch Overlay & Weighting (`src/audio/dsp.rs`, `src/scoring/pitch.rs`, `src/ui/practice.rs`)**:
  - Rebalanced pitch error weighting to 70% continuous `Shape DTW` and 30% discrete mora transitions (`MORA_TRANSITION_BLEND_WEIGHT = 0.30`).
  - Added DTW path-warped `aligned_user_semitones` (`PitchAnalysis`) and outer shared-silence trimming in `PitchContourProgram` so matching user and reference curves align cleanly on the Pitch Contour Overlay.
- **Simple Particle Substitution & Non-Blocking Sentence Fallback (`src/scoring/mora.rs`, `src/ui/handlers/practice.rs`, `src/ui/practice.rs`)**:
  - Removed fragile kanji/katakana-preceding heuristics and unconditionally accepted `わ` (`[w, a]`) for `は` and `え` (`[e]`) for `へ` (alongside `を` -> `お`) in sentence mode while keeping isolated word drills (`is_sentence = false`, e.g. `はな`) strict.
  - Accepted dominant phoneme realizations observed directly on aligned reference audio (`MoraScorer::analyze_reference_morae`) when available.
  - Removed the blocking `MissingSentenceKana` gate when a card has valid `word_kana` and unannotated kanji in `card.sentence`: `PitchAccent` scores sentence audio normally, and `MoraPurity` / `CombinedShadowing` fall back cleanly to `word_kana` with a non-blocking note.

## [1.1.1] - 2026-12-05

### Fixed
- **Sentence Particle Pronunciation (`は` → `わ`, `へ` → `え`, `を` → `お`) (`src/scoring/mora.rs`, `src/models/scoring.rs`, `src/ui/handlers/practice.rs`)**:
  - Tracked sentence context (`MoraScoreRequest.is_sentence`) across `resolve_card_mora_target`, `MoraScorer::align_morae`, and `build_target_phoneme_plan`.
  - Normalized kanji/katakana-preceded particle `は` → `わ`, `へ` → `え`, and `を` → `お` during sentence target resolution.
  - Allowed `は` to match `[h, a]` or `[w, a]` and `へ` to match `[h, e]` or `[e]` in all-hiragana sentence contexts without logging false mistakes, while keeping isolated word drills (`is_sentence = false`, e.g., `はな`) strict.

## [1.1.0] - 2026-12-05

### Added
- **Shape-Aware Pitch Normalization (`src/audio/dsp.rs`, `src/models/audio.rs`)**: Added `normalize_semitones_zscore` with a configurable minimum semitone standard deviation floor (`DEFAULT_MIN_ZSCORE_STD_SEMITONES = 0.75` st) so calm speakers are graded fairly against expressive voice actors while monotone speech never amplifies pitch-tracker jitter.
- **Sakoe-Chiba Band & Slope-Weighted DTW (`src/audio/dsp.rs`)**: Added a scaled Sakoe-Chiba warping band (`DEFAULT_DTW_BAND_RATIO = 0.20`, 20%) and speaking-rate-invariant normalized-time `ΔF0` slope weighting (`DEFAULT_DTW_SLOPE_WEIGHT = 0.50`) to `dtw_pitch_distance` so swapped or shifted pitch accents cannot warp into passing scores.
- **HuBERT CTC Mora-Span Alignment & Drop Diagnostics (`src/scoring/mora.rs`, `src/scoring/pitch.rs`, `src/models/scoring.rs`)**: Added `MoraScorer::align_morae`, `MoraTimeSpan`, `MoraPitchAnalysis`, `PitchTransition`, and `AccentDropDiagnosis` (`MatchedUnaccented`, `MatchedDrop`, `DroppedEarly`, `DroppedLate`, `MissedDrop`, `UnexpectedDrop`, `TransitionMismatch`) projecting CTC forced-alignment mora/vowel-nucleus spans onto `F0` contours via `dsp::f0_frame_center_ms`.
- **Practice UI Mora-Aligned Pitch Feedback (`src/ui/practice.rs`, `src/ui/handlers/practice.rs`)**: Added a **Mora Transitions** metric pill, color-coded accent drop timing summary banner, and per-mora transition badges showing exact early/late pitch drops in **Pitch Accent** and **Combined Shadowing** modes (falling back gracefully offline when the local phoneme model is absent).
- **Shape-Aware & Mora-Aligned Pitch Tests**: Added synthetic and fixture-based unit tests covering calm-vs-expressive expressiveness invariance, monotone noise-floor safety, swapped accent penalties (`H-L` vs. `L-H`, `H-L-L` vs. `L-H-L`/`L-H-H`), Sakoe-Chiba band enforcement, early/late/missed/unexpected drop diagnosis, unvoiced `っ` handling, and Practice panel rendering.

### Changed
- **DTW Metric Labels (`src/ui/practice.rs`, `src/ui/dashboard.rs`)**: Updated Practice and Dashboard DTW labels from raw semitone units (`st`) to shape-normalized `Shape DTW` / `DTW` values and blended shape DTW error with mora-transition error (`60% / 40%`) when CTC alignment is available.

## [1.0.1] - 2026-12-04

### Added
- **Setup View Characterization Tests (`src/ui/setup.rs`)**: Added 7 unit tests covering default state, workspace restoration, deck source building, collection media inference, sample note field collection, preview audio issues, and view rendering before refactoring.

### Changed
- **Domain-Scoped `models/` Architecture (`src/models/`)**: Split `src/models.rs` into cohesive submodules (`src/models/{mod,anki,audio,scoring,storage,ui}.rs`), derived `Copy` on `VadConfig`, changed `DecodedAudio::to_mono()` to `Cow<'_, [f32]>`, removed unread `MoraScoreRequest.reference_audio`, and added shared helpers (`DailyStreak::goal_progress_label`, `DailyStreak::goal_progress_label_with_minutes`, `DailyStreak::goal_progress_ratio_with_minutes`, `PlaybackSpeed::toggled`, `RecordedTake::playable_audio`, `DeckWorkspaceConfig::active_card_count`, `AppErrorToast::new`, `format_card_display_label`).
- **Modularized UI Architecture (`src/ui/`)**: Decomposed `src/ui/mod.rs` into a thin application coordinator plus `src/ui/{state,messages,modals,settings,tests}.rs` and domain-scoped `ControlFlow` message handlers under `src/ui/handlers/{mod,audio,dashboard,practice,settings,setup}.rs`, introduced `PracticeViewContext` and `PracticeEvaluationInput`, eliminated all UI `#[allow(clippy::...)]` attributes, cached Dashboard's static example preview with `OnceLock`, and eliminated repeated per-frame view clones across `setup.rs`, `dashboard.rs`, `practice.rs`, and `theme.rs`.
- **Scoring, Audio, Storage & Anki Cleanups**: Removed all `#[allow(dead_code)]` annotations across `src/`, gated test-only helpers behind `#[cfg(test)]`, tightened internal item visibility, converted `dtw_pitch_distance` (`src/audio/dsp.rs`) to `O(M)` two-row DP buffers, removed per-chunk `gained_scratch` copies in `src/audio/capture.rs`, skipped `time_stretch_preserve_pitch` for `PlaybackSpeed::Normal` (`src/audio/playback.rs`), optimized `KotodamaDb::latest_pitch_errors_by_card` and `list_all_kana_stats` (`src/storage/db.rs`), shared storage parent-directory creation and JSON saving helpers, and removed intermediate `serde_json::Value` clones in `src/anki/reader.rs`.

## [1.0.0] - 2026-11-29

### Added
- **App Icon & Cross-Platform Asset Pipeline**: Designed vector master icon (`assets/icon.svg`) in Kotodama's warm cream/coral/sage/amber palette, rendered multi-resolution PNGs (`16x16` through `512x512` in `assets/icons/`), Windows `assets/icon.ico`, and macOS `assets/icon.icns`.
- **Desktop Integration & Runtime Window Icon**: Embedded the `128x128` PNG window icon via `iced::window::icon` (`src/main.rs`) with Linux `application_id = "kotodama"`, added `build.rs` (`winresource`) and `windows_subsystem = "windows"` for Windows icon/version resources and console-free release binaries, and created `assets/kotodama.desktop` plus `assets/io.github.daniel_mclarty.kotodama.metainfo.xml`.
- **Arch Linux Packaging**: Added `packaging/arch/PKGBUILD` and `.SRCINFO` configured with `alsa-lib` and `libxkbcommon` dependencies and `!lto` compatibility for bundled SQLite.
- **Cross-Platform CI & Automated Release Pipeline**: Expanded `.github/workflows/ci.yml` to test, lint (`clippy`), and build docs across Linux (`ubuntu-latest`), macOS (`macos-15`), and Windows (`windows-latest`), and added `.github/workflows/release.yml` to build and publish Linux (`.deb`, `.rpm`, `.AppImage`, Arch `.pkg.tar.zst` in `archlinux:base-devel`), Windows (`.msi`, NSIS `.exe`, portable `.zip`), macOS Apple Silicon (`aarch64-apple-darwin`, macOS 14+) `.dmg`, `SHA256SUMS.txt`, and changelog-derived GitHub Release notes.

### Changed
- **Optimized Release Profile & Packager Metadata**: Added `[profile.release]` (`opt-level = 3`, `lto = "thin"`, `codegen-units = 1`, `strip = "symbols"`), `[package.metadata.packager]`, and `[package.metadata.generate-rpm]` in `Cargo.toml`.
- **Finalized `README.md` for `v1.0.0`**: Documented cross-platform downloads and installation (Windows, macOS, `.deb`, `.rpm`, `.AppImage`, Arch `pacman`/`makepkg`), `SHA256SUMS.txt` checksum verification, first-run onboarding, Anki sync, mic/VAD calibration, keyboard shortcuts, and source builds.

### Fixed
- **Windows Path Separator Test Portability**: Updated `ui::tests::setup_source_mode_infers_media_dir_and_updates_live_preview` (`src/ui/mod.rs`) to compare inferred `collection.media` paths with platform-agnostic `PathBuf` joins.

## [0.9.0] - 2026-11-29

### Added
- **Verified Progress Reset**: Added `KotodamaDb::reset_all_progress` (`src/storage/db.rs`), a **Reset Progress** card in **Settings**, and an interactive confirmation modal (`Type RESET to confirm`) in `src/ui/mod.rs` that clears FSRS scheduling, review logs, pitch error history, per-kana stats/confusions, and daily streaks while keeping connected decks, field mappings, card exclusions, and preferences intact.
- **About / Info Modal**: Made the sidebar footer version label clickable (`v0.9.0 · About`) to open an About modal showing the app title (`言霊 Kotodama`), version badge, creator (`Daniel McLarty`), license (`Mozilla Public License 2.0 (MPL-2.0)`), clickable/copyable GitHub Releases URL (`https://github.com/Daniel-McLarty/kotodama/releases`), local-first privacy & data paths, and open-source/ONNX model attributions.
- **Sentence Kana / Furigana Field Mapping & Extraction**: Added `FieldMapping.sentence_kana_field`, `AnkiCard.sentence_kana` with SQLite schema migration (`imported_cards.sentence_kana`), automatic field suggestion and furigana extraction (`<ruby>/<rt>`, `漢字[かな]`, `漢字（かな）`, `漢字(かな)`) in `src/anki/reader.rs`, and `mora::resolve_card_mora_target` / `MoraTargetResolution` (`src/scoring/mora.rs`) supporting full-sentence kana segmentation including dialogue elongations and loanword digraphs.
- **End-to-End Integration & Error-Path Tests (`src/main.rs`)**: Added `e2e_import_restart_sync_score_fsrs_rollover_and_export` (real `collection.anki2` + `collection.media/` WAVs, first-run Dashboard boot, import, GIGO validation, restart persistence, incremental sync, word & full-sentence scoring, FSRS review commits, +1/+3 day rollover, UTF-8 CSV/JSON export, and progress reset) and `e2e_error_paths_never_panic_on_missing_files_bad_schemas_offline_or_unplugged_audio`.

### Changed
- **Dashboard-First Startup Navigation**: Reordered `NavTab::ALL` (`src/models.rs`) to `[Dashboard, Practice, Settings]` and defaulted `KotodamaApp` startup to **Dashboard**.
- **Canvas Caching & UI Polish**: Added `iced::widget::canvas::Cache` state (`PitchCanvasState`, `TrendCanvasState`, `MicMeterCanvasState`) and >240-point waveform decimation / batched dot paths across `src/ui/practice.rs`, `src/ui/dashboard.rs`, and `src/ui/mod.rs`, wrapped overflowing mora chips across lines, unified danger/link/progress-bar styling in `src/ui/theme.rs`, and refined empty-state micro-copy.

### Fixed
- **Persisted `collection.media` Path Across Restarts**: Added `media_dir: Option<PathBuf>` to `DeckSource::AnkiConnect` with backwards-compatible serde defaults and auto-recovery in `handle_practice_start_session` / `launch_sync_active_deck` (`src/ui/mod.rs`), preventing false `Verify your collection.media path` errors when practicing previously imported decks.
- **Full-Sentence Mora Scoring**: Updated `PracticeState` (`src/ui/practice.rs`), `evaluate_practice_take`, and `finalize_practice_recording` (`src/ui/mod.rs`) so switching **Target Clip** to **Sentence Audio** in **Mora Purity** and **Combined Shadowing** scores and displays every mora of the full sentence rather than falling back to the isolated base word (and warns cleanly if sentence kana is unavailable).
- **Audio & ONNX Error-Path Hardening**: Guarded missing ONNX output tensors in `src/scoring/model_manager.rs`, stale/unplugged audio output sinks in `src/audio/playback.rs`, extreme FFT/DTW buffer bounds in `src/audio/dsp.rs`, and zero-sample-rate capture requests in `src/audio/capture.rs`.

## [0.8.0] - 2026-11-29

### Added
- Local ONNX Runtime (`ort` `2.0.0-rc.15`) Japanese phoneme CTC scoring (`PhonemeCtcMoraScorer`, `PhonemeCtcBackend`, and `OrtPhonemeCtcBackend`) using `air-air/japanese-hubert-base-phoneme-ctc-v4-ONNX` (`Apache-2.0`, ~63 MB 4-bit quantized HuBERT OpenJTalk phoneme CTC model).
- Phoneme model manager (`src/scoring/model_manager.rs`) with atomic `.part` streaming downloads from Hugging Face, progress tracking (`ModelDownloadHandle`, `PhonemeModelDownloadProgress`), cancellation, local cache validation (`inspect_cached_model`), and offline error detection (`is_offline_ureq_error`).
- Anti-aliased Hann-windowed sinc 16 kHz mono resampler (`dsp::resample_mono`) and 150 ms edge silence padding (`dsp::pad_silence`) in `src/audio/dsp.rs`, plus `storage::default_models_dir` in `src/storage/mod.rs`.
- Centralized Phase 8 domain models (`PhonemeModelSpec`, `PhonemeModelDownloadProgress`, `PhonemeModelStatus`, `CtcLogitsMatrix`, and `MoraEvaluation.recognized_phonemes`) in `src/models.rs`.
- First-run model download/caching progress bar, offline warning banners/toasts with Retry/Cancel controls, **Japanese Phoneme Model (Local ONNX)** Settings card, and `"Heard phonemes"` breakdown in Practice (`src/ui/mod.rs`, `src/ui/practice.rs`).
- Strict regression tests in `src/scoring/mora.rs` verifying accurate Japanese words pass (`100%`), single-mora substitutions populate the confusion matrix (`くす` vs `くつ`), allophone/devoicing rules are honored, and mismatched English (`"something else"` vs `にほんご`) or wrong Japanese speech (`ありがとう` vs `にほんご`) fails at `0%`.

### Changed
- Replaced `HeuristicAcousticMoraScorer` with `PhonemeCtcMoraScorer` using allophone-aware CTC Viterbi forced alignment, per-mora Goodness-of-Pronunciation (GOP) posteriors, competing-phoneme reverse kana mapping, and utterance-level mismatch rejection.
- Updated `evaluate_practice_take` (`src/ui/mod.rs`) to require the local phoneme scorer for Mora Purity and Combined Shadowing while allowing Pitch Accent mode to work offline without the phoneme model.

### Removed
- Removed `HeuristicAcousticMoraScorer` and envelope/ZCR mora classification heuristics from `src/scoring/mora.rs`.

## [0.7.0] - 2026-11-29

### Added
- Full SQLite persistence (`src/storage/db.rs`) for active deck configurations (`deck_configs`), per-deck field mappings (`deck_field_mappings`), imported learned cards (`imported_cards`), audio pre-flight reports, and card exclusions (`excluded_cards`), including seamless migration from legacy `deck_config.json` on startup.
- Incremental Anki sync (`KotodamaDb::sync_imported_deck` and `DeckSyncReport`) triggered via **"Sync / Update Deck from Anki"** or optional **"Auto-check Anki for newly learned cards on launch"** in Settings, merging newly graduated (`queue = 2`) cards and updated audio while preserving FSRS states, review history, kana stats, and excluded cards.
- First-run **Onboarding Modal** (`render_setup_modal` in `src/ui/mod.rs`, `modal_backdrop_style` and `modal_dialog_style` in `src/ui/theme.rs`) shown automatically on launch when no deck is configured and reopenable via **"Manage / Re-import Deck"** in Settings or **"Open Deck Setup"** in Practice.
- **Microphone Gain / Sensitivity** slider (`0.25x` – `3.0x` with dB readout and `Reset 1.0x` action) persisted in `AppSettings.mic_input_gain` and applied in `src/audio/capture.rs` prior to live metering, VAD silence detection, recording, pitch extraction, and mora scoring, alongside a clearer **VAD Noise-Floor Threshold** slider.
- Local calendar-date rollover helpers (`DailyStreak::refresh_for_date`, `KotodamaDb::reconcile_daily_streak_for_date`, `KotodamaDb::load_dashboard_snapshot_for_date`, `FsrsScheduler::record_review_with_streak_minutes_on_date`, and periodic `CalendarDateCheckTick`) resetting daily goal counters at local midnight and breaking the streak to `0` after a missed calendar day.

### Changed
- Removed `NavTab::Setup` from the primary navigation sidebar (`NavTab::ALL` is now `Practice`, `Dashboard`, `Settings`) and defaulted startup to the `Practice` screen.
- Updated `KotodamaApp::boot`, Dashboard trend filtering (`src/ui/dashboard.rs`), and FSRS review commits (`src/scoring/fsrs_bridge.rs`) to use `chrono::Local` calendar dates consistently.

### Removed
- Removed the debug `"Preview Recoverable Error Toast"` button (`Message::TriggerSampleError`) from Settings while preserving error toast rendering and dismissal unit tests.

## [0.6.0] - 2026-11-27

### Added
- Complete Analytics **Dashboard** UI (`src/ui/dashboard.rs`) with a prominent daily streak badge, 4 live KPI cards (Current Streak, Today's Progress, Mora Clarity, Avg Pitch Error), semantic daily goal completion progress bar, and manual **Refresh** action.
- Dual Iced `Canvas` line/area trend charts (`TrendChartProgram`) visualizing daily **Mora Clarity %** and **Pitch Accent Error %** over `7 Days`, `30 Days`, and `All Time` windows.
- Interactive **Per-Kana Pronunciation Clarity** explorer supporting katakana/hiragana/mistake search filtering, sorting (`Lowest Accuracy`, `Most Practiced`, `Kana Order`), top-5 substitution badges, and expandable phonetic/allophone realization panels.
- Interactive **Per-Card Pitch Accent Error History** explorer ordered by highest recent error percentage, with search filtering, trend delta badges, per-card mini `Canvas` pitch trend charts, and recent review DTW logs.
- Centralized Phase 6 domain models in `src/models.rs` (`DashboardTimeRange`, `KanaSortOrder`, `CardPitchSummary`, `DashboardSnapshot`), SQLite dashboard snapshot queries in `src/storage/db.rs` (`load_dashboard_snapshot`, `list_card_pitch_summaries`), and adaptive progress-bar/row button styles in `src/ui/theme.rs`.

### Changed
- Wired `KotodamaApp` (`src/ui/mod.rs`) to hydrate `DashboardState` from SQLite on boot and refresh analytics automatically when switching to the Dashboard tab or clicking Refresh, while keeping daily goal and streak views synchronized across tabs.

## [0.5.0] - 2026-11-26

### Added
- Complete interactive **Practice** screen (`src/ui/practice.rs`) supporting Lobby, Loading, Active Card, and Session Summary phases with FSRS due-queue ordering, `Again` card once-per-session re-queuing, and **Extra Study** mode.
- Three dedicated pronunciation drill views:
  - **Mora Purity** with interactive per-mora chips, click-to-inspect Japanese allophone/devoicing guidance (`mora_equivalence_rule`), and post-take clarity/confusion chip results.
  - **Pitch Accent** with `PitchContourProgram` Iced `Canvas` rendering overlaid normalized reference (`sage`) and user (`coral`) `F0` semitone contours split cleanly across unvoiced gaps, plus pitch error %, accuracy %, and DTW semitone metrics.
  - **Combined Shadowing** with a `3 · 2 · 1` visual countdown (`ShadowingCountdownState`), automatic recording after reference playback, and simultaneous 50/50 mora + pitch scoring.
- Keyboard-first Practice controls (`Space` play reference, `R` start/stop recording, `T` play your take, `1`–`4` manual FSRS rating override, `Enter` accept recommended rating, `B` Blind Mode, `S` `0.75x`/`1.0x` playback speed, `Esc` stop/cancel) with physical-key fallback when a Japanese IME is active.
- Blind / Audio-Only Mode card masking with automatic text reveal after recording finishes, live session elapsed timer, daily card/minute cap enforcement with **Continue Extra Practice** override, and Settings minute-goal presets (`5`, `10`, `15 min`).
- Centralized Phase 5 models in `src/models.rs` (`PracticeTargetClip`, `ReferenceContourPreview`, `PracticeEvaluationResult`, `ShadowingCountdownState`, `PracticeSessionSummary`, `PracticeShortcutAction`, `MoraChipTone`, `PracticeDeckStatus`, `PracticeMicViewState`), adaptive practice button styles in `src/ui/theme.rs`, and `FsrsScheduler::record_review_with_streak_minutes` in `src/scoring/fsrs_bridge.rs`.

### Changed
- Wired `KotodamaApp` (`src/ui/mod.rs`) to orchestrate background reference audio decoding/`F0` extraction, live Practice `cpal` recording, WSOLA `0.75x`/`1.0x` playback, background mora/pitch scoring, and atomic SQLite/FSRS persistence.

## [0.4.0] - 2026-11-26

### Added
- Official `fsrs` (`7.0.0`) and `csv` (`1.4.0`) crate dependencies for independent spaced-repetition scheduling and UTF-8 tabular exports.
- Local SQLite persistence (`src/storage/db.rs` with `KotodamaDb` and `default_database_path` in `src/storage/mod.rs`) storing `daily_streak`, `fsrs_card_states`, `review_logs`, `mora_attempts`, and `kana_confusion_counts` with atomic review transactions and due-card queue ordering.
- Pluggable mora clarity engine (`src/scoring/mora.rs`) defining the `MoraScorer` trait, pure-Rust `HeuristicAcousticMoraScorer`, katakana-to-hiragana normalization, yōon mora segmentation, top-5 mistake aggregation, and Japanese allophone/devoicing rules (が-row `[g]`/`[ŋ]`, high-vowel devoicing when voiceless consonants hold the full mora beat, assimilated `ん` nasals, and `じ`/`ぢ` + `ず`/`づ` equivalence).
- Pitch scoring helper (`src/scoring/pitch.rs`) and FSRS scheduling bridge (`src/scoring/fsrs_bridge.rs`) combining mora and pitch metrics across practice modes, mapping scores via configurable `ScoreThresholds` presets (`Lenient`, `Balanced`, `Strict`), and supporting manual `1`–`4` rating overrides.
- UTF-8 CSV and JSON exporters (`src/storage/export.rs`) generating `kotodama_review_history.csv`, `kotodama_kana_confusion.csv`, `kotodama_pitch_errors.csv`, and full `ExportBundle` JSON snapshots.
- Centralized Phase 4 domain models in `src/models.rs` (`PhoneticRealization`, `MoraEquivalenceRule`, `MoraScoreRequest`, `MoraEvaluation`, `CombinedScoreBreakdown`, `ReviewLogEntry`, `PitchErrorLogEntry`, `DailyAccuracyPoint`, `FsrsSchedulingOutcome`, `ExportBundle`, `CsvExportReport`) plus `FsrsCardState::stability_fast` and DB serialization helpers.

### Changed
- Wired `KotodamaApp::boot` to initialize the local SQLite database and restore persisted `DailyStreak` progress safely.
- Upgraded the Settings **FSRS Score Thresholds** card with interactive `Lenient`, `Balanced`, and `Strict` preset pills.
- Wired Dashboard **Export CSV** and **Export JSON** buttons to native folder/file pickers (`rfd`) backed by `src/storage/export.rs` with live status feedback and recoverable error toasts.

## [0.3.0] - 2026-11-26

### Added
- Cross-platform `cpal` microphone capture and live monitoring (`src/audio/capture.rs`) with input device enumeration (`list_input_devices`), non-blocking `MicMonitorHandle`, `RecordingSession`, and safe stream error propagation.
- Frame-RMS Voice Activity Detection (VAD) silence trimming (`trim_silence_vad`) and automatic trailing-silence stop tracking (`VadAutoStopTracker`) with configurable sensitivity, trailing silence duration, and max-duration caps.
- Pure-Rust WSOLA time-stretching (`time_stretch_preserve_pitch` and `play_decoded_audio` / `play_audio_file_at_speed` in `src/audio/playback.rs`) for pitch-preserving `0.75x` slow-motion reference and test-take playback.
- Pure-Rust pitch analysis engine (`src/audio/dsp.rs`) implementing YIN `F0` extraction (`extract_f0_contour`), 3-point voiced median smoothing, semitone median normalization (`normalize_to_semitones`), path-normalized DTW alignment (`dtw_pitch_distance`), pitch error % scoring, and synthetic sine-wave / noise / cross-register / tempo / WSOLA verification tests.
- Interactive **Microphone & VAD Calibration** card in Settings (`src/ui/mod.rs`) featuring an input device selector, device refresh, Iced `Canvas` live level meter (`MicMeterProgram`) with coral VAD threshold indicator, mic test monitor, test recording & playback controls, VAD sensitivity slider (`slider_style` in `src/ui/theme.rs`), and trailing silence presets (`600ms`, `1000ms`, `1500ms`).
- Centralized Phase 3 domain types in `src/models.rs` (`InputDeviceInfo`, `VadConfig`, `MicLevelSnapshot`, `PitchExtractionConfig`, `CaptureStopReason`, `RecordedTake`, and `DecodedAudio::to_mono`) plus backwards-compatible `AppSettings` fields (`preferred_input_device`, `vad_rms_threshold`).

### Changed
- Wired Setup **Play Test Audio** to honor the active `0.75x` / `1.0x` `PlaybackSpeed` setting.
- Automatically stops active microphone monitoring or test recording when navigating away from Settings.

## [0.2.1] - 2026-11-26

### Added
- Per-deck card exclusions (`excluded_card_ids` and `excluded_card_labels` in `DeckWorkspaceConfig`) persisted locally in `deck_config.json`, with backwards-compatible migration from `0.2.0` configs.
- **Exclude Card** / **Restore Card** buttons in the Setup live card preview, **Auto-Exclude Invalid Audio Cards**, **View Excluded**, and **Restore Excluded** controls in the Setup GIGO banner, and an **Excluded Cards** management section in Settings.
- Active practice queue filtering (`active_practice_cards`) and subtle excluded-card count badges in Setup, Practice, and Settings.

### Fixed
- Kept `rodio`'s `MixerDeviceSink` alive inside a persistent background playback worker thread with `.log_on_drop(false)` in `src/audio/playback.rs`, eliminating premature sink drops and stderr log spam on repeated test audio clicks.

## [0.2.0] - 2026-11-26

### Added
- Safe temporary-copy SQLite reader (`src/anki/reader.rs`) supporting both classic (`col.decks`/`col.models`) and modern (`decks`/`notetypes`/`fields` with `unicase` collation and WAL sidecars) Anki collections, strictly filtering graduated cards (`queue = 2`) and deduplicating multi-template notes.
- AnkiConnect (`http://127.0.0.1:8765`) client for listing decks, discovering media directories, and fetching learned (`queue = 2`) cards.
- Symphonia-based multi-format audio decoder and Rodio playback helper (`src/audio/playback.rs`) for previewing `.mp3`, `.ogg`, `.wav`, `.flac`, and `.m4a` clips.
- Garbage-In, Garbage-Out (GIGO) audio pre-flight validator (`src/anki/validator.rs`) flagging missing media files, clips shorter than 200 ms, digital clipping, and decode failures, with aggregated `DeckAudioReport` summaries.
- Persistent deck workspace configuration (`deck_config.json`) in `src/storage/mod.rs` storing the active deck and per-deck field mappings.
- Interactive Setup UI (`src/ui/setup.rs`) and adaptive `text_input`/`pick_list` theme styles (`src/ui/theme.rs`) featuring native file/folder pickers (`rfd`), deck selector, 5-field mapping dropdowns with smart defaults, live sample card preview, test audio playback, and non-fatal error toasts.

### Changed
- Centralized domain models in `src/models.rs` extended with `AnkiDeckSummary`, `AnkiNoteType`, `AnkiRawNote`, `AnkiCollectionSummary`, `DeckAudioReport`, `DeckWorkspaceConfig`, `DecodedAudio`, and `AudioQualityIssue::summary`.
- Practice view status badge now displays the count of imported learned cards when a deck is connected.

## [0.1.1] - 2026-11-26

### Added
- `ThemePreference` (`System`, `Light`, `Dark`, defaulting to `System`) and `ResolvedTheme` enums in `src/models.rs`, persisted in `AppSettings`.
- Local JSON settings persistence (`default_settings_path`, `load_settings`, `save_settings`) in `src/storage/mod.rs` using platform-standard config directories.
- Adaptive warm Light and warm Dark palettes (`ThemeTokens`, `LIGHT_TOKENS`, `DARK_TOKENS`) in `src/ui/theme.rs` with warm charcoal/espresso surfaces and soft cream text in Dark mode.
- Cross-platform OS color-scheme detection and live theme change subscription (`iced::system::theme` and `iced::system::theme_changes`), a quick theme toggle in the top navigation bar, and a `System` / `Light` / `Dark` selector in Settings.

### Changed
- Updated all UI views (`setup.rs`, `practice.rs`, `dashboard.rs`, `mod.rs`) to resolve colors dynamically from the active Light or Dark `ThemeTokens`.
- Updated `SPEC.md`, `README.md`, and `ROADMAP.md` to document adaptive cross-platform theming and `v0.1.1`.

## [0.1.0] - 2026-11-26

### Added
- Centralized domain structs and enums in `src/models.rs` (`NavTab`, `DeckConfig`, `DeckSource`, `FieldMapping`, `AudioQualityIssue`, `AnkiCard`, `PracticeMode`, `PitchAnalysis`, `MoraAttempt`, `KanaMistakeEntry`, `KanaStats`, `FsrsRating`, `ScoreThresholds`, `FsrsCardState`, `DailyGoal`, `DailyStreak`, `PlaybackSpeed`, `AppSettings`, `ErrorSeverity`, `AppErrorToast`) with validation logic and unit tests.
- Warm, playful Iced `0.14` color palette and widget styles in `src/ui/theme.rs` (cream canvas, warm-slate typography, coral/amber/sage accents).
- Desktop navigation shell in `src/ui/mod.rs` with Setup, Practice, Dashboard, and Settings views (`src/ui/setup.rs`, `src/ui/practice.rs`, `src/ui/dashboard.rs`), GIGO audio quality notice, keyboard shortcut legend, and interactive settings controls.
- Non-fatal, dismissible toast overlay (`AppErrorToast`) for surfacing recoverable errors and warnings cleanly inside Iced's `update` loop.
- Iced desktop application entry point in `src/main.rs`.

## [0.0.0] - 2026-11-26

### Added
- Initial project specification (`SPEC.md`), engineering rules (`AGENTS.md`), and build roadmap (`ROADMAP.md`).
- User-facing `README.md` with project overview, core features, planned keyboard shortcuts, and build instructions.
- `CHANGELOG.md` following Keep a Changelog 1.1.0.
- `.gitignore` configured for Rust/Cargo, local SQLite databases, temporary Anki collection copies, environment files, and OS/editor artifacts.
- GitHub Actions CI workflow (`.github/workflows/ci.yml`) running `cargo test`, `cargo clippy --all-targets -- -D warnings`, and `cargo doc --no-deps`.
- `MPL-2.0` `LICENSE` and SPDX license header in `src/main.rs`.
