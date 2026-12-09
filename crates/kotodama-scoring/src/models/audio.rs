// SPDX-License-Identifier: MPL-2.0

use std::borrow::Cow;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

/// Default minimum semitone standard deviation floor used in z-score pitch normalization (`0.75` st).
pub const DEFAULT_MIN_ZSCORE_STD_SEMITONES: f32 = 0.75;
/// Default scaled Sakoe-Chiba DTW warping band ratio (`0.20` = 20% of contour length).
pub const DEFAULT_DTW_BAND_RATIO: f32 = 0.20;
/// Default weight applied to normalized-time F0 slope differences in DTW (`0.50`).
pub const DEFAULT_DTW_SLOPE_WEIGHT: f32 = 0.50;

fn default_min_zscore_std_semitones() -> f32 {
    DEFAULT_MIN_ZSCORE_STD_SEMITONES
}

fn default_dtw_band_ratio() -> f32 {
    DEFAULT_DTW_BAND_RATIO
}

fn default_dtw_slope_weight() -> f32 {
    DEFAULT_DTW_SLOPE_WEIGHT
}

/// Decoded interleaved PCM audio buffer normalized to `[-1.0, 1.0]`.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedAudio {
    /// Interleaved normalized `f32` audio samples.
    pub samples: Vec<f32>,
    /// Sampling rate in Hertz.
    pub sample_rate: u32,
    /// Number of audio channels.
    pub channels: u16,
}

impl DecodedAudio {
    /// Returns the number of multi-channel sample frames in the buffer.
    pub fn frame_count(&self) -> usize {
        if self.channels == 0 {
            return 0;
        }
        self.samples.len() / usize::from(self.channels)
    }

    /// Returns the audio duration in milliseconds.
    pub fn duration_ms(&self) -> u64 {
        if self.sample_rate == 0 || self.channels == 0 {
            return 0;
        }
        let frames = self.frame_count() as u64;
        frames.saturating_mul(1000) / u64::from(self.sample_rate)
    }

    /// Mixes interleaved multi-channel samples down to a mono `f32` slice without copying mono buffers.
    pub fn to_mono(&self) -> Cow<'_, [f32]> {
        if self.channels == 0 || self.samples.is_empty() {
            return Cow::Borrowed(&[]);
        }
        if self.channels == 1 {
            return Cow::Borrowed(&self.samples);
        }
        let ch = usize::from(self.channels);
        let scale = 1.0 / ch as f32;
        Cow::Owned(
            self.samples
                .chunks_exact(ch)
                .map(|frame| frame.iter().copied().sum::<f32>() * scale)
                .collect(),
        )
    }
}

/// Reference audio playback speed options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PlaybackSpeed {
    /// Pitch-preserving 0.75x slow playback for shadowing fast native sentences.
    Slow,
    /// Original 1.0x reference playback speed.
    Normal,
}

impl PlaybackSpeed {
    /// Returns the numeric playback rate multiplier.
    pub const fn multiplier(self) -> f32 {
        match self {
            Self::Slow => 0.75,
            Self::Normal => 1.0,
        }
    }

    /// Returns a concise display label for UI controls.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Slow => "0.75x (Slow)",
            Self::Normal => "1.0x (Normal)",
        }
    }

    /// Toggles between `Slow` (`0.75x`) and `Normal` (`1.0x`).
    pub const fn toggled(self) -> Self {
        match self {
            Self::Slow => Self::Normal,
            Self::Normal => Self::Slow,
        }
    }
}

/// Configuration parameters for YIN fundamental frequency (`F0`) pitch extraction and DTW scoring.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PitchExtractionConfig {
    /// Minimum expected fundamental frequency in Hertz.
    pub min_f0_hz: f32,
    /// Maximum expected fundamental frequency in Hertz.
    pub max_f0_hz: f32,
    /// Analysis hop step size in milliseconds.
    pub hop_ms: f32,
    /// YIN cumulative mean normalized difference threshold (`0.0..1.0`).
    pub yin_threshold: f32,
    /// Minimum frame RMS amplitude required to emit a voiced pitch estimate.
    pub min_voiced_rms: f32,
    /// Minimum semitone standard deviation floor applied during z-score normalization.
    #[serde(default = "default_min_zscore_std_semitones")]
    pub min_zscore_std_semitones: f32,
    /// Scaled Sakoe-Chiba warping band radius as a fraction of contour length (`(0.0, 1.0]`).
    #[serde(default = "default_dtw_band_ratio")]
    pub dtw_band_ratio: f32,
    /// Weight applied to normalized-time `ΔF0` slope error in DTW cell distance (`>= 0.0`).
    #[serde(default = "default_dtw_slope_weight")]
    pub dtw_slope_weight: f32,
}

impl Default for PitchExtractionConfig {
    fn default() -> Self {
        Self {
            min_f0_hz: 65.0,
            max_f0_hz: 500.0,
            hop_ms: 10.0,
            yin_threshold: 0.18,
            min_voiced_rms: 0.005,
            min_zscore_std_semitones: DEFAULT_MIN_ZSCORE_STD_SEMITONES,
            dtw_band_ratio: DEFAULT_DTW_BAND_RATIO,
            dtw_slope_weight: DEFAULT_DTW_SLOPE_WEIGHT,
        }
    }
}

impl PitchExtractionConfig {
    /// Validates that pitch extraction bounds, normalization floor, and DTW parameters are valid.
    pub fn validate(&self) -> Result<()> {
        if !self.min_f0_hz.is_finite() || self.min_f0_hz <= 0.0 {
            bail!("Minimum F0 must be finite and greater than 0 Hz");
        }
        if !self.max_f0_hz.is_finite() || self.max_f0_hz <= self.min_f0_hz {
            bail!("Maximum F0 must be finite and greater than minimum F0");
        }
        if !self.hop_ms.is_finite() || self.hop_ms <= 0.0 {
            bail!("Pitch hop duration must be finite and greater than 0 ms");
        }
        if !self.yin_threshold.is_finite() || self.yin_threshold <= 0.0 || self.yin_threshold >= 1.0
        {
            bail!("YIN threshold must be finite and strictly within (0.0, 1.0)");
        }
        if !self.min_voiced_rms.is_finite() || self.min_voiced_rms < 0.0 {
            bail!("Minimum voiced RMS must be finite and non-negative");
        }
        if !self.min_zscore_std_semitones.is_finite() || self.min_zscore_std_semitones <= 0.0 {
            bail!("Minimum z-score semitone floor must be finite and greater than 0.0");
        }
        if !self.dtw_band_ratio.is_finite()
            || self.dtw_band_ratio <= 0.0
            || self.dtw_band_ratio > 1.0
        {
            bail!("DTW Sakoe-Chiba band ratio must be finite and within (0.0, 1.0]");
        }
        if !self.dtw_slope_weight.is_finite() || self.dtw_slope_weight < 0.0 {
            bail!("DTW slope weight must be finite and non-negative");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoded_audio_to_mono_handles_mono_stereo_and_empty() {
        let stereo = DecodedAudio {
            samples: vec![0.4, -0.2, 0.8, 0.4],
            sample_rate: 16_000,
            channels: 2,
        };
        let mono = stereo.to_mono();
        assert_eq!(mono.len(), 2);
        assert!((mono[0] - 0.1).abs() < 1e-5);
        assert!((mono[1] - 0.6).abs() < 1e-5);

        let already_mono = DecodedAudio {
            samples: vec![0.25, -0.5],
            sample_rate: 16_000,
            channels: 1,
        };
        assert!(matches!(already_mono.to_mono(), Cow::Borrowed(_)));
        assert_eq!(already_mono.to_mono().as_ref(), &[0.25, -0.5]);

        let invalid = DecodedAudio {
            samples: vec![0.1, 0.2],
            sample_rate: 16_000,
            channels: 0,
        };
        assert!(invalid.to_mono().is_empty());
    }

    #[test]
    fn decoded_audio_duration_and_frame_count() {
        let audio = DecodedAudio {
            samples: vec![0.0; 44_100],
            sample_rate: 44_100,
            channels: 2,
        };
        assert_eq!(audio.frame_count(), 22_050);
        assert_eq!(audio.duration_ms(), 500);

        let zero_rate = DecodedAudio {
            samples: vec![0.0; 10],
            sample_rate: 0,
            channels: 1,
        };
        assert_eq!(zero_rate.duration_ms(), 0);
    }

    #[test]
    fn pitch_extraction_config_validates_and_deserializes_legacy_defaults() -> Result<()> {
        let mut pitch_cfg = PitchExtractionConfig::default();
        pitch_cfg.validate()?;
        pitch_cfg.max_f0_hz = 50.0;
        assert!(pitch_cfg.validate().is_err());

        let mut bad_floor = PitchExtractionConfig {
            min_zscore_std_semitones: 0.0,
            ..PitchExtractionConfig::default()
        };
        assert!(bad_floor.validate().is_err());
        bad_floor.min_zscore_std_semitones = DEFAULT_MIN_ZSCORE_STD_SEMITONES;
        bad_floor.dtw_band_ratio = 0.0;
        assert!(bad_floor.validate().is_err());
        bad_floor.dtw_band_ratio = 1.2;
        assert!(bad_floor.validate().is_err());
        bad_floor.dtw_band_ratio = DEFAULT_DTW_BAND_RATIO;
        bad_floor.dtw_slope_weight = -0.1;
        assert!(bad_floor.validate().is_err());

        let legacy_json = r#"{"min_f0_hz":65.0,"max_f0_hz":500.0,"hop_ms":10.0,"yin_threshold":0.15,"min_voiced_rms":0.01}"#;
        let deserialized: PitchExtractionConfig = serde_json::from_str(legacy_json)?;
        assert!(
            (deserialized.min_zscore_std_semitones - DEFAULT_MIN_ZSCORE_STD_SEMITONES).abs() < 1e-6
        );
        assert!((deserialized.dtw_band_ratio - DEFAULT_DTW_BAND_RATIO).abs() < 1e-6);
        assert!((deserialized.dtw_slope_weight - DEFAULT_DTW_SLOPE_WEIGHT).abs() < 1e-6);
        Ok(())
    }
}
