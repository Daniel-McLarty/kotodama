# Kotodama (`v2.0.0`)

**Kotodama** is a local-first Japanese pronunciation and pitch-accent trainer written in Rust with [Iced](https://iced.rs/) on desktop and Kotlin / Jetpack Compose on Android. It uses the native recordings from your existing Anki decks—focusing strictly on cards you have already graduated into the **Learned / Review** state—and builds calm, adaptive daily lessons that guide you from listening to speaking without disturbing your Anki study schedule.

## Features

- **Anki Learned Deck Integration**
  - Reads local `collection.anki2` databases safely via isolated temporary copies (never locking Anki) or connects over **AnkiConnect** (`http://127.0.0.1:8765`), persisting the `collection.media` path across restarts.
  - Filters strictly for graduated/learned cards (`queue = 2`) so you only practice words and sentences you already know.
  - Interactive **Field Mapper** for Target Word / Expression, Kana Reading, optional Example Sentence, optional Sentence Kana / Furigana, Word Audio, and optional Sentence Audio, with live card preview and test playback.
  - **Audio Quality & Reading Checks** that flag missing files, ultra-short clips (`< 200ms`), and clipped audio, verify reference clips against canonical `jpreprocess` readings and pitch patterns inside a foreground deck import and verification progress panel (caching results and contrast scores by SHA-256 in SQLite and hiding mismatched cards with visible failure reasons you can restore anytime), and disable navigation until deck processing finishes.
- **3-Stage Learning Path & Daily Lessons**
  - Guides you through three progressive stages tracked in your local Learner Skill Profile:
    1. **Pitch Listening:** Learn to hear all four Tokyo pitch patterns (*Heiban*, *Atamadaka*, *Nakadaka*, *Odaka*) before speaking drills. Passing at least `100` listening items with `85%` or higher overall accuracy—or passing an optional 4-question **Placement Check**—unlocks speaking practice.
    2. **Word Pronunciation:** Practice blocked sets of words from your deck grouped by pitch pattern or rhythm focus (`っ`, long vowels, tricky morae), preceded by an ungraded warmup take.
    3. **Sentence Shadowing:** Shadow natural sentences matched to your comfortable **Max Sentence Length** (`8` morae initially, expanding automatically as accuracy stabilizes).
  - **Lesson Guides That Teach First:** Every pitch topic opens with an 8-item ungraded Lesson Guide (2 items each for *Heiban*, *Atamadaka*, *Nakadaka*, and *Odaka*) showing the word's **pitch-shape diagram directly over the kana**, highlighted word + particle phrase context, its **exact pattern name** (for example, *Atamadaka · Drops after mora 1*), a **plain-English listening tip**, and playable recordings from your deck.
  - **Four-Pattern Adaptive Listening Practice:** **Pitch Pattern Listening** quizzes default to 20 items with all four pitch-pattern choices (`1`–`4` keys), slicing sentence recordings to the target word + particle phrase (`が`, `を`, `に`, `は`, `も`, `へ`, `で`, `と`, `から`, `まで`, `の`) when present and scaling pitch-contrast prominence from clear high-contrast clips below `65%` accuracy to subtler native prosody at `85%`+.
  - **Focused Practice:** Jump straight into targeted on-demand drills anytime—**Pitch Listening**, **Pitch Accent**, **Mora Rhythm**, **Sentence Shadowing**, or **Weakest Kana**—followed by a dedicated **Lesson Complete** summary showing accuracy by pattern and updated Learning Path progress.
- **Mora Clarity, Live Pitch Curves & Plain-English Coaching**
  - Uses `jpreprocess` + NAIST-JDIC dictionary analysis to convert raw kanji, kana, particles, and full sentences into canonical morae, OpenJTalk phonemes, and dictionary `H`/`L` pitch targets automatically—even when an Anki card has no sentence furigana field.
  - Evaluates individual kana/mora clarity (such as distinguishing `つ`/`す`/`ず` and timing ratios for long vowels and geminate `っ`) using a local ONNX Japanese phoneme CTC model (`air-air/japanese-hubert-base-phoneme-ctc-v4-ONNX`, Apache-2.0, ~63 MB) with forced alignment, log-likelihood ratio scoring, and natural Japanese allophone rules (`[g]`/`[ŋ]` for `が`-row, whispered `い`/`う` in voiceless contexts and `です`/`ます`, assimilated `ん`, and `じ`/`ぢ` + `ず`/`づ` equivalence).
  - Extracts fundamental frequency ($F_0$), normalizes speaker pitch range, plots your real-time **Actual Timing** contour alongside the native contour by default with a one-click **Aligned to Native** view toggle, detects rushed long vowels, clipped `っ`, and loudness spikes on high morae (*"Keep volume steady—change pitch, not loudness"*), and plays **Native** then **Your Take** back-to-back on missed takes so your ear hears the difference right away.
  - Includes pitch-preserving `0.75x` / `1.0x` playback and **Blind / Audio-Only Mode**.
- **Learn View: Built-In Phonetics Guides & Interactive Mora Chart**
  - Dedicated **Learn** sidebar view housing 6 built-in phonetics guides (*Mora Timing & Pitch vs. English Stress*, *The Four Pitch Patterns*, *Particle Attachment*, *Vowel Devoicing*, *Long Vowels, Geminates & `ん`*, and *Verb & i-Adjective Conjugation Pitch Shifts*) with reusable **Kana Pitch-Shape** diagrams.
  - Interactive 106-entry **Mora Pronunciation Chart** (Gojūon, Dakuten/Handakuten, Yōon, and Special Morae `っ`/`ん`/`ー`) showing IPA, articulation mechanics, English-speaker traps, native variations (`ふ` `[ɸɯ]`, `ら`-row `[ɾ]`, word-medial `が` `[ŋ]`/`[g]`), and playable audio examples pulled directly from your imported Anki deck.
- **Analytics Dashboard & Exports**
  - Tracks your **Learning Path**, **Daily Lesson Streak**, **Skill Mastery Bars** (Pitch Listening, Pitch Patterns, Mora Rhythm, Max Sentence Length), accuracy-over-time trend charts, and top-5 confusion breakdowns per kana (e.g., `つ: 82% correct — 5% す, 4% ず, 3% すう, 6% unknown`).
  - Exports practice history, kana confusion breakdowns, and pitch logs to **CSV** and **JSON**.
- **Local WiFi Companion Sync & Android App**
  - Optional embedded HTTP + mDNS (`_kotodama-sync._tcp.local.`) sync host in **Settings → Local WiFi Sync** with single-use QR code pairing, per-device bearer tokens with instant revocation, content-addressed audio serving (`/sync/audio/:sha256`), and idempotent history and skill-profile merging.
  - Official **Android Companion App** (`mobile/android`, Jetpack Compose + Material 3) powered on-device by `kotodama-ffi` (UniFFI), supporting full offline Pitch Listening, Word Pronunciation, Sentence Shadowing, Focused Practice, 6 Phonetics Micro-Lessons, the 106-entry Mora Pronunciation Chart, QR pairing, and native audio capture/playback.
  - *Platform Support:* **Android is officially maintained; iOS/SwiftUI community PRs are welcome.** The `crates/kotodama-ffi` bridge is completely platform-agnostic so Swift bindings can be generated directly with `uniffi-bindgen`.
  - Adaptive cross-platform Light & Dark theme (`System`, `Light`, `Dark`) with warm cream/charcoal surfaces and coral/amber/sage accents.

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

### Android (`arm64-v8a`, `x86_64` — Android 8.0 / API 26+)

- Download the signed `Kotodama_<version>_android.apk` from [GitHub Releases](https://github.com/Daniel-McLarty/kotodama/releases).
- Install the APK on your Android phone or tablet (enable *Install unknown apps* if prompted by Android), then open **Settings → Local WiFi Sync** to pair with Kotodama Desktop by scanning its QR code or entering its pairing token.
- Android is officially maintained; iOS/SwiftUI community PRs are welcome.

### Verifying Release Checksums

Every release includes `SHA256SUMS.txt`. Download it alongside your installer and verify:

```bash
sha256sum -c SHA256SUMS.txt --ignore-missing
```

## First-Run Onboarding & Anki Sync

1. On first launch (when no deck is configured yet), Kotodama opens the **Connect Your Anki Deck** onboarding modal automatically. You can reopen it anytime from **Settings → Manage / Re-import Deck**.
2. Choose either **Local collection.anki2** or **AnkiConnect (localhost:8765)**:
   - **Local collection.anki2:** Browse to your Anki profile's `collection.anki2` file. Kotodama automatically locates the sibling `collection.media` directory and reads from an isolated temporary copy so Anki is never locked.
   - **AnkiConnect:** Ensure Anki is open with AnkiConnect installed (`localhost:8765`) and click **Connect to AnkiConnect**.
3. Pick your deck from the **Deck** dropdown (subdecks are included automatically, and only graduated `queue = 2` cards are imported).
4. Review or adjust the **Note Field Mapping** dropdowns (Word, Kana, optional Sentence, optional Sentence Kana / Furigana, Word Audio, optional Sentence Audio) while checking the **Live Sample Card Preview**, and click **Play Test Audio** to confirm playback.
5. Click **Validate Audio & Save Deck** to run audio checks and save your deck, mappings, and cards to local SQLite.
6. Optionally click **Exclude Card** in the preview or **Auto-Exclude Invalid Audio Cards** in the audio warning banner to hide problematic cards without modifying Anki (view or restore excluded cards anytime in **Settings**).
7. As you learn more cards in Anki, open **Settings** and click **Sync / Update Deck from Anki** (or enable **Auto-check Anki for newly learned cards on launch**) to merge newly graduated cards while preserving your progress, practice history, and exclusions.

## Microphone Calibration

Open **Settings → Microphone Calibration** before your first speaking session:
- Select your **Input Device** and click **Start Mic Test** to watch the live level meter.
- Adjust **Microphone Gain / Sensitivity** (`0.25x` – `3.0x`) so normal speech comfortably clears the coral speech detection line without clipping.
- Tune **Speech Detection Sensitivity** and **Trailing Silence Auto-Stop** (`600ms`, `1000ms`, `1500ms`) to match your room acoustics, or disable auto-stop if you prefer manual `R` start/stop recording.

## Local Speech Model & Keyboard Shortcuts

- Mora clarity grading uses a local ~63 MB ONNX Japanese speech model downloaded from Hugging Face on first use (with a live progress bar, cancel control, and offline retry). **Pitch Listening** and **pitch curve checks** work completely offline even before the speech model finishes downloading.
- Microphone capture and recording shortcuts are active **only** during Speaking steps—never during Lesson Guides or Listening Practice.

### Keyboard Shortcuts (Practice Tab)

| Shortcut | Action |
| :--- | :--- |
| `Space` | Play native recording (and start 3-2-1 countdown in Sentence Shadowing when auto-record is on) |
| `1` – `4` | Pick a pitch-shape choice in Listening Practice |
| `R` | Start / stop microphone recording (Speaking steps only) |
| `T` | Play your recorded take (Speaking steps only) |
| `Enter` | Continue to the next lesson item |
| `B` | Toggle Blind / Audio-Only Mode |
| `S` | Toggle `0.75x` / `1.0x` playback speed |
| `Esc` | Stop active recording or cancel shadowing countdown |

## Analytics, Exports & Local Data Privacy

- Kotodama runs **100% locally** with zero telemetry. Settings, deck metadata, skill mastery, practice history, and the cached ONNX speech model are stored in your OS standard app config/data directories.
- Use **Dashboard → Export CSV** or **Export JSON** to export practice history, per-kana confusion matrices, and pitch logs.
- Use **Settings → Reset Progress** (confirmed by typing `RESET`) to clear streaks, skill mastery, and analytics while keeping your connected Anki deck and exclusions intact, or **Factory Reset & Restart** to wipe all local data cleanly.

## Local WiFi Sync (Desktop Host)

1. Open **Settings → Local WiFi Sync** and toggle **Enable Local WiFi Sync Server** on. Kotodama starts a local HTTP server (preferring port `48721`) and advertises `_kotodama-sync._tcp.local.` over mDNS on your LAN.
2. Click **Pair New Device (QR Code)** to generate a single-use, 5-minute pairing token and scan the QR code (or copy the pairing payload) from a companion device on the same WiFi network.
3. Paired devices pull deck metadata, missing SHA-256 audio clips, and merge offline practice history idempotently.
4. Manage or revoke any paired device anytime from **Settings → Local WiFi Sync → Paired Devices** (revoked tokens are rejected immediately).

## Building from Source

Kotodama is structured as a Cargo workspace plus an Android companion project:
- `crates/kotodama-scoring`: Standalone pure-Rust Japanese pronunciation, G2P (`jpreprocess` + NAIST-JDIC), $F_0$ DTW/Viterbi pitch-accent, and HuBERT phoneme CTC (`ort`) scoring library (`crates.io` ready, zero SQLite/Anki/UI dependencies). See [crates/kotodama-scoring/README.md](crates/kotodama-scoring/README.md) for library usage.
- `crates/kotodama-core`: UI-independent domain models, Anki ingestion/validation, Symphonia/Opus audio decoding, adaptive lesson planning, sync-safe SQLite storage, and pure-Rust LAN sync protocol/client (re-exporting `kotodama-scoring`).
- `crates/kotodama-desktop`: Native Iced desktop app, `cpal`/`rodio` audio capture and playback, and embedded `axum`/`mdns-sd` Local WiFi Sync host.
- `crates/kotodama-ffi`: Platform-agnostic UniFFI bridge exposing `kotodama-core` and `kotodama-scoring` (`KotodamaEngine`, lessons, on-device scoring, LAN sync, Learn library, and exports) to Kotlin (Android) and Swift (community iOS PRs). See [CONTRIBUTING.md](CONTRIBUTING.md) for the UniFFI contract and binding generation details.
- `mobile/android`: Native Kotlin + Jetpack Compose Android companion app (`minSdk = 26`, `targetSdk = 35`, `arm64-v8a` and `x86_64`).

### Prerequisites

- Rust stable toolchain (`rustc` / `cargo`)
- On Linux (Ubuntu/Debian), install audio, windowing, and packaging headers:

```bash
sudo apt-get update
sudo apt-get install -y libasound2-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev pkg-config
```

- For Android builds: JDK 17, Android SDK (API 35 + Build Tools 35.0.0), Android NDK 27 (`27.2.12479018`), Rust targets `aarch64-linux-android` & `x86_64-linux-android`, and `cargo-ndk`.

### Run & Build

```bash
# Desktop
cargo run -p kotodama-desktop
cargo build --release --locked -p kotodama-desktop

# Android (builds .so libraries, generates Kotlin UniFFI bindings, tests, and builds APK)
./scripts/build-android-ffi.sh --debug
(cd mobile/android && ./gradlew testDebugUnitTest assembleDebug)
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
- **GUI, Audio & Storage:** `iced`, `cpal`, `rodio`, `symphonia`, `opus-decoder`, `uniffi`, `rusqlite` (SQLite, Public Domain), Jetpack Compose, CameraX, ZXing, and JNA.
