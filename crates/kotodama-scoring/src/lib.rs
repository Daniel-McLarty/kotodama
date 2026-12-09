// SPDX-License-Identifier: MPL-2.0

//! Pure-Rust Japanese pronunciation, G2P, pitch-accent DTW/Viterbi, and HuBERT phoneme CTC scoring.
//!
//! # Quick Start
//!
//! ```no_run
//! use std::path::Path;
//! use kotodama_scoring::{JapaneseScorer, ScorerAssets};
//!
//! # fn main() -> anyhow::Result<()> {
//! let assets = ScorerAssets::download_default(Path::new("./models/hubert"), |progress| {
//!     println!("{}: {:.0}%", progress.current_file, progress.progress_ratio() * 100.0);
//! })?;
//! let scorer = JapaneseScorer::new(&assets)?;
//! let user_pcm: Vec<f32> = vec![0.0; 16_000];
//! let combined = scorer.score_combined("橋", &user_pcm, 16_000, None)?;
//! println!("Mora: {:.1}%, Pitch: {:.1}%", combined.mora.mora_accuracy_percent, combined.pitch.pitch_accuracy_percent);
//! # Ok(())
//! # }
//! ```
//!
//! # Offline Testing With a Custom Backend
//!
//! ```
//! use anyhow::Result;
//! use kotodama_scoring::{JapaneseScorer, models::CtcLogitsMatrix, mora::PhonemeCtcBackend};
//!
//! struct StubBackend;
//!
//! impl PhonemeCtcBackend for StubBackend {
//!     fn name(&self) -> &'static str {
//!         "stub"
//!     }
//!
//!     fn infer_logits(&self, _mono_16khz: &[f32]) -> Result<CtcLogitsMatrix> {
//!         let vocab = vec!["PAD".into(), "h".into(), "a".into(), "sh".into(), "i".into()];
//!         let seq = [1usize, 1, 2, 2, 2, 0, 3, 3, 4, 4, 4];
//!         let mut logits = vec![-6.0_f32; seq.len() * vocab.len()];
//!         for (t, &id) in seq.iter().enumerate() {
//!             logits[t * vocab.len() + id] = 6.0;
//!         }
//!         CtcLogitsMatrix::new(seq.len(), vocab.len(), logits, vocab, 0)
//!     }
//! }
//!
//! let scorer = JapaneseScorer::with_backend(StubBackend);
//! let pcm = vec![0.1_f32; 8_000];
//! let mora = scorer.score_mora("橋", &pcm, 16_000).expect("mora scoring succeeds");
//! assert!((mora.mora_accuracy_percent - 100.0).abs() < 1e-4);
//! ```

/// Local ONNX Japanese phoneme CTC model downloader, cache manager, and `ort` backend.
pub mod assets;
/// Rhythm timing analysis, RMS loudness-spike detection, and pattern coaching cues.
pub mod coaching;
/// Digital signal processing primitives (`YIN` F0, semitone normalization, DTW, WSOLA, resampling).
pub mod dsp;
/// Pure-Rust canonical Japanese G2P and dictionary pitch extraction backed by `jpreprocess`.
pub mod g2p;
/// Deterministic phonetic hazard classification and curriculum difficulty scoring.
pub mod hazards;
/// Pure scoring, audio buffer, pitch-accent, and model-asset types.
pub mod models;
/// Mora clarity scoring, Japanese allophone/devoicing rules, and CTC-GOP evaluation.
pub mod mora;
/// Pitch accent error scoring (`F0` DTW and 2-state `H`/`L` Viterbi).
pub mod pitch;
/// Pure-Rust Japanese markup cleaning and kana/furigana extraction helpers.
pub mod text;

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

use assets::{OrtPhonemeCtcBackend, download_default_with_callback, inspect_cached_model};
use models::{
    CanonicalUtterance, DecodedAudio, MoraEvaluation, MoraPitchAnalysis, MoraScoreRequest,
    PhonemeModelDownloadProgress, PhonemeModelStatus, PitchAnalysis, PitchExtractionConfig,
};
use mora::{MoraScorer, PhonemeCtcBackend, PhonemeCtcMoraScorer};

/// Validated local directory holding ONNX phoneme CTC model assets (`model_q4.onnx`, `vocab.json`, `preprocessor_config.json`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScorerAssets {
    model_dir: PathBuf,
}

impl ScorerAssets {
    /// Inspects `cache_dir` and returns the current cache status of the default phoneme CTC model.
    pub fn status(cache_dir: &Path) -> PhonemeModelStatus {
        inspect_cached_model(cache_dir)
    }

    /// Loads previously cached model assets from `model_dir` without network access.
    pub fn from_local_dir(model_dir: &Path) -> Result<Self> {
        match inspect_cached_model(model_dir) {
            PhonemeModelStatus::Ready { .. } => Ok(Self {
                model_dir: model_dir.to_path_buf(),
            }),
            other => bail!(
                "Phoneme model assets in {} are not ready (status: {})",
                model_dir.display(),
                other.status_badge()
            ),
        }
    }

    /// Ensures the default HuBERT phoneme CTC ONNX model is present in `cache_dir`, downloading if absent.
    pub fn download_default(
        cache_dir: &Path,
        on_progress: impl FnMut(PhonemeModelDownloadProgress),
    ) -> Result<Self> {
        if inspect_cached_model(cache_dir).is_ready() {
            return Ok(Self {
                model_dir: cache_dir.to_path_buf(),
            });
        }
        download_default_with_callback(cache_dir, on_progress)
            .map_err(|err| anyhow::anyhow!("{}", err.message))?;
        Ok(Self {
            model_dir: cache_dir.to_path_buf(),
        })
    }

    /// Returns the validated directory containing the local phoneme model files.
    pub fn model_dir(&self) -> &Path {
        &self.model_dir
    }
}

/// Pitch-accent evaluation output produced by [`JapaneseScorer::score_pitch`].
#[derive(Debug, Clone, PartialEq)]
pub struct PitchScore {
    /// Canonical `jpreprocess` G2P and `H`/`L` pitch target for the input Japanese text.
    pub canonical: CanonicalUtterance,
    /// Overall pitch error percentage in `0.0..=100.0` (lower is better).
    pub pitch_error_percent: f32,
    /// Overall pitch accuracy percentage in `0.0..=100.0` (`100.0 - pitch_error_percent`).
    pub pitch_accuracy_percent: f32,
    /// Per-mora Viterbi `H`/`L` comparison and accent drop timing diagnosis when CTC spans aligned.
    pub mora_pitch: Option<MoraPitchAnalysis>,
    /// Full DTW and semitone contour comparison when reference audio was provided.
    pub dtw_analysis: Option<PitchAnalysis>,
}

/// Combined mora clarity and pitch-accent evaluation produced by [`JapaneseScorer::score_combined`].
#[derive(Debug, Clone, PartialEq)]
pub struct CombinedScore {
    /// Per-mora articulation clarity evaluation.
    pub mora: MoraEvaluation,
    /// Pitch-accent evaluation against canonical `H`/`L` targets (and optional reference audio).
    pub pitch: PitchScore,
}

/// High-level Japanese pronunciation, mora clarity, and pitch-accent scorer.
#[derive(Debug)]
pub struct JapaneseScorer<B: PhonemeCtcBackend = OrtPhonemeCtcBackend> {
    mora_scorer: PhonemeCtcMoraScorer<B>,
}

impl JapaneseScorer<OrtPhonemeCtcBackend> {
    /// Loads an ONNX Runtime phoneme CTC scorer from validated [`ScorerAssets`].
    pub fn new(assets: &ScorerAssets) -> Result<Self> {
        let backend = OrtPhonemeCtcBackend::load_from_dir(assets.model_dir())?;
        Ok(Self::with_backend(backend))
    }
}

impl<B: PhonemeCtcBackend> JapaneseScorer<B> {
    /// Wraps any [`PhonemeCtcBackend`] implementation (custom runtime or test stub) into a scorer.
    pub fn with_backend(backend: B) -> Self {
        Self {
            mora_scorer: PhonemeCtcMoraScorer::new(backend),
        }
    }

    /// Classifies structural pronunciation hazards and difficulty for `text` without ONNX inference.
    pub fn analyze_hazards(text: &str) -> Result<models::PhoneticProfile> {
        let canonical = g2p::analyze_japanese_text(text)?;
        Ok(hazards::analyze_utterance_hazards(&canonical))
    }

    /// Scores Japanese mora articulation clarity for mono `pcm` audio against `text`.
    pub fn score_mora(&self, text: &str, pcm: &[f32], sample_rate: u32) -> Result<MoraEvaluation> {
        let user_audio = build_mono_audio(pcm, sample_rate, "user")?;
        let canonical = g2p::analyze_japanese_text(text)?;
        self.mora_scorer.score_morae(&MoraScoreRequest {
            target_kana_sequence: canonical.canonical_kana.clone(),
            is_sentence: canonical.accent_phrase_count > 1,
            target_mora_units: None,
            canonical_utterance: Some(canonical),
            user_audio,
        })
    }

    /// Scores Japanese pitch-accent accuracy for `pcm` against canonical `H`/`L` targets and optional `reference` audio.
    pub fn score_pitch(
        &self,
        text: &str,
        pcm: &[f32],
        sample_rate: u32,
        reference: Option<(&[f32], u32)>,
    ) -> Result<PitchScore> {
        let user_audio = build_mono_audio(pcm, sample_rate, "user")?;
        let canonical = g2p::analyze_japanese_text(text)?;
        let pitch_cfg = PitchExtractionConfig::default();
        let is_sentence = canonical.accent_phrase_count > 1;
        let user_spans = self
            .mora_scorer
            .align_canonical_morae(&canonical, &user_audio, is_sentence)?;

        if let Some((ref_pcm, ref_rate)) = reference {
            let ref_audio = build_mono_audio(ref_pcm, ref_rate, "reference")?;
            let ref_spans = self
                .mora_scorer
                .align_canonical_morae(&canonical, &ref_audio, is_sentence)?;
            let analysis = pitch::score_pitch_with_canonical_mora_alignment(
                &ref_audio,
                &user_audio,
                &pitch_cfg,
                ref_spans.as_deref(),
                user_spans.as_deref(),
                Some(&canonical),
            )?;
            let pitch_error_percent = analysis.pitch_error_percent;
            let pitch_accuracy_percent = analysis.accuracy_percent();
            let mora_pitch = analysis.mora_pitch.clone();
            return Ok(PitchScore {
                canonical,
                pitch_error_percent,
                pitch_accuracy_percent,
                mora_pitch,
                dtw_analysis: Some(analysis),
            });
        }

        let spans = user_spans.ok_or_else(|| {
            anyhow::anyhow!("Could not align audio frames to canonical morae for pitch scoring")
        })?;
        let f0 = dsp::extract_f0_contour(&user_audio, &pitch_cfg)?;
        let (semitones, _) = dsp::normalize_to_semitones(&f0)?;
        let (z_contour, _) =
            dsp::normalize_semitones_zscore(&semitones, pitch_cfg.min_zscore_std_semitones)?;
        let mora_pitch = pitch::evaluate_canonical_pitch_alignment(
            &semitones,
            &z_contour,
            sample_rate,
            &spans,
            &canonical,
            &pitch_cfg,
        )?;
        let pitch_error_percent = (100.0 - mora_pitch.transition_accuracy_percent).clamp(0.0, 100.0);
        let pitch_accuracy_percent = (100.0 - pitch_error_percent).clamp(0.0, 100.0);
        Ok(PitchScore {
            canonical,
            pitch_error_percent,
            pitch_accuracy_percent,
            mora_pitch: Some(mora_pitch),
            dtw_analysis: None,
        })
    }

    /// Evaluates both mora articulation clarity and pitch-accent accuracy in one call.
    pub fn score_combined(
        &self,
        text: &str,
        pcm: &[f32],
        sample_rate: u32,
        reference: Option<(&[f32], u32)>,
    ) -> Result<CombinedScore> {
        let mora = self.score_mora(text, pcm, sample_rate)?;
        let pitch = self.score_pitch(text, pcm, sample_rate, reference)?;
        Ok(CombinedScore { mora, pitch })
    }
}

fn build_mono_audio(pcm: &[f32], sample_rate: u32, label: &str) -> Result<DecodedAudio> {
    if pcm.is_empty() {
        bail!("Cannot score empty {label} audio buffer");
    }
    if sample_rate == 0 {
        bail!("Sample rate for {label} audio must be greater than zero");
    }
    Ok(DecodedAudio {
        samples: pcm.to_vec(),
        sample_rate,
        channels: 1,
    })
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;
    use std::fs;

    use tempfile::TempDir;

    use super::*;
    use crate::models::CtcLogitsMatrix;

    fn contour_sine(sample_rate: u32, segments: &[(u64, f32)], amp: f32) -> Vec<f32> {
        let total_samples: usize = segments
            .iter()
            .map(|&(ms, _)| (u64::from(sample_rate) * ms / 1000) as usize)
            .sum();
        let mut samples = Vec::with_capacity(total_samples);
        let mut phase = 0.0_f64;
        for &(ms, freq) in segments {
            let count = (u64::from(sample_rate) * ms / 1000) as usize;
            for _ in 0..count {
                samples.push((phase.sin() as f32) * amp);
                phase += f64::from(TAU) * f64::from(freq) / f64::from(sample_rate);
            }
        }
        samples
    }

    struct HashiStubBackend;

    impl PhonemeCtcBackend for HashiStubBackend {
        fn name(&self) -> &'static str {
            "hashi-stub"
        }

        fn infer_logits(&self, _mono_16khz: &[f32]) -> Result<CtcLogitsMatrix> {
            let vocab = vec![
                "PAD".into(),
                "h".into(),
                "a".into(),
                "sh".into(),
                "i".into(),
            ];
            let seq = [
                0usize, 0, 0, 0, 1, 1, 2, 2, 2, 2, 2, 0, 3, 3, 4, 4, 4, 4, 4, 0, 0, 0, 0,
            ];
            let mut logits = vec![-6.0_f32; seq.len() * vocab.len()];
            for (t, &id) in seq.iter().enumerate() {
                logits[t * vocab.len() + id] = 6.0;
            }
            CtcLogitsMatrix::new(seq.len(), vocab.len(), logits, vocab, 0)
        }
    }

    #[test]
    fn scorer_assets_from_local_dir_rejects_missing_and_accepts_complete_dir() -> Result<()> {
        let temp = TempDir::new()?;
        assert!(!ScorerAssets::status(temp.path()).is_ready());
        assert!(ScorerAssets::from_local_dir(temp.path()).is_err());

        fs::write(temp.path().join("model_q4.onnx"), b"stub-onnx")?;
        fs::write(
            temp.path().join("vocab.json"),
            r#"{"PAD": 0, "a": 1, "i": 2}"#,
        )?;
        fs::write(
            temp.path().join("preprocessor_config.json"),
            r#"{"do_normalize": true}"#,
        )?;

        assert!(ScorerAssets::status(temp.path()).is_ready());
        let assets = ScorerAssets::from_local_dir(temp.path())?;
        assert_eq!(assets.model_dir(), temp.path());
        Ok(())
    }

    #[test]
    fn japanese_scorer_evaluates_mora_pitch_and_combined_with_stub_backend() -> Result<()> {
        let scorer = JapaneseScorer::with_backend(HashiStubBackend);
        let sample_rate = 16_000_u32;
        // 橋 ("はし", LH) -> low first mora, high second mora.
        let good_user = contour_sine(sample_rate, &[(220, 140.0), (220, 220.0)], 0.35);
        let good_ref = contour_sine(sample_rate, &[(220, 150.0), (220, 235.0)], 0.35);

        let mora = scorer.score_mora("橋", &good_user, sample_rate)?;
        assert!((mora.mora_accuracy_percent - 100.0).abs() < 1e-4);

        let canonical_pitch = scorer.score_pitch("橋", &good_user, sample_rate, None)?;
        assert!(canonical_pitch.dtw_analysis.is_none());
        assert!(canonical_pitch.mora_pitch.is_some());
        assert_eq!(canonical_pitch.canonical.pitch_pattern_string(), "LH");
        assert!(canonical_pitch.pitch_accuracy_percent > 90.0);

        let ref_pitch = scorer.score_pitch(
            "橋",
            &good_user,
            sample_rate,
            Some((&good_ref, sample_rate)),
        )?;
        assert!(ref_pitch.dtw_analysis.is_some());
        assert!(ref_pitch.mora_pitch.is_some());
        assert!(ref_pitch.pitch_accuracy_percent > 85.0);

        let combined = scorer.score_combined(
            "橋",
            &good_user,
            sample_rate,
            Some((&good_ref, sample_rate)),
        )?;
        assert!((combined.mora.mora_accuracy_percent - 100.0).abs() < 1e-4);
        assert!(combined.pitch.pitch_accuracy_percent > 85.0);
        Ok(())
    }
}
