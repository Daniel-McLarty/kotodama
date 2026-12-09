// SPDX-License-Identifier: MPL-2.0

use std::num::NonZero;
use std::path::Path;
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread;

use anyhow::{Context, Result, bail};
pub use kotodama_core::audio::decode::decode_audio_file;
use kotodama_core::audio::dsp::time_stretch_preserve_pitch;
use kotodama_core::models::{DecodedAudio, PlaybackSpeed};
use rodio::buffer::SamplesBuffer;
use rodio::{ChannelCount, DeviceSinkBuilder, MixerDeviceSink, Player, SampleRate};

struct PlaybackJob {
    decoded: DecodedAudio,
    reply_tx: Sender<Result<()>>,
}

static PLAYBACK_WORKER: OnceLock<Mutex<Sender<PlaybackJob>>> = OnceLock::new();

fn validate_playback_params(decoded: &DecodedAudio) -> Result<(ChannelCount, SampleRate)> {
    let channels = NonZero::new(decoded.channels)
        .context("Decoded audio reported an invalid 0 channel count")?;
    let sample_rate = NonZero::new(decoded.sample_rate)
        .context("Decoded audio reported an invalid 0 Hz sample rate")?;
    Ok((channels, sample_rate))
}

fn playback_worker_sender() -> Result<&'static Mutex<Sender<PlaybackJob>>> {
    if let Some(sender) = PLAYBACK_WORKER.get() {
        return Ok(sender);
    }

    let (tx, rx) = mpsc::channel::<PlaybackJob>();
    thread::Builder::new()
        .name("kotodama-audio-playback".to_string())
        .spawn(move || {
            let mut device_sink: Option<MixerDeviceSink> = None;

            while let Ok(job) = rx.recv() {
                let result = play_on_persistent_sink(&mut device_sink, job.decoded);
                let _ = job.reply_tx.send(result);
            }
        })
        .context("Failed to spawn audio playback worker thread")?;

    let _ = PLAYBACK_WORKER.set(Mutex::new(tx));
    PLAYBACK_WORKER
        .get()
        .context("Audio playback worker failed to initialize")
}

fn play_on_persistent_sink(
    device_sink: &mut Option<MixerDeviceSink>,
    decoded: DecodedAudio,
) -> Result<()> {
    let (channels, sample_rate) = validate_playback_params(&decoded)?;

    if device_sink.is_none() {
        let mut opened = DeviceSinkBuilder::open_default_sink()
            .context("No audio output device is available for playback")?;
        opened.log_on_drop(false);
        *device_sink = Some(opened);
    }

    let Some(sink) = device_sink.as_ref() else {
        *device_sink = None;
        bail!("Audio output device could not be initialized");
    };

    let player = Player::connect_new(sink.mixer());
    let buffer = SamplesBuffer::new(channels, sample_rate, decoded.samples);
    player.append(buffer);
    player.sleep_until_end();
    if player.empty() {
        Ok(())
    } else {
        *device_sink = None;
        bail!("Audio output device disconnected during playback")
    }
}

/// Plays an in-memory [`DecodedAudio`] buffer at the requested [`PlaybackSpeed`] on the persistent output sink.
pub fn play_decoded_audio(decoded: DecodedAudio, speed: PlaybackSpeed) -> Result<()> {
    let stretched = match speed {
        PlaybackSpeed::Normal => decoded,
        PlaybackSpeed::Slow => time_stretch_preserve_pitch(&decoded, speed)?,
    };
    let _ = validate_playback_params(&stretched)?;

    let (reply_tx, reply_rx) = mpsc::channel();
    let job = PlaybackJob {
        decoded: stretched,
        reply_tx,
    };

    {
        let sender_lock = playback_worker_sender()?;
        let sender = sender_lock
            .lock()
            .map_err(|_| anyhow::anyhow!("Audio playback worker mutex was poisoned"))?;
        sender
            .send(job)
            .map_err(|_| anyhow::anyhow!("Audio playback worker stopped unexpectedly"))?;
    }

    reply_rx
        .recv()
        .context("Audio playback worker disconnected before finishing playback")?
}

/// Decodes and plays an audio clip at the specified [`PlaybackSpeed`] until completion.
pub fn play_audio_file_at_speed(path: &Path, speed: PlaybackSpeed) -> Result<()> {
    let decoded = decode_audio_file(path)?;
    play_decoded_audio(decoded, speed)
}

/// Plays the native reference clip, pauses 300ms, and then plays the user's recorded take
/// for immediate A/B contrast on failed production takes.
pub fn play_ab_comparison(
    native: DecodedAudio,
    user_take: DecodedAudio,
    speed: PlaybackSpeed,
) -> Result<()> {
    play_decoded_audio(native, speed)?;
    std::thread::sleep(std::time::Duration::from_millis(300));
    play_decoded_audio(user_take, PlaybackSpeed::Normal)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_playback_params_rejects_zero_rate_or_channels() -> Result<()> {
        let valid = DecodedAudio {
            samples: vec![0.0; 16],
            sample_rate: 16_000,
            channels: 1,
        };
        let (ch, sr) = validate_playback_params(&valid)?;
        assert_eq!(ch.get(), 1);
        assert_eq!(sr.get(), 16_000);

        let zero_rate = DecodedAudio {
            samples: vec![0.0; 16],
            sample_rate: 0,
            channels: 1,
        };
        assert!(validate_playback_params(&zero_rate).is_err());

        let zero_channels = DecodedAudio {
            samples: vec![0.0; 16],
            sample_rate: 16_000,
            channels: 0,
        };
        assert!(validate_playback_params(&zero_channels).is_err());
        Ok(())
    }
}
