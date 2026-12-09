# kotodama-scoring

Pure-Rust Japanese pronunciation, G2P, pitch-accent DTW/Viterbi, and HuBERT phoneme CTC scoring library extracted from [Kotodama](https://github.com/Daniel-McLarty/kotodama).

## Features

- **Canonical Japanese G2P & Pitch Targets (`g2p`):** Powered by `jpreprocess` with the bundled NAIST-JDIC dictionary compiled directly into the crate (no separate dictionary download required). Resolves kanji readings, particle pronunciations (`は`→`わ`, `へ`→`え`, `を`→`お`), long vowels, geminates (`っ`), and canonical Tokyo `H`/`L` pitch patterns.
- **Mora Articulation Scoring (`mora`):** Forced CTC alignment and LLR-GOP scoring over OpenJTalk phonemes via ONNX Runtime (`ort`), honoring Japanese allophones (`[g]`/`[ŋ]`), high-vowel devoicing, assimilated moraic nasals (`ん`), `っ` closure timing, and long-vowel duration ratios.
- **Pitch-Accent Evaluation (`pitch`, `dsp`):** YIN `F0` extraction, octave-spike rejection, semitone/z-score normalization, Sakoe-Chiba DTW contour alignment, and phrase-scoped (*bunsetsu*) 2-state `H`/`L` Viterbi mora pitch decoding—with or without reference audio.
- **Rhythm Timing, Loudness & Hazard Coaching (`coaching`, `hazards`):** Relative mora duration-ratio grading (flagging rushed *chōon* `< 1.5x` and clipped `っ` geminates), RMS loudness-spike detection on high morae, plain-language pattern coaching cues, and deterministic phonetic hazard classification.
- **Explicit Asset Management (`ScorerAssets`):** Caller-supplied cache directories (`&Path`) with first-run model download helpers (`ScorerAssets::download_default`) and offline loading (`ScorerAssets::from_local_dir`). Zero SQLite, Anki, FSRS, UI, or `dirs` dependencies.

## Quick Start

```rust,no_run
use std::path::Path;
use kotodama_scoring::{JapaneseScorer, ScorerAssets};

fn main() -> anyhow::Result<()> {
    // Downloads ~63 MB quantized Japanese HuBERT ONNX model if not already cached.
    let assets = ScorerAssets::download_default(Path::new("./models/hubert"), |progress| {
        println!(
            "Downloading {} ({:.0}%)",
            progress.current_file,
            progress.progress_ratio() * 100.0
        );
    })?;

    let scorer = JapaneseScorer::new(&assets)?;
    let user_pcm: Vec<f32> = load_mono_pcm(); // normalized [-1.0, 1.0]

    // 1. Mora articulation clarity only
    let mora = scorer.score_mora("橋", &user_pcm, 16_000)?;
    println!("Mora clarity: {:.1}%", mora.mora_accuracy_percent);

    // 2. Pitch accent against canonical H/L targets (no reference audio needed)
    let pitch = scorer.score_pitch("橋", &user_pcm, 16_000, None)?;
    println!("Pitch accuracy: {:.1}%", pitch.pitch_accuracy_percent);

    // 3. Combined mora + pitch (with optional native reference PCM for DTW overlay)
    let combined = scorer.score_combined("橋", &user_pcm, 16_000, None)?;
    println!("Pattern: {}", combined.pitch.canonical.pitch_pattern_string());
    Ok(())
}
```

## Offline Usage & Custom Backends

- Use `ScorerAssets::from_local_dir(path)` when your application bundles or pre-caches `model_q4.onnx`, `vocab.json`, and `preprocessor_config.json`.
- Implement [`mora::PhonemeCtcBackend`] and construct `JapaneseScorer::with_backend(backend)` to plug in custom inference engines or deterministic test stubs.
- Note: The NAIST-JDIC Japanese dictionary is compiled into the crate via `jpreprocess`'s `naist-jdic` feature, so G2P and canonical `H`/`L` pitch analysis work offline out of the box.

## License & Upstream Attributions

- Crate source code is licensed under the **Mozilla Public License 2.0 (`MPL-2.0`)**.
- Default phoneme CTC weights: [`air-air/japanese-hubert-base-phoneme-ctc-v4-ONNX`](https://huggingface.co/air-air/japanese-hubert-base-phoneme-ctc-v4-ONNX) (`Apache-2.0`, derived from `rinna/japanese-hubert-base` and `prj-beatrice`'s ReazonSpeech fine-tune).
- Japanese G2P & dictionary: [`jpreprocess`](https://github.com/jpreprocess/jpreprocess) / Open JTalk / NAIST-JDIC (`BSD-3-Clause`).
- ONNX inference runtime: [`ort`](https://github.com/pykeio/ort) (`MIT` / `Apache-2.0`) and ONNX Runtime (`MIT`).
