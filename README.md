# Kotodama (`v1.6.0`)

**Kotodama** is a local-first, gamified Japanese pronunciation and pitch-accent trainer written in Rust with [Iced](https://iced.rs/). It treats your existing Anki decks—focusing strictly on cards you have already graduated into the **Learned / Review** state—as a **BYOR (Bring Your Own Recordings)** media corpus, then builds adaptive **Teach → Perceive → Produce** daily lessons tracked by a **Learner Skill Profile** so your Anki intervals are never disturbed.

## Features

- **Anki Learned Deck Integration**
  - Reads local `collection.anki2` databases safely via isolated temporary copies (never locking Anki) or connects over **AnkiConnect** (`http://127.0.0.1:8765`), persisting the `collection.media` path across restarts.
  - Filters strictly for graduated/learned cards (`queue = 2`) so you only practice words and sentences you already know.
  - Interactive **Field Mapper** for Target Word / Expression, Kana Reading, optional Example Sentence, optional Sentence Kana / Furigana, Word Audio, and optional Sentence Audio, with live card preview and test playback.
  - **Garbage-In, Garbage-Out (GIGO) & Canonical Audio Verifier** that flags missing files, ultra-short clips (`< 200ms`), and clipped audio, and verifies reference clips against canonical `jpreprocess` readings and `H`/`L` pitch-accent patterns during import/sync (caching results by SHA-256 in SQLite and automatically auto-excluding mismatched cards with visible failure reasons you can override anytime).
- **Mora Purity Testing (Pure-Rust `jpreprocess` G2P + Local ONNX Phoneme CTC LLR-GOP)**
  - Uses `jpreprocess` + NAIST-JDIC dictionary analysis to convert raw kanji, kana, particles, and full sentences into canonical morae, OpenJTalk phonemes, and dictionary `H`/`L` pitch targets automatically—even when an Anki card has no sentence furigana field.
  - Evaluates individual kana/mora clarity (such as distinguishing つ/す/ず and speed-invariant duration/closure ratios for long vowels and geminate `っ`) using a local ONNX Japanese phoneme CTC model (`air-air/japanese-hubert-base-phoneme-ctc-v4-ONNX`, Apache-2.0, ~63 MB) with Viterbi forced alignment, full CTC forward-algorithm log-likelihood ratio GOP (`LLR-GOP`), and Japanese allophone/devoicing rules (`[g]`/`[ŋ]` for が-row, devoiced い/う in voiceless contexts and です/ます, assimilated ん, and じ/ぢ + ず/づ equivalence).
  - Supports both isolated words and full sentences when practicing **Sentence Audio**.
- **Word & Sentence Shape-Aware Pitch, Phrase-Scoped *Bunsetsu* Decoding & Rhythm Coaching**
  - Extracts fundamental frequency ($F_0$), normalizes speaker range with z-score semitone normalization (floored to prevent monotone noise amplification), and compares contours against native audio using a Sakoe-Chiba banded, slope-weighted Dynamic Time Warping (DTW) overlaid on an Iced `Canvas` graph.
  - Projects HuBERT CTC forced-alignment mora spans onto the $F_0$ curve and runs a phrase-scoped (*bunsetsu*) 2-state (`H`/`L`) Viterbi pass so natural sentence downdrift does not penalize later phrases, while detecting rushed long vowels (*chōon* `< 1.5x` average mora duration), clipped geminates (`っ`), and RMS loudness spikes on high morae (*"Keep volume steady—change pitch, not loudness"*).
- **Learn View: Built-In Phonetics Micro-Lessons & Interactive Mora Chart**
  - Dedicated **Learn** sidebar view housing 6 zero-dependency phonetics micro-lessons (*Mora Timing vs. English Stress*, *The Four Pitch Patterns*, *Particle Attachment*, *Vowel Devoicing*, *Long Vowels, Geminates & `ん`*, and *Verb & i-Adjective Conjugation Pitch Shifts*) with reusable **Kana Pitch-Shape** diagrams.
  - Interactive 106-entry **Mora Pronunciation Chart** (Gojūon, Dakuten/Handakuten, Yōon, and Special Morae `っ`/`ん`/`ー`) showing IPA, articulation mechanics, English-speaker traps, native allophones/variations (`ふ` `[ɸɯ]`, `ら`-row `[ɾ]`, word-medial `が` `[ŋ]`/`[g]`), and playable audio examples pulled directly from your imported Anki deck.
- **Combined Shadowing & Smart Curriculum**
  - Plays the reference clip with a `3 · 2 · 1` countdown, records your take with optional Voice Activity Detection (VAD) auto-stop after trailing silence, and includes pitch-preserving `0.75x` / `1.0x` playback and **Blind / Audio-Only Mode**.
  - Scans imported cards with zero-inference G2P hazard analysis (`っ` geminates, long vowels, tricky morae, and deck-internal minimal pairs) to introduce unseen cards in progressive difficulty order, auto-promote `<= 2`-mora words to **Sentence Shadowing**, and power **Targeted Focus Challenges** (`Doubled Consonants`, `Long Vowels`, `Minimal Pairs`, `Tricky Morae`, `Weakest Kana`).
- **Adaptive Daily Lesson Planner & BYOR Corpus Engine**
  - Indexes imported Anki decks as a **BYOR (Bring Your Own Recordings)** media corpus by pitch pattern, mora count, phonetic hazards, particle context, and sentence length—selecting fresh, varied exemplars (HVPT) instead of repeating cards on SRS intervals.
  - Builds a deterministic ~5–10 minute **Today's Adaptive Lesson** separating **Teaching · Ungraded** / **Warmup · Ungraded** from **Graded** drills: micro-lesson intro + native BYOR clips, Kotu-style `1`–`4` **Ear-First Perception** drills (collapsing *Heiban* + *Odaka* on isolated words and separating them on particle phrases; `>= 85%` or Placement Test-Out unlocks Production), ungraded calibration warmup + blocked production, and **Ceiling-Bounded Sentence Shadowing** (`<= 8` morae initially, scaled dynamically by rolling accuracy).
  - Automatically plays **A/B Comparison** (`Native → 300ms → Your Take`) on failed graded production takes.
  - Adaptive cross-platform Light & Dark theme (`System`, `Light`, `Dark`) with warm cream/charcoal surfaces and coral/amber/sage accents.
- **Learner Skill Profile, Analytics Dashboard & Exports**
  - Tracks **Daily Lesson Streaks**, **Skill Mastery Bars** (Ear Perception, Pitch Patterns, Mora Rhythm & Hazards, Current Sentence Ceiling), accuracy-over-time trend charts, per-card pitch error history, and top-5 confusion matrices per kana (e.g., `つ: 82% correct — 5% す, 4% ず, 3% すう, 6% unknown`).
  - Exports review history, kana confusion matrices, and pitch error logs to **CSV** and **JSON**.
- **Local WiFi Companion Sync (LAN Host)**
  - Optional embedded HTTP + mDNS (`_kotodama-sync._tcp.local.`) sync host in **Settings → Local WiFi Sync** with single-use QR code pairing, per-device bearer tokens with instant revocation, content-addressed audio serving (`/sync/audio/:sha256`), and idempotent review/skill log merging.

## Download & Install

Prebuilt packages and installers for Windows, macOS, and Linux are published on the [GitHub Releases](https://github.com/Daniel-McLarty/kotodama/releases) page.

### Windows (`x86_64`)

- **Installer (Recommended):** Download either the `.msi` (WiX) or `.exe` (NSIS) installer and run it to install Kotodama with Start Menu integration.
- **Portable Archive:** Download `kotodama-<version>-x86_64-pc-windows-msvc.zip`, extract it anywhere, and launch `kotodama.exe`.

### macOS (Apple Silicon, macOS 14+)

- Download `Kotodama_<version>_aarch64.dmg` for **Apple Silicon (M1/M2/M3/M4)**.
- Open the `.dmg` and drag **Kotodama** into **Applications**.
- *Note for Intel Macs (`x86_64-apple-darwin`):* Upstream ONNX Runtime (`ort-sys` 2.0.0-rc.15) no longer ships prebuilt Intel macOS binaries. Intel Mac users can build from source by supplying a locally compiled ONNX Runtime via `ORT_LIB_PATH=/path/to/onnxruntime`.
- *Note for unsigned community builds:* On first launch, macOS Gatekeeper may ask you to confirm opening an unnotarized app. Control-click **Kotodama.app → Open**, or run:
  ```bash
  xattr -cr /Applications/Kotodama.app
  ```

### Linux

- **Debian / Ubuntu (`.deb`):**
  ```bash
  sudo apt install ./kotodama_*.deb
  ```
- **Fedora / RHEL / openSUSE (`.rpm`):**
  ```bash
  sudo dnf install ./kotodama-*.rpm
  ```
- **Universal AppImage (`.AppImage`):**
  ```bash
  chmod +x Kotodama-*.AppImage
  ./Kotodama-*.AppImage
  ```
- **Arch Linux (prebuilt `.pkg.tar.zst` or `makepkg`):**
  - Install the release package directly:
    ```bash
    sudo pacman -U kotodama-*.pkg.tar.zst
    ```
  - Or build from source using the included [PKGBUILD](packaging/arch/PKGBUILD):
    ```bash
    cd packaging/arch
    makepkg -si
    ```

### Verifying Release Checksums

Every release includes `SHA256SUMS.txt`. Download it alongside your installer and verify:

```bash
sha256sum -c SHA256SUMS.txt --ignore-missing
```

## First-Run Onboarding & Anki Sync

1. On first launch (when no deck is configured yet), Kotodama opens the **Connect Your Anki Deck** onboarding modal automatically. You can reopen it anytime from **Settings → Manage / Re-import Deck**.
2. Choose either **Local collection.anki2** or **AnkiConnect (localhost:8765)**:
   - **Local collection.anki2:** Browse to your Anki profile's `collection.anki2` file. Kotodama automatically infers the sibling `collection.media` directory and reads from an isolated temporary copy so Anki is never locked.
   - **AnkiConnect:** Ensure Anki is open with AnkiConnect installed (`localhost:8765`) and click **Connect to AnkiConnect**.
3. Pick your deck from the **Deck** dropdown (subdecks are included automatically, and only graduated `queue = 2` cards are imported).
4. Review or adjust the **Note Field Mapping** dropdowns (Word, Kana, optional Sentence, optional Sentence Kana / Furigana, Word Audio, optional Sentence Audio) while checking the **Live Sample Card Preview**, and click **Play Test Audio** to confirm reference playback.
5. Click **Validate Audio & Save Deck** to run GIGO audio checks and save your deck, mappings, and cards to local SQLite.
6. Optionally click **Exclude Card** in the preview or **Auto-Exclude Invalid Audio Cards** in the GIGO banner to hide problematic cards without modifying Anki (view or restore excluded cards anytime in **Settings**).
7. As you learn more cards in Anki, open **Settings** and click **Sync / Update Deck from Anki** (or enable **Auto-check Anki for newly learned cards on launch**) to merge newly graduated cards while preserving all existing FSRS states, review history, and exclusions.

## Microphone & VAD Calibration

Open **Settings → Microphone & VAD Calibration** before your first speaking session:
- Select your **Input Device** and click **Start Mic Test** to watch the live level meter.
- Adjust **Microphone Gain / Sensitivity** (`0.25x` – `3.0x`) so normal speech comfortably clears the coral VAD threshold line without clipping.
- Tune the **VAD Noise-Floor Threshold** and **Auto-Stop Trailing Silence** (`600ms`, `1000ms`, `1500ms`) to match your room acoustics, or disable auto-stop if you prefer manual `R` start/stop recording.

## Practice Modes & Phoneme Model Setup

- **Mora Purity** and **Combined Shadowing** use a local ~63 MB ONNX Japanese phoneme model downloaded from Hugging Face on first use (with a live progress bar, cancel control, and offline retry). **Pitch Accent** mode works completely offline without downloading the phoneme model (and automatically enriches feedback with per-mora transition arrows and early/late drop timing once the local phoneme model is cached).
- Use **Target Clip → Word Audio / Sentence Audio** in Practice to switch between isolated vocabulary drills and full-sentence pronunciation/pitch drills.

### Keyboard Shortcuts (Practice Tab)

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

## Analytics, Exports & Local Data Privacy

- Kotodama runs **100% locally** with zero telemetry. Settings, deck metadata, review logs, FSRS intervals, and the cached ONNX phoneme model are stored in your OS standard app config/data directories.
- Use **Dashboard → Export CSV** or **Export JSON** to export review history, per-kana confusion matrices, and pitch error logs.
- Use **Settings → Reset Progress** (confirmed by typing `RESET`) if you ever want to clear streaks, FSRS states, and analytics while keeping your connected Anki deck and exclusions intact.

## Local WiFi Sync (Desktop Host)

1. Open **Settings → Local WiFi Sync** and toggle **Enable Local WiFi Sync Server** on. Kotodama starts a local HTTP server (preferring port `48721`) and advertises `_kotodama-sync._tcp.local.` over mDNS on your LAN.
2. Click **Pair New Device (QR Code)** to generate a single-use, 5-minute pairing token and scan the QR code (or copy the pairing payload) from a companion device on the same WiFi network.
3. Paired devices pull deck metadata, missing SHA-256 audio clips, and merge offline reviews idempotently with deterministic FSRS replay.
4. Manage or revoke any paired device anytime from **Settings → Local WiFi Sync → Paired Devices** (revoked tokens are rejected immediately).

## Building from Source

Kotodama is structured as a Cargo workspace:
- `crates/kotodama-scoring`: Standalone pure-Rust Japanese pronunciation, G2P (`jpreprocess` + NAIST-JDIC), $F_0$ DTW/Viterbi pitch-accent, and HuBERT phoneme CTC (`ort`) scoring library (`crates.io` ready, zero SQLite/Anki/UI dependencies). See [crates/kotodama-scoring/README.md](crates/kotodama-scoring/README.md) for library usage.
- `crates/kotodama-core`: UI-independent domain models, Anki ingestion/validation, Symphonia/Opus audio decoding, FSRS scheduling, sync-safe SQLite storage, and pure-Rust LAN sync protocol/client (re-exporting `kotodama-scoring`).
- `crates/kotodama-desktop`: Native Iced desktop app, `cpal`/`rodio` audio capture and playback, and embedded `axum`/`mdns-sd` Local WiFi Sync host.

### Prerequisites

- Rust stable toolchain (`rustc` / `cargo`)
- On Linux (Ubuntu/Debian), install audio, windowing, and packaging headers:

```bash
sudo apt-get update
sudo apt-get install -y libasound2-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev pkg-config
```

### Run & Build

```bash
cargo run -p kotodama-desktop
cargo build --release --locked -p kotodama-desktop
```

### Verification Checks

```bash
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
cargo deny check licenses
```

## Credits & Licensing

Kotodama is licensed under the **Mozilla Public License 2.0 (MPL-2.0)**. See [LICENSE](LICENSE) for the full license text and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for the complete generated SBOM and third-party license notices.

Upstream projects and assets credited:
- **Japanese HuBERT Phoneme CTC Model (`air-air/japanese-hubert-base-phoneme-ctc-v4-ONNX`):** `Apache-2.0`, derived from `rinna/japanese-hubert-base` and the `prj-beatrice` ReazonSpeech fine-tune.
- **Japanese G2P & Dictionary (`jpreprocess` / Open JTalk / NAIST-JDIC):** `BSD-3-Clause`.
- **ONNX Runtime (`ort`):** `MIT` / `Apache-2.0`.
- **GUI, Scheduling, Audio & Storage:** `iced`, `fsrs`, `cpal`, `rodio`, `symphonia`, `opus-decoder`, and bundled `SQLite` (`rusqlite`, Public Domain).
