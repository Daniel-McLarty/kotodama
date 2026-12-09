# Application Specification: Kotodama

## 1. Overview & Vibe
**Kotodama** is a local-first, gamified Japanese pronunciation trainer built in Rust with **Iced**. It uses the user's existing Anki decks (specifically cards in the `Learned` / `Review` state) as ground-truth audio and text, then schedules pronunciation drills using an independent **FSRS** database.

- **Aesthetic:** Warm, playful, and approachable with **adaptive cross-platform Light & Dark mode** (soft cream/warm-slate Light palette and warm charcoal/espresso Dark palette—avoiding harsh pure black/white—paired with coral/amber/sage accents, rounded cards, encouraging micro-copy, and clear visual feedback). Defaults to the OS color-scheme preference (`System`) with live OS change tracking, a quick top-bar toggle, and a `System` / `Light` / `Dark` selector persisted in local settings.
- **Garbage-In, Garbage-Out Warning:** Prominently warn users during deck setup that pronunciation grading is only as good as their deck's native audio. Flag suspicious audio (missing files, `< 200ms` clips, clipped audio).

## 2. Core Features

### A. Anki Integration, Field Mapping & Smart Curriculum
- **Non-Blocking Batched Sync:** Read local `collection.anki2` (copied to a temp file first to prevent DB locks) and/or `AnkiConnect` (`localhost:8765`), filtering for graduated/learned cards (`queue = 2`). Wrap DB upserts in a single SQLite transaction, hash raw audio bytes in parallel (`audio_sha256`), and stream staged progress (`ImportProgress`) to the UI.
- **Field Mapper UI:** Let the user select a deck and map its note fields to Target Word / Expression, Kana Reading, Example Sentence (optional), Word Audio (`[sound:...]`), and Sentence Audio (`[sound:...]`), with a live sample card preview and "Play Test Audio" button.
- **Non-Destructive Card Exclusion:** Allow users to exclude individual cards or restore auto-excluded cards per deck (persisted locally in SQLite) without modifying the underlying Anki deck.
- **Dual-Target Reference Verification (`Canonical G2P ∪ Reference Audio`):**
  - Sanitize speaker prefixes (`A:`, `B:`) and parenthetical annotations (`(なに・なん)`) before `jpreprocess` G2P, and evaluate multi-turn dialogue prompts against both the full text and individual turns.
  - Run lazy/background verification cached by `audio_sha256`. Only auto-exclude cards for **hard defects** (missing/corrupt file, `< 200ms`, clipping, `< 50%` phoneme overlap with canonical reading, or severe pitch error `> 60%` on `Word Audio` with `>= 3` voiced morae). Never auto-exclude on sentence-level intonation or `< 3` voiced-mora words.
  - When a card passes, accept realizations matching **either** `jpreprocess` canonical targets or the native speaker's aligned reference contour so learners are never penalized for valid G2P-vs-speaker variations.
- **Phonetic Hazard Tagging & Difficulty Ordering (Phase 16+):**
  - Classify each card's canonical mora/phoneme sequence on import (`っ` geminates, long vowels, `>= 3` mora pitch contours, tricky morae like `ふ`/`つ`/`す`/`ず`/`ら`-row/`ん`, and deck-internal minimal pairs) and introduce unseen cards in progressive phonetic difficulty order rather than Anki creation order.
  - Auto-promote `<= 2` mora words with `Sentence Audio` to **Sentence Shadowing**, and hide unmarked `<= 2` mora words without sentence audio unless *"Include basic 1–2 mora words"* is enabled in Settings.

### B. Practice Modes & Ergonomics
1. **Mora Purity Testing:** Evaluates per-mora GOP posteriors and duration ratios (`っ` closure and long-vowel length).
2. **Word & Sentence Pitch Testing:** Compares the user's z-score normalized fundamental frequency ($F_0$ in semitones) against reference and canonical `H`/`L` targets using Sakoe-Chiba DTW and 2-state Viterbi decoding, displaying an overlaid pitch contour graph in an Iced `Canvas`.
3. **Combined Shadowing:** Plays the reference audio with a visual countdown, records the user, and scores both mora clarity and pitch contour together.
4. **Targeted Focus Challenges (Phase 16+):** Practice view selector allowing focused drills (anytime or after daily due reviews) on **Doubled Consonants (`っ`)**, **Long Vowels**, **Pitch Minimal Pairs**, **Tricky Morae**, or **Weakest Kana**.
5. **Quality-of-Life Controls:**
   - **Keyboard-First Flow:** `Space` (play reference), `R` (start/stop recording), `T` (play your take), `1–4` (manual FSRS override).
   - **Auto-Stop Recording:** VAD automatic stop after configurable trailing silence, plus persisted input gain and noise-floor sliders.
   - **Slow-Motion Reference (`0.75x` / `1.0x`):** WSOLA pitch-preserving playback slowdown.
   - **Blind / Audio-Only Mode & Daily Session Cap:** Hide text until after speaking; configurable daily card/minute goal with local calendar-date rollover.
6. **Japanese Allophone & Devoicing Rules (`crates/kotodama-scoring/src/mora.rs`):**
   - Accept both oral `[g]` and nasal `[ŋ]` for the `が`-row, devoiced `い`/`う` in voiceless contexts (`です`, `ます`, `好き`), assimilated nasals (`[m]`, `[n]`, `[ŋ]`, `[ɴ]`) for syllabic `ん`, and treat `じ`/`ぢ` and `ず`/`づ` as equivalent.

### C. Analytics, Streaks, Maintenance & Export
- **Daily Streaks & Accuracy Graphs:** Track consecutive days practiced, daily goal progress, and mora clarity / pitch error trends over time.
- **Per-Kana & Pitch Breakdown:** Exact accuracy % and top-5 most common mistakes per kana, plus per-card pitch error history.
- **Export & Resets:** Export session history, kana confusion matrix, and pitch logs to **CSV** and **JSON**. Provide both **"Reset Progress"** (clears streaks/FSRS history while keeping deck config) and **"Factory Reset & Restart"** (wipes all databases/settings/tokens, optionally wipes cached ML models/dictionary, and relaunches into fresh first-run onboarding).

### D. Independent FSRS Scheduling & Optimizer
- Use the `fsrs` crate with a dedicated local SQLite database so pronunciation reviews never alter Anki intervals.
- Map combined numeric scores to FSRS ratings (`Again`, `Hard`, `Good`, `Easy`) with configurable thresholds and manual override buttons.
- Provide an asynchronous **FSRS Parameter Optimizer** in Settings (unlocked once sufficient reviews are logged, with a reset-to-defaults option).

## 3. Workspace Architecture & Sync

### A. Crate Separation
- **`kotodama-scoring` (`crates.io` library):** Pure Rust G2P (`jpreprocess`), DSP (YIN $F_0$, z-score normalization, DTW, WSOLA), ONNX HuBERT phoneme CTC (`ort`), 2-state `H`/`L` Viterbi pitch scoring, and structural phonetic hazard classification. Accepts explicit `cache_dir: &Path` and `&[f32]` PCM slices with zero UI, audio-device, or SQLite dependencies.
- **`kotodama-core`:** UI-independent domain logic (`models`, `anki`, `scoring`, `storage`, `sync`) with zero dependencies on `iced`, `cpal`, `rodio`, or `rfd`.
- **`kotodama-desktop`:** Iced desktop binary, `cpal`/`rodio`/`symphonia`/`opus-decoder` audio I/O, desktop icon/`.desktop` integration, and embedded LAN sync server.
- **Dependency Compliance:** All new dependencies and bundled/downloaded assets must comply with `MPL-2.0` and pass `cargo deny check licenses`.

### B. Conflict-Free Local WiFi Sync (Desktop as Host)
- **Sync-Safe SQLite Schema:** Reviews, mora attempts, and pitch logs carry client-generated UUIDs (`event_id`) and `device_id` in an append-only log; per-card FSRS state is deterministically recomputed from merged review history.
- **Mutable Config & Exclusions:** Deck mappings, settings, and card exclusions store `updated_at_ms` and tombstone flags (`deleted`) for Last-Write-Wins (LWW) merging.
- **Content-Addressed Audio & LAN Sync Server:** Imported clips store `audio_sha256`.
