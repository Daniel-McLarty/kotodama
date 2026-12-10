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
    - Run `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings && RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps && cargo deny check licenses`, bump workspace versions to `1.7.0`, tag `v1.7.0`, and push with `--follow-tags`.TDOCFLAGS="-D warnings" cargo doc --workspace --no-deps && cargo deny check licenses`, bump workspace versions to `1.4.0`, update `CHANGELOG.md` and `README.md`, tag `v1.4.0`, and push with `--follow-tags`.

- [x] **Phase 17: Phonetics Reference Library, Rhythm/Phrase Grading & Learn View (`v1.5.0`)**
  - **Built-In Micro-Lessons & Mora Reference Content (`kotodama-core`):**
    - Author and bundle complete, zero-dependency **Micro-Lesson Guides** (full teaching text, structured rules, and pitch-shape diagram specs) covering:
      1. *Mora Timing & Pitch vs. English Stress*
      2. *The Four Pitch Patterns (Heiban, Atamadaka, Nakadaka, Odaka)*
      3. *Particle Attachment Rules (Heiban vs. Odaka with `が`/`を`/`に`, `の` flattening, accented particles)*
      4. *Vowel Devoicing (Museika in `です`/`ます` and voiceless consonant pairs)*
      5. *Long Vowels (Chōon), Geminates (`っ`), & Assimilated `ん`*
      6. *Verb & i-Adjective Conjugation Pitch Shifts*
    - Author and bundle the complete **Kana & Mora Pronunciation Reference Table** (all basic gojūon, dakuten/handakuten, yōon, `っ`, and `ん` with IPA, articulation mechanics, English-speaker traps, and native speaker allophones/variations such as bilabial `ふ` `[ɸɯ]`, alveolar tap `ら`-row `[ɾ]`, word-medial `が` `[ŋ]`/`[g]`, and devoicing environments), wired to pull matching example audio clips from the user's imported Anki deck.
  - **Mora Timing / Rhythm Grading & Phrase-Scoped Pitch Coaching (`kotodama-scoring`):**
    - Use existing HuBERT CTC frame alignments to compute relative **mora duration ratios** and flag rushed long vowels (*chōon* `< 1.5x` average mora duration) and clipped geminates (`っ`).
    - Evaluate sentence pitch locally per `jpreprocess` accentual phrase (*bunsetsu*) so natural sentence downdrift does not penalize later phrases, and detect RMS loudness spikes on high morae (*"Keep volume steady—change pitch, not loudness"*).
    - Generate concise, plain-language **pattern coaching cues** tied to the active pitch/rhythm rule.
  - **Learn / Reference Sidebar View & Reusable Pitch-Diagram Widget (`kotodama-desktop`):**
    - Add a **Learn** view in the sidebar housing the full built-in Phonetics Micro-Lessons and interactive **Mora Pronunciation Chart** (tapping any mora opens its IPA, articulation/variation notes, and playable deck audio examples).
    - Build the reusable Iced **Kana Pitch-Shape Widget** (drawing high/low overlines and drop bars directly above kana) for use in both the Learn guides and Phase 18's Perception drills.
  - **Tests & Release (`v1.5.0`):**
    - Add unit tests covering micro-lesson and mora-chart data completeness, BYOR audio example matching per mora/rule, mora duration-ratio grading, phrase-scoped pitch evaluation, and RMS loudness-spike detection.
    - Run `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings && RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps && cargo deny check licenses`, bump workspace versions to `1.7.0`, tag `v1.7.0`, and push with `--follow-tags`.TDOCFLAGS="-D warnings" cargo doc --workspace --no-deps && cargo deny check licenses`, bump workspace versions to `1.5.0`, update `CHANGELOG.md`, tag `v1.5.0`, and push with `--follow-tags`.

- [x] **Phase 18: Adaptive Lesson Planner, BYOR Corpus Engine & Dojo Overhaul (`v1.6.0`)**
  - **Reframe Anki as BYOR Corpus & Replace Card-SRS (`kotodama-core`):**
    - Replace per-card FSRS scheduling and "X cards/day" goals with a sync-safe **Learner Skill Profile** in SQLite tracking rolling mastery across:
      - **Pitch Perception** (`Atamadaka`, `Nakadaka`, `Flat (Heiban/Odaka)` on isolated words, `Heiban vs. Odaka` with particles, and `っ`/long-vowel contrast).
      - **Pitch Production** (per pitch pattern, distinguishing standard vs. heavy-initial *Heiban*).
      - **Mora Purity & Rhythm** (per kana, phonetic hazard, duration accuracy, and loudness-vs-pitch control).
      - **Sentence Length Ceiling** (current comfortable mora length, dynamically scaled by rolling accuracy).
    - Index imported Anki decks as a **BYOR (Bring Your Own Recordings)** media corpus by pitch pattern, mora count, hazards, particle context, and sentence length—selecting fresh, varied exemplars (HVPT) instead of repeating cards on SRS intervals, and removing FSRS queue/optimizer logic from active practice.
  - **Adaptive Daily Lesson Planner: Teach → Guided Example → Graded Drill (`kotodama-core`):**
    - Implement a deterministic **Daily Lesson Generator** that builds a structured multi-block lesson (~5–10 minutes) separating **ungraded teaching/warmup** from **graded assessment**:
      1. **Teaching Intro Block (Ungraded):** Pairs the relevant Phase 17 micro-lesson with 2–3 playable BYOR deck recordings matching today's target skill.
      2. **Gated Ear-First Perception Block:** Starts learners with Kotu-style multiple-choice pitch-shape perception drills (collapsing *Heiban* + *Odaka* on isolated words and separating them on particle phrases) and unlocks Production at `>= 85%` mastery (with an optional **Placement / Test-Out Check**).
      3. **Ungraded Warmup + Blocked Production Drills:** Offers an ungraded calibration take before graded blocked sets (5–8 varied words sharing the same pitch pattern or rhythm hazard) targeting weakest skills.
      4. **Ceiling-Bounded Sentence Shadowing:** Introduces sentences strictly at or just above the learner's current **Sentence Length Ceiling** (`<= 8` morae first, expanding only as accuracy stabilizes).
    - Track the **Daily Streak** by completed Daily Lessons rather than card count.
  - **Lesson-First Practice UI, Kotu-Style Perception Bank & Skill Dashboard (`kotodama-desktop`):**
    - Replace the card-queue Practice view with **Today's Lesson** (block progress, clear **Teaching / Ungraded Warmup** vs. **Graded** state badges, Kotu-style `1`–`4` pitch-shape choice bank in Perception Mode, and **Automatic A/B Playback** `Native → 300ms → Your Take` on failed production takes).
    - Update the **Dashboard** with **Skill Mastery Bars** (Ear Perception, Pitch Patterns, Mora Rhythm/Hazards, Current Sentence Ceiling) and **Daily Lesson Streak**, and clean stale FSRS/card-count copy out of Settings and About.
  - **Full Documentation, Spec & Agent Boundary Overhaul:**
    - Rewrite `README.md`, `SPEC.md`, `AGENTS.md`, and `CHANGELOG.md` to reflect the BYOR corpus architecture, Learner Skill Profile, Teach-Before-Grade Daily Lesson Planner, and removal of FSRS card-queue scheduling (updating Phase 19's mobile sync spec accordingly).
  - **Tests & Release (`v1.6.0`):**
    - Add unit tests covering Skill Profile persistence/updates, perception-gated progression, isolated-word vs. particle-phrase multiple-choice distractor rules, adaptive Daily Lesson generation, sentence-length ceiling scaling, and BYOR exemplar variety.
    - Run `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings && RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps && cargo deny check licenses`, bump workspace versions to `1.7.0`, tag `v1.7.0`, and push with `--follow-tags`.TDOCFLAGS="-D warnings" cargo doc --workspace --no-deps && cargo deny check licenses`, bump workspace versions to `1.6.0`, tag `v1.6.0`, and push with `--follow-tags`.

- [x] **Phase 19: Studs-Out Teaching, State-Machine & UX Renovation (`v1.7.0`)**
  - **Delete Legacy Card-SRS UI & Rewrite Practice as a Strict State Machine (`kotodama-desktop` & `kotodama-core`):**
    - Completely delete the legacy FSRS card-queue panel (`Mora Purity | Pitch Accent | Combined Shadowing` mode switcher, `All Due`, `Extra Study (All Active Cards)`, `1–4` FSRS rating overrides), the `"All Due Cards Caught Up"` screen, and `Per-Card Pitch Accent Error History` from the UI and active state (keeping SQLite migrations backwards-compatible).
    - Refactor active Practice into a strict Rust `enum LessonStep` (`Teaching`, `ListeningQuiz`, `SpeakingWarmup`, `SpeakingDrill`, `LessonComplete`) so mic capture, VAD timers, and `R` recording shortcuts are compile-time impossible outside Speaking steps.
  - **Fix the Pedagogy & Lesson Generator (`kotodama-core`):**
    - **Teaching Steps That Actually Teach:** Render the word's **pitch-shape diagram directly over the kana**, show its **exact pattern name** (e.g., *Atamadaka · Drops after mora 1*), and display a **plain-English listening tip** explaining what to listen for. Default to clean **3–4 mora words** (never 2-mora words as the default intro).
    - **True Contrasting Listening Quizzes:** Mix **contrasting pitch patterns** (*Atamadaka*, *Nakadaka*, *Flat*) across **3–4 mora words** in every Listening block so the user genuinely discriminates by ear—never 5 identical answers in a row.
    - **Visible 3-Stage Learning Path:** Display a clear, plain-English progression bar on Practice and Dashboard (**1. Pitch Listening** → **2. Word Pronunciation** → **3. Sentence Shadowing**) explaining what the user is working on now and what unlocks the next stage (with an optional Placement Check).
    - **Real Lesson Complete Screen & Focused Practice:** Build a dedicated **Lesson Complete** summary (accuracy by pattern/mora, updated Learning Path progress, next actions) and clean on-demand **Focused Practice** drills (*Pitch Listening*, *Mora Rhythm*, *Sentence Shadowing*, *Weakest Kana*).
  - **Complete User-Facing Copy Rewrite (`kotodama-desktop`, `kotodama-core`, `README.md`, Desktop Metadata):**
    - Rewrite `README.md`, `assets/kotodama.desktop`, `assets/io.github.daniel_mclarty.kotodama.metainfo.xml`, and every user-facing UI string, toast, and coaching cue following the new `AGENTS.md` Copy Rules (zero `"BYOR"`, `"HVPT"`, `"Ear-First Gate"`, `"Teaching Intro"`, `"Perception Drill"`, `"Ceiling-Bounded"`, `"FSRS"`, or `"VAD speech threshold"` jargon; proper singular/plural grammar everywhere).
  - **Tests & Release (`v1.7.0`):**
    - Add unit tests verifying: (1) Teaching steps include pattern name, pitch shape, and 3–4 mora defaults, (2) Listening blocks contain mixed contrasting patterns, (3) mic/VAD cannot trigger outside Speaking steps, and (4) finishing a lesson enters `LessonComplete` with zero FSRS fallback.
    - Run `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings && RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps && cargo deny check licenses`, bump workspace versions to `1.7.0`, tag `v1.7.0`, and push with `--follow-tags`.

- [ ] **Phase 20: Android Mobile Client via UniFFI (`v2.0.0`)**
  - Add `crates/kotodama-ffi` using **UniFFI** to expose `kotodama-core` (scoring, Learner Skill Profile, BYOR corpus, sync-safe SQLite, and LAN sync client) with generated Kotlin bindings (keeping the FFI layer platform-agnostic so community iOS/SwiftUI PRs can reuse it directly).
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
