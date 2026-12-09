// SPDX-License-Identifier: MPL-2.0

use anyhow::{Result, bail};
use kotodama_scoring::models::DecodedAudio;
use serde::{Deserialize, Serialize};

use super::ui::AppSettings;

/// Default minimum frame RMS threshold used by VAD silence detection (`0.025`).
pub const DEFAULT_VAD_RMS_THRESHOLD: f32 = 0.025;
/// Minimum supported microphone software input gain multiplier (`0.25x`).
pub const MIN_MIC_INPUT_GAIN: f32 = 0.25;
/// Maximum supported microphone software input gain multiplier (`3.0x`).
pub const MAX_MIC_INPUT_GAIN: f32 = 3.0;
/// Default unity microphone software input gain multiplier (`1.0x`).
pub const DEFAULT_MIC_INPUT_GAIN: f32 = 1.0;

pub(super) fn default_vad_rms_threshold() -> f32 {
    DEFAULT_VAD_RMS_THRESHOLD
}

pub(super) fn default_mic_input_gain() -> f32 {
    DEFAULT_MIC_INPUT_GAIN
}

/// Metadata describing an available system audio input device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputDeviceInfo {
    /// Human-readable device name reported by the audio host.
    pub name: String,
    /// Whether this device is currently the system's default input device.
    pub is_default: bool,
}

/// Configuration parameters controlling Voice Activity Detection and silence trimming.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VadConfig {
    /// Minimum frame RMS amplitude required to classify a frame as speech.
    pub rms_threshold: f32,
    /// Software microphone input gain multiplier applied before VAD and scoring (`0.25..=3.0`).
    #[serde(default = "default_mic_input_gain")]
    pub input_gain: f32,
    /// Duration of trailing silence in milliseconds before auto-stopping capture.
    pub trailing_silence_ms: u64,
    /// Analysis frame window duration in milliseconds.
    pub frame_ms: u64,
    /// Leading and trailing padding in milliseconds retained around trimmed speech.
    pub padding_ms: u64,
    /// Whether capture automatically stops after trailing silence is detected.
    pub auto_stop: bool,
    /// Maximum recording length in milliseconds before capture automatically stops.
    pub max_duration_ms: u64,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            rms_threshold: DEFAULT_VAD_RMS_THRESHOLD,
            input_gain: DEFAULT_MIC_INPUT_GAIN,
            trailing_silence_ms: 1000,
            frame_ms: 20,
            padding_ms: 60,
            auto_stop: true,
            max_duration_ms: 15_000,
        }
    }
}

impl VadConfig {
    /// Validates that VAD thresholds and timing parameters are finite and positive.
    pub fn validate(&self) -> Result<()> {
        if !self.rms_threshold.is_finite() || self.rms_threshold <= 0.0 || self.rms_threshold > 1.0 {
            bail!("VAD RMS threshold must be finite and within (0.0, 1.0]");
        }
        if !self.input_gain.is_finite()
            || !(MIN_MIC_INPUT_GAIN..=MAX_MIC_INPUT_GAIN).contains(&self.input_gain)
        {
            bail!(
                "Microphone input gain must be finite and within {MIN_MIC_INPUT_GAIN}..={MAX_MIC_INPUT_GAIN}"
            );
        }
        if self.frame_ms == 0 {
            bail!("VAD frame duration must be at least 1 ms");
        }
        if self.max_duration_ms < self.frame_ms {
            bail!("Maximum recording duration must be at least one VAD frame");
        }
        Ok(())
    }

    /// Builds a [`VadConfig`] from persisted [`AppSettings`].
    pub fn from_settings(settings: &AppSettings) -> Self {
        Self {
            rms_threshold: settings.vad_rms_threshold.clamp(0.005, 0.25),
            input_gain: settings
                .mic_input_gain
                .clamp(MIN_MIC_INPUT_GAIN, MAX_MIC_INPUT_GAIN),
            trailing_silence_ms: settings.vad_silence_ms.max(200),
            auto_stop: settings.auto_stop_vad,
            ..Self::default()
        }
    }
}

/// Instantaneous microphone signal telemetry used for live level meters and calibration.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MicLevelSnapshot {
    /// Root-mean-square amplitude over the recent capture window.
    pub rms: f32,
    /// Peak absolute sample amplitude over the recent capture window.
    pub peak: f32,
    /// Normalized meter level mapped to `0.0..=1.0` from `-60..=0 dBFS`.
    pub meter_ratio: f32,
    /// Whether the signal reached near-full-scale clipping (`peak >= 0.98`).
    pub is_clipping: bool,
    /// Whether the RMS level exceeds the active VAD speech threshold.
    pub is_speech: bool,
    /// Signal level in decibels relative to full scale (`-60.0..=0.0`).
    pub db_fs: f32,
}

impl Default for MicLevelSnapshot {
    fn default() -> Self {
        Self {
            rms: 0.0,
            peak: 0.0,
            meter_ratio: 0.0,
            is_clipping: false,
            is_speech: false,
            db_fs: -60.0,
        }
    }
}

impl MicLevelSnapshot {
    /// Computes a [`MicLevelSnapshot`] from a slice of mono `f32` audio samples.
    pub fn from_samples(samples: &[f32], vad_threshold: f32) -> Self {
        if samples.is_empty() {
            return Self::default();
        }
        let mut sum_sq = 0.0_f64;
        let mut peak = 0.0_f32;
        for &sample in samples {
            if sample.is_finite() {
                let abs = sample.abs();
                if abs > peak {
                    peak = abs;
                }
                let s = f64::from(sample);
                sum_sq += s * s;
            }
        }
        let rms = (sum_sq / samples.len() as f64).sqrt() as f32;
        let db_fs = (20.0 * rms.max(1e-6).log10()).clamp(-60.0, 0.0);
        let meter_ratio = ((db_fs + 60.0) / 60.0).clamp(0.0, 1.0);

        Self {
            rms,
            peak,
            meter_ratio,
            is_clipping: peak >= 0.98,
            is_speech: rms >= vad_threshold,
            db_fs,
        }
    }
}

/// Reason why an active microphone recording session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptureStopReason {
    /// Recording was stopped explicitly by the user.
    Manual,
    /// Recording stopped automatically after trailing VAD silence.
    AutoStopSilence,
    /// Recording stopped because the maximum clip duration cap was reached.
    MaxDurationReached,
}

impl CaptureStopReason {
    /// Returns a concise human-readable label describing why capture stopped.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Manual => "Manual stop",
            Self::AutoStopSilence => "Auto-stopped (VAD silence)",
            Self::MaxDurationReached => "Max duration reached",
        }
    }
}

/// Recorded microphone audio paired with VAD-trimmed speech and signal metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedTake {
    /// Unmodified mono audio captured from the microphone.
    pub raw_audio: DecodedAudio,
    /// Audio trimmed around detected speech boundaries via VAD.
    pub trimmed_audio: DecodedAudio,
    /// Peak absolute sample level observed across the raw recording.
    pub peak_level: f32,
    /// Whether speech energy exceeding the VAD threshold was detected.
    pub speech_detected: bool,
    /// Reason recording terminated.
    pub stop_reason: CaptureStopReason,
}

impl RecordedTake {
    /// Returns the trimmed audio clip when non-empty, falling back to the raw recording.
    pub fn playable_audio(&self) -> &DecodedAudio {
        if self.trimmed_audio.samples.is_empty() {
            &self.raw_audio
        } else {
            &self.trimmed_audio
        }
    }
}

/// Precomputed normalized reference pitch contour ready for canvas overlay rendering.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReferenceContourPreview {
    /// Reference `F0` contour in semitones relative to `median_hz` (`None` = unvoiced).
    pub semitones: Vec<Option<f32>>,
    /// Reference speaker median `F0` in Hertz.
    pub median_hz: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vad_configs_validate_and_mic_snapshot_computes_levels() -> Result<()> {
        let mut vad = VadConfig::default();
        vad.validate()?;
        vad.rms_threshold = 0.0;
        assert!(vad.validate().is_err());
        vad.rms_threshold = 0.025;
        vad.input_gain = 0.1;
        assert!(vad.validate().is_err());
        vad.input_gain = 4.0;
        assert!(vad.validate().is_err());

        let settings = AppSettings {
            vad_rms_threshold: 0.06,
            mic_input_gain: 2.5,
            vad_silence_ms: 800,
            auto_stop_vad: false,
            ..AppSettings::default()
        };
        let from_settings = VadConfig::from_settings(&settings);
        assert!((from_settings.rms_threshold - 0.06).abs() < 1e-6);
        assert!((from_settings.input_gain - 2.5).abs() < 1e-6);
        assert_eq!(from_settings.trailing_silence_ms, 800);
        assert!(!from_settings.auto_stop);

        let clamped_gain = VadConfig::from_settings(&AppSettings {
            mic_input_gain: 12.0,
            ..AppSettings::default()
        });
        assert!((clamped_gain.input_gain - MAX_MIC_INPUT_GAIN).abs() < 1e-6);

        let silent = MicLevelSnapshot::from_samples(&[0.0, 0.0, 0.0], 0.025);
        assert!(!silent.is_speech);
        assert!(!silent.is_clipping);
        assert!((silent.db_fs + 60.0).abs() < 1e-4);

        let loud = MicLevelSnapshot::from_samples(&[0.5, -0.99, 0.5], 0.025);
        assert!(loud.is_speech);
        assert!(loud.is_clipping);
        assert!(loud.meter_ratio > 0.7);
        assert_eq!(
            CaptureStopReason::AutoStopSilence.label(),
            "Auto-stopped (VAD silence)"
        );
        Ok(())
    }
}
