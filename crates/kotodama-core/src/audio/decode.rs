// SPDX-License-Identifier: MPL-2.0

use std::fs::File;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use opus_decoder::OpusDecoder;
use symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, TrackType};
use symphonia::core::io::{MediaSource, MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;

use crate::models::{DecodedAudio, MoraTimeSpan};

/// Pre-speech padding (`ms`) retained before a sliced word + particle phrase.
pub const WORD_PARTICLE_PRE_PAD_MS: f32 = 150.0;
/// Post-speech padding (`ms`) retained after a sliced word + particle phrase.
pub const WORD_PARTICLE_POST_PAD_MS: f32 = 250.0;

/// Computes a clamped `(start_ms, end_ms)` window covering `mora_range` inside `spans` with padding.
pub fn compute_mora_slice_window_ms(
    spans: &[MoraTimeSpan],
    mora_range: (usize, usize),
    audio_duration_ms: f32,
    pre_pad_ms: f32,
    post_pad_ms: f32,
) -> Option<(f32, f32)> {
    let (start_idx, end_idx) = mora_range;
    if start_idx >= end_idx
        || end_idx > spans.len()
        || !audio_duration_ms.is_finite()
        || audio_duration_ms <= 0.0
    {
        return None;
    }

    let raw_start = spans[start_idx].start_ms;
    let raw_end = spans[end_idx - 1].end_ms;
    if !raw_start.is_finite() || !raw_end.is_finite() || raw_end <= raw_start {
        return None;
    }

    let start_ms = (raw_start - pre_pad_ms.max(0.0)).max(0.0);
    let end_ms = (raw_end + post_pad_ms.max(0.0)).min(audio_duration_ms);
    if end_ms > start_ms {
        Some((start_ms, end_ms))
    } else {
        None
    }
}

/// Slices `audio` cleanly to `[start_ms, end_ms]`, falling back to `audio` if bounds are invalid.
pub fn slice_decoded_audio_ms(audio: &DecodedAudio, start_ms: f32, end_ms: f32) -> DecodedAudio {
    let channels = usize::from(audio.channels.max(1));
    let total_frames = audio.samples.len() / channels;
    if audio.sample_rate == 0
        || total_frames == 0
        || !start_ms.is_finite()
        || !end_ms.is_finite()
        || end_ms <= start_ms
    {
        return audio.clone();
    }

    let rate = audio.sample_rate as f32;
    let start_frame = ((start_ms.max(0.0) / 1000.0) * rate).floor() as usize;
    let end_frame = ((end_ms.max(0.0) / 1000.0) * rate).ceil() as usize;
    let start_frame = start_frame.min(total_frames);
    let end_frame = end_frame.min(total_frames);

    if end_frame <= start_frame {
        return audio.clone();
    }

    DecodedAudio {
        samples: audio.samples[start_frame * channels..end_frame * channels].to_vec(),
        sample_rate: audio.sample_rate,
        channels: audio.channels,
    }
}

/// Decodes an audio file (`.mp3`, `.ogg`, `.wav`, `.flac`, `.m4a`, etc.) into interleaved `f32` PCM.
pub fn decode_audio_file(path: &Path) -> Result<DecodedAudio> {
    if !path.is_file() {
        bail!("Audio file does not exist at {}", path.display());
    }

    let file = File::open(path)
        .with_context(|| format!("Failed to open audio file at {}", path.display()))?;
    let source: Box<dyn MediaSource> = Box::new(file);
    let mss = MediaSourceStream::new(source, MediaSourceStreamOptions::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|value| value.to_str()) {
        hint.with_extension(ext);
    }

    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .with_context(|| format!("Unsupported or corrupt audio container in {}", path.display()))?;

    let track = format
        .default_track(TrackType::Audio)
        .with_context(|| format!("No playable audio track found in {}", path.display()))?;
    let track_id = track.id;
    let audio_params = track
        .codec_params
        .as_ref()
        .and_then(|params| params.audio())
        .with_context(|| format!("Missing audio codec parameters in {}", path.display()))?
        .clone();

    let mut sample_rate = audio_params.sample_rate.unwrap_or(0);
    let mut channels = audio_params
        .channels
        .as_ref()
        .map(|ch| ch.count() as u16)
        .unwrap_or(0);

    // Symphonia has no Opus decoder; use a pure-Rust one on the demuxed packets.
    if audio_params.codec == CODEC_ID_OPUS {
        let pre_skip = track.delay.unwrap_or(0) as usize;
        return decode_opus_packets(&mut *format, track_id, channels, pre_skip, path);
    }

    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&audio_params, &AudioDecoderOptions::default())
        .with_context(|| format!("Unsupported audio codec in {}", path.display()))?;

    let mut samples = Vec::new();
    let mut packet_samples = Vec::new();

    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(err) => {
                return Err(err).with_context(|| {
                    format!("Failed while reading audio packets from {}", path.display())
                });
            }
        };

        if packet.track_id != track_id {
            continue;
        }

        let decoded = decoder.decode(&packet).with_context(|| {
            format!("Failed while decoding audio frame in {}", path.display())
        })?;

        if sample_rate == 0 {
            sample_rate = decoded.spec().rate();
        }
        if channels == 0 {
            channels = decoded.spec().channels().count() as u16;
        }

        packet_samples.clear();
        decoded.copy_to_vec_interleaved::<f32>(&mut packet_samples);
        samples.extend_from_slice(&packet_samples);
    }

    if samples.is_empty() || sample_rate == 0 || channels == 0 {
        bail!("Audio file {} decoded to zero playable frames", path.display());
    }

    Ok(DecodedAudio {
        samples,
        sample_rate,
        channels,
    })
}

/// Decodes the Opus packets of an already-probed container into interleaved `f32` PCM at 48 kHz.
fn decode_opus_packets(
    format: &mut dyn FormatReader,
    track_id: u32,
    channels: u16,
    pre_skip_frames: usize,
    path: &Path,
) -> Result<DecodedAudio> {
    const OPUS_RATE: u32 = 48_000;
    /// 120 ms is the longest possible Opus packet.
    const MAX_FRAMES_PER_PACKET: usize = 5760;

    let channels = channels.clamp(1, 2);
    let mut decoder = OpusDecoder::new(OPUS_RATE, usize::from(channels))
        .map_err(|err| anyhow!("Failed to create Opus decoder for {}: {err}", path.display()))?;

    let mut pcm = vec![0.0_f32; MAX_FRAMES_PER_PACKET * usize::from(channels)];
    let mut samples = Vec::new();

    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(err) => {
                return Err(err).with_context(|| {
                    format!("Failed while reading audio packets from {}", path.display())
                });
            }
        };
        if packet.track_id != track_id {
            continue;
        }
        let frames = decoder
            .decode_float(&packet.data, &mut pcm, false)
            .map_err(|err| {
                anyhow!("Failed while decoding Opus frame in {}: {err}", path.display())
            })?;
        samples.extend_from_slice(&pcm[..frames * usize::from(channels)]);
    }

    let skip = (pre_skip_frames * usize::from(channels)).min(samples.len());
    samples.drain(..skip);

    if samples.is_empty() {
        bail!("Audio file {} decoded to zero playable frames", path.display());
    }
    Ok(DecodedAudio {
        samples,
        sample_rate: OPUS_RATE,
        channels,
    })
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;
    use std::fs;
    use std::path::PathBuf;

    use tempfile::TempDir;

    use super::*;

    fn write_test_wav(path: &Path, sample_rate: u32, duration_ms: u64, amplitude: f32) -> Result<()> {
        let total_frames = (u64::from(sample_rate) * duration_ms / 1000) as usize;
        let data_bytes_len = (total_frames * 2) as u32;
        let riff_size = 36_u32 + data_bytes_len;

        let mut bytes = Vec::with_capacity(44 + data_bytes_len as usize);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&riff_size.to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&sample_rate.to_le_bytes());
        bytes.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        bytes.extend_from_slice(&2_u16.to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_bytes_len.to_le_bytes());

        for frame in 0..total_frames {
            let t = frame as f32 / sample_rate as f32;
            let sample = (TAU * 440.0 * t).sin() * amplitude;
            let pcm = (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16;
            bytes.extend_from_slice(&pcm.to_le_bytes());
        }

        fs::write(path, bytes)?;
        Ok(())
    }

    #[test]
    fn decode_audio_file_reads_valid_wav_samples_and_duration() -> Result<()> {
        let dir = TempDir::new()?;
        let wav_path = dir.path().join("tone.wav");
        write_test_wav(&wav_path, 16_000, 350, 0.5)?;

        let decoded = decode_audio_file(&wav_path)?;
        assert_eq!(decoded.sample_rate, 16_000);
        assert_eq!(decoded.channels, 1);
        assert_eq!(decoded.duration_ms(), 350);
        assert!(!decoded.samples.is_empty());
        Ok(())
    }

    #[test]
    fn decode_audio_file_errors_cleanly_on_missing_and_corrupt_files() -> Result<()> {
        let dir = TempDir::new()?;
        let missing = PathBuf::from(dir.path()).join("missing.wav");
        assert!(decode_audio_file(&missing).is_err());

        let corrupt = dir.path().join("corrupt.mp3");
        fs::write(&corrupt, b"definitely not valid audio bytes")?;
        assert!(decode_audio_file(&corrupt).is_err());
        Ok(())
    }

    #[test]
    fn mora_slice_window_and_audio_slicing_respect_padding_and_clamping() {
        let make_span = |kana: &str, start_ms: f32, end_ms: f32| MoraTimeSpan {
            kana: kana.to_string(),
            start_ms,
            end_ms,
            nucleus_start_ms: start_ms + 10.0,
            nucleus_end_ms: end_ms - 10.0,
            start_frame: 0,
            end_frame: 1,
            total_frames: 10,
        };
        let spans = vec![
            make_span("き", 100.0, 220.0),
            make_span("の", 220.0, 340.0),
            make_span("う", 340.0, 440.0),
            make_span("さ", 500.0, 620.0),
            make_span("く", 620.0, 740.0),
            make_span("ら", 740.0, 860.0),
            make_span("が", 860.0, 980.0),
            make_span("さ", 1050.0, 1180.0),
        ];

        // Mora range 3..7 covers さくらが (500ms..980ms); +/- 150/250ms = 350ms..1230ms.
        let (start_ms, end_ms) = compute_mora_slice_window_ms(
            &spans,
            (3, 7),
            2000.0,
            WORD_PARTICLE_PRE_PAD_MS,
            WORD_PARTICLE_POST_PAD_MS,
        )
        .expect("valid mora slice window");
        assert!((start_ms - 350.0).abs() < 1e-4);
        assert!((end_ms - 1230.0).abs() < 1e-4);

        // Edge clamping to [0.0, duration_ms].
        let (edge_start, edge_end) = compute_mora_slice_window_ms(
            &spans,
            (0, 8),
            1200.0,
            WORD_PARTICLE_PRE_PAD_MS,
            WORD_PARTICLE_POST_PAD_MS,
        )
        .expect("clamped slice window");
        assert!((edge_start - 0.0).abs() < 1e-4);
        assert!((edge_end - 1200.0).abs() < 1e-4);

        // Out-of-bounds range falls back cleanly to None.
        assert!(compute_mora_slice_window_ms(&spans, (5, 20), 2000.0, 150.0, 250.0).is_none());

        // Stereo interleaved PCM slice matches expected frame count.
        let audio = DecodedAudio {
            samples: vec![0.25_f32; 16_000 * 2 * 2], // 2.0s stereo 16 kHz
            sample_rate: 16_000,
            channels: 2,
        };
        let sliced = slice_decoded_audio_ms(&audio, start_ms, end_ms);
        let expected_ms = (end_ms - start_ms).round() as u64;
        assert!((sliced.duration_ms() as i64 - expected_ms as i64).abs() <= 2);
        assert_eq!(sliced.channels, 2);

        // Invalid range falls back gracefully to original buffer.
        let fallback = slice_decoded_audio_ms(&audio, 500.0, 400.0);
        assert_eq!(fallback.samples.len(), audio.samples.len());
    }
}
