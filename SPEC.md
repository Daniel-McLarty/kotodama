# Application Specification: Kotodama

## 1. Overview & Vibe
**Kotodama** is a local-first Japanese pronunciation and pitch-accent trainer built in Rust with **Iced**. It uses the native audio from a learner's existing Anki decks (graduated `Learned` / `Review` cards only) as a local recording library, then generates adaptive daily lessons—teaching pitch patterns by ear first, then guiding word pronunciation and sentence shadowing—without touching Anki's review schedule.

- **Aesthetic & Tone:** Warm, calm, and approachable with adaptive Light & Dark themes (`System`, `Light`, `Dark`). Every user-facing label, coaching tip, and error message should read like a patient human teacher—plain English, zero engineering jargon.
- **Audio Quality Warning:** Warn users during deck setup that grading depends on their deck's audio quality, and automatically flag missing, ultra-short (`< 200ms`), or clipped files.

## 2. Core Features

### A. Anki Deck Import & Audio Verification
- **Non-Blocking Batched Sync:** Read local `collection.anki2` (via isolated temp copy) or `AnkiConnect` (`localhost:8765`), importing graduated cards (`queue = 2`) in a single SQLite transaction with parallel `audio_sha256` hashing and staged progress updates.
- **Field Mapper & Non-Destructive Exclusion:** Map Word, Kana, optional Sentence, Word Audio, and optional Sentence Audio with live preview and test playback. Users can exclude or restore individual cards locally without modifying Anki.
- **Dual-Target Verification (`Canonical G2P ∪ Reference Audio`):** Sanitize speaker prefixes (`A:`, `B:`) and parentheticals before `jpreprocess` G2P. Auto-exclude only for hard defects (missing/corrupt/clipped audio, `< 50%` phoneme overlap, or severe pitch mismatch on `>= 3` voiced-mora word clips), cached by `audio_sha256`.

### B. Learning Path & Adaptive Daily Lessons
Kotodama does **not** use flashcard queues or FSRS intervals. It maintains a **Learner Skill Profile** in SQLite (Pitch Listening, Pitch Speaking, Mora Rhythm/Hazards, and Comfortable Sentence Length) and guides the user through a clear 3-stage Learning Path:
1. **Stage 1 — Pitch Listening:** Learn to hear the 4 Tokyo pitch patterns (*Heiban*, *Atamadaka*, *Nakadaka*, *Odaka*) before speaking. Reaching `85%` listening accuracy (or passing an optional Placement Check) unlocks Stage 2.
2. **Stage 2 — Word Pronunciation:** Blocked speaking drills (5–8 different words sharing the same pitch pattern or rhythm hazard like `っ` / long vowels), preceded by an optional ungraded warmup take.
3. **Stage 3 — Sentence Shadowing:** Natural sentences kept strictly at or just above the learner's current comfortable sentence length (`<= 8` morae initially, expanding automatically as accuracy stabilizes).

**Lesson Rules:**
- **Teach Before Grade:** Every new topic opens with an ungraded Teaching step showing the word's **pitch-shape diagram over kana**, its **exact pattern name**, a **plain-English listening tip**, and a playable **3–4 mora** example from the user's deck.
- **Contrasting Listening Quizzes:** Multiple-choice listening drills (`1–4` hotkeys, Kotu-style pitch shapes over kana) MUST mix contrasting patterns across **3–4 mora** words—never 5 identical answers in a row. Collapse *Heiban* and *Odaka* into one *Flat* choice on isolated words; separate them on phrase clips with particles.
- **Hard Mic Isolation:** The microphone and VAD auto-stop are active **only** during Speaking steps—never during Teaching or Listening.
- **Automatic A/B Playback:** On a missed speaking take, optionally play `Native → 300ms pause → Your Take` back-to-back so the ear hears the difference immediately.
- **Focused Practice:** Secondary on-demand drills (*Pitch Listening*, *Mora Rhythm*, *Sentence Shadowing*, *Weakest Kana*) powered by the same adaptive engine.
- **Lesson Complete Summary:** Finishing a lesson displays a dedicated summary (what was practiced, accuracy by pattern/mora, updated Learning Path progress, and next actions).

### C. Learn & Reference View
- **6 Built-In Phonetics Guides:** Mora Timing & Pitch vs. Stress, The Four Pitch Patterns, Particle Rules, Vowel Devoicing, Long Vowels/Geminates/`ん`, and Verb/Adjective Conjugation Shifts—paired with playable deck examples.
- **Interactive Mora Pronunciation Chart:** Full gojūon, dakuten/handakuten, yōon, and special morae (`っ`, `ん`, `ー`) with IPA, articulation notes, native variations, and playable deck examples.

### D. Scoring Engine & Japanese Phonetics Rules (`kotodama-scoring`)
- **Mora Purity & Rhythm:** `jpreprocess` canonical G2P + local ONNX Japanese HuBERT phoneme CTC (`ort`) with LLR-GOP, duration ratios (flagging rushed long vowels `< 1.5x` and clipped `っ`), and Japanese allophone rules (`[g]`/`[ŋ]` for `が`, devoiced `い`/`う`, assimilated `ん`, `じ`/`ぢ` and `ず`/`づ`).
- **Pitch & Loudness:** YIN $F_0$, z-score semitone normalization, Sakoe-Chiba DTW, phrase-scoped (*bunsetsu*) 2-state `H`/`L` Viterbi decoding (preventing natural sentence downdrift penalties), and RMS loudness-spike detection (*"Keep volume steady — change pitch, not loudness"*).

### E. Dashboard, Exports & Local WiFi Sync
- **Dashboard:** Daily Lesson Streak, Learning Path stage & progress, Skill Mastery bars (Listening, Pitch Patterns, Mora Rhythm, Max Sentence Length), accuracy trends, per-kana confusion breakdown, and CSV/JSON export.
- **Resets:** *Reset Progress* (clears streaks, skill profile, and history while keeping deck config) and *Factory Reset & Restart* (clean wipe).
- **Local WiFi Sync:** Embedded HTTP + mDNS host with QR pairing, content-addressed audio (`/sync/audio/:sha256`), and UUID/LWW sync-safe SQLite tables for companion devices.

## 3. Workspace Architecture
- **`kotodama-scoring` (`crates.io`):** Pure Rust G2P, DSP, ONNX HuBERT CTC, pitch Viterbi/DTW, and phonetic hazard classification (zero UI/audio-device/SQLite deps).
- **`kotodama-core`:** Pure Rust Anki ingestion, audio verification, Learn content, Skill Profile, Adaptive Lesson Planner, sync-safe SQLite, and LAN sync protocol.
- **`kotodama-desktop`:** Iced desktop app, `cpal`/`rodio`/`symphonia`/`opus-decoder` audio I/O, and embedded LAN sync host.
- **`kotodama-ffi` (Phase 20):** Thin UniFFI bridge for `mobile/android`.
- **Compliance:** All dependencies and assets must comply with `MPL-2.0` and pass `cargo deny check licenses`.
