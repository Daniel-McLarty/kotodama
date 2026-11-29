# Kotodama

**Kotodama** is a local-first, gamified Japanese pronunciation and pitch-accent trainer written in Rust with [Iced](https://iced.rs/). It uses your existing Anki decks—focusing on cards you have already graduated into the **Learned / Review** state—as ground-truth audio and text, then schedules pronunciation drills using an independent **FSRS** database so your reading/recognition Anki intervals are never disturbed.

## Features

- **Anki Learned Deck Integration**
  - Safely reads local `collection.anki2` databases via temporary copies (preventing database locks) or connects via AnkiConnect (`localhost:8765`), persisting the deck's `collection.media` path across restarts.
  - Filters exclusively for graduated/learned cards (`queue = 2`) so you practice words and sentences you already know.
  - Interactive **Field Mapper** for Word/Expression, Kana Reading, optional Example Sentence, optional Sentence Kana / Furigana, Word Audio, and optional Sentence Audio, with live card preview and test audio playback.
  - **Garbage-In, Garbage-Out (GIGO) Audio Validator** that flags missing files, ultra-short clips (`< 200ms`), and clipped audio before practice.
- **Mora Purity Testing**
  - Evaluates individual kana/mora clarity (such as distinguishing つ, す, and ず) using a local ONNX Japanese phoneme CTC model (`air-air/japanese-hubert-base-phoneme-ctc-v4-ONNX`, Apache-2.0, ~63 MB) with Viterbi forced alignment, per-mora Goodness-of-Pronunciation (GOP) posteriors, and Japanese allophone/devoicing rules.
- **Word & Sentence Pitch Contour DTW**
  - Extracts fundamental frequency ($F_0$), normalizes to semitones relative to each speaker's median, and compares your contour against the native reference using Dynamic Time Warping (DTW) overlaid on an Iced `Canvas` graph.
- **Combined Shadowing**
  - Plays the reference sentence with a visual countdown, records your take with optional Voice Activity Detection (VAD) auto-stop after ~1 second of trailing silence, and supports pitch-preserving `0.75x` / `1.0x` playback and **Blind / Audio-Only Mode**.
- **Independent FSRS Scheduling**
  - Dedicated local SQLite database powered by `fsrs`, mapping scores to `Again`, `Hard`, `Good`, and `Easy` ratings with configurable thresholds and manual overrides.
- **Analytics, Streaks & Per-Kana Mistake Breakdown**
  - Tracks daily streaks, configurable daily goals (cards or minutes), accuracy over time, per-card pitch error %, and top-5 confusion matrices per kana (e.g., `つ: 82% correct — 5% す, 4% ず, 3% すう, 6% unknown`).
  - Exports session history, confusion matrices, and pitch error logs to **CSV** and **JSON**.

## Current Status (`v0.9.0`)

Phase 9 (End-to-End Integration Testing & Final Polish) is complete:
- **Dashboard-First Navigation & About Modal**: Launches directly on **Dashboard** followed by **Practice** and **Settings**, with a clickable version link (`v0.9.0 · About`) at the bottom of the sidebar displaying version, creator, MPL-2.0 license, GitHub Releases link, local data paths, and model/library attributions.
- **Full-Sentence Mora Scoring & Reliable Media Paths**: **Target Clip → Sentence Audio** now extracts and scores every mora across the full sentence (via mapped Sentence Kana, inline furigana, or kana substitution) in **Mora Purity** and **Combined Shadowing**, and persists/recovers `collection.media` cleanly across restarts for both local collections and AnkiConnect decks.
- **Verified Progress Reset & Canvas Caching**: **Settings → Reset Progress** provides a `RESET`-verified modal to clear FSRS schedules, review history, kana stats, and streaks without removing connected decks; `Canvas` graphs in Practice, Dashboard, and Settings cache geometry across redraws in Light and Dark themes.
- **End-to-End & Error-Path Hardening (`v0.9.0`)**: Integration tests verify full SQLite deck import -> restart persistence -> incremental Anki sync -> word/sentence scoring -> FSRS scheduling -> midnight rollover -> CSV/JSON export -> progress reset, plus panic-free recovery on missing files, altered Anki schemas, offline model checks, and unplugged audio devices.
- **Local Japanese Phoneme CTC-GOP Scoring & Persistence**: Uses `ort` (`2.0.0-rc.15`) and `air-air/japanese-hubert-base-phoneme-ctc-v4-ONNX` (`src/scoring/mora.rs`, `src/scoring/model_manager.rs`), `cpal`/`rodio`/`symphonia` audio capture & pitch-preserving playback, $F_0$ pitch DTW (`src/audio/dsp.rs`), and SQLite + FSRS scheduling (`src/storage/db.rs`, `src/scoring/fsrs_bridge.rs`).

The next milestone is **Phase 10 (`v1.0.0`)**: cross-platform CI/CD packaging and release automation.

## Connecting & Syncing an Anki Deck

1. On first launch (when no deck is configured yet), Kotodama opens the **Connect Your Anki Deck** onboarding modal automatically. You can reopen it later from **Settings → Manage / Re-import Deck**.
2. Choose either **Local collection.anki2** or **AnkiConnect (localhost:8765)**.
   - For local collections, browse to your Anki profile's `collection.anki2` (Kotodama automatically infers the sibling `collection.media` folder and reads from an isolated temporary copy so Anki is never locked).
   - For AnkiConnect, verify Anki is running with AnkiConnect installed and click **Connect to AnkiConnect**.
3. Pick your target deck from the **Deck** dropdown (subdecks are included automatically, and only graduated `queue = 2` cards are loaded).
4. Verify or adjust the **Note Field Mapping** dropdowns while watching the **Live Sample Card Preview** update in real time, and click **Play Test Audio** to confirm reference playback.
5. Click **Validate Audio & Save Deck** to run GIGO pre-flight checks across all learned cards and persist your deck, mappings, and cards in local SQLite.
6. Optionally click **Exclude Card** in the card preview or **Auto-Exclude Invalid Audio Cards** in the GIGO banner to filter problematic cards out of active practice queues (you can inspect or restore excluded cards anytime in Settings).
7. As you graduate more cards in Anki, open **Settings** and click **Sync / Update Deck from Anki** (or enable **Auto-check Anki for newly learned cards on launch**) to merge new cards while preserving all existing FSRS intervals and exclusions.

## Keyboard Shortcuts (Practice Tab)

| Shortcut | Action |
| :--- | :--- |
| `Space` | Play reference audio (and start shadowing countdown in Combined Shadowing when auto-record is on) |
| `R` | Start / stop microphone recording |
| `T` | Play your recorded take |
| `1` – `4` | Manual FSRS rating override (`1`: Again, `2`: Hard, `3`: Good, `4`: Easy) |
| `Enter` | Accept the automated FSRS rating recommendation |
| `B` | Toggle Blind / Audio-Only Mode |
| `S` | Toggle `0.75x` / `1.0x` playback speed |
| `Esc` | Stop active recording or cancel shadowing countdown |

## Building & Running

### Prerequisites

- Rust stable toolchain (`rustc` / `cargo`)
- On Linux (Ubuntu/Debian), install audio and windowing development headers:

```bash
sudo apt-get update
sudo apt-get install -y libasound2-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev pkg-config
```

### Build & Run

```bash
cargo run
```

### Verification Checks

```bash
cargo test
cargo clippy --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps
```

## License

Kotodama is licensed under the **Mozilla Public License 2.0 (MPL-2.0)**. See [LICENSE](LICENSE) for full details.
