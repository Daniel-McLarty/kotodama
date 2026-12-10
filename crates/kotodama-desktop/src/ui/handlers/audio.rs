// SPDX-License-Identifier: MPL-2.0

use std::ops::ControlFlow;
use std::time::Instant;

use iced::Task;

use crate::audio::capture::{self, MicMonitorHandle, RecordingSession};
use crate::audio::playback;
use kotodama_core::models::{
    DEFAULT_MIC_INPUT_GAIN, MAX_MIC_INPUT_GAIN, MIN_MIC_INPUT_GAIN, MicLevelSnapshot, NavTab,
    VadConfig,
};
use crate::ui::messages::Message;
use crate::ui::practice::LessonStep;
use crate::ui::state::{KotodamaApp, SYSTEM_DEFAULT_MIC_OPTION, run_blocking};

impl KotodamaApp {
    pub(crate) fn handle_audio_message(
        &mut self,
        message: Message,
    ) -> ControlFlow<Task<Message>, Message> {
        match message {
            Message::RefreshInputDevices => {
                return ControlFlow::Break(Task::perform(
                    run_blocking(capture::list_input_devices),
                    Message::InputDevicesLoaded,
                ));
            }
            Message::InputDevicesLoaded(result) => match result {
                Ok(devices) => {
                    self.input_devices = devices;
                }
                Err(err_msg) => {
                    self.report_error_message(
                        "Microphone Detection Failed",
                        err_msg,
                        Some("Connect a microphone and click Refresh Mics.".to_string()),
                    );
                }
            },
            Message::SelectInputDevice(choice) => {
                let preferred = if choice == SYSTEM_DEFAULT_MIC_OPTION {
                    None
                } else {
                    Some(choice)
                };
                self.settings.preferred_input_device = preferred;
                self.persist_settings();

                if self.mic_monitor.is_some() {
                    self.mic_monitor = None;
                    self.mic_level = MicLevelSnapshot::default();
                    match MicMonitorHandle::start(
                        self.settings.preferred_input_device.as_deref(),
                        self.settings.vad_rms_threshold,
                        self.settings.mic_input_gain,
                    ) {
                        Ok(handle) => {
                            self.mic_monitor = Some(handle);
                        }
                        Err(err) => {
                            self.report_error(
                                "Microphone Unavailable",
                                &err,
                                Some("Pick System Default or click Refresh Mics.".to_string()),
                            );
                        }
                    }
                }
            }
            Message::SetVadRmsThreshold(value) => {
                let clamped = value.clamp(0.005, 0.15);
                self.settings.vad_rms_threshold = clamped;
                if let Some(monitor) = &self.mic_monitor {
                    monitor.set_vad_threshold(clamped);
                }
                self.persist_settings();
            }
            Message::SetMicInputGain(gain) => {
                let clamped = if gain.is_finite() {
                    gain.clamp(MIN_MIC_INPUT_GAIN, MAX_MIC_INPUT_GAIN)
                } else {
                    DEFAULT_MIC_INPUT_GAIN
                };
                self.settings.mic_input_gain = clamped;
                if let Some(monitor) = &self.mic_monitor {
                    monitor.set_input_gain(clamped);
                }
                self.persist_settings();
            }
            Message::ResetMicInputGain => {
                return ControlFlow::Break(
                    self.update(Message::SetMicInputGain(DEFAULT_MIC_INPUT_GAIN)),
                );
            }
            Message::SetVadSilenceMs(ms) => {
                self.settings.vad_silence_ms = ms;
                self.persist_settings();
            }
            Message::ToggleMicCalibration => {
                if let Some(session) = self.mic_recording.take() {
                    drop(session);
                }
                if let Some(mut monitor) = self.mic_monitor.take() {
                    monitor.stop();
                    self.mic_level = MicLevelSnapshot::default();
                } else {
                    match MicMonitorHandle::start(
                        self.settings.preferred_input_device.as_deref(),
                        self.settings.vad_rms_threshold,
                        self.settings.mic_input_gain,
                    ) {
                        Ok(handle) => {
                            self.mic_level = handle.snapshot();
                            self.mic_monitor = Some(handle);
                        }
                        Err(err) => {
                            self.report_error(
                                "Could Not Start Mic Calibration",
                                &err,
                                Some("Verify your microphone is plugged in and permissions allow audio capture.".to_string()),
                            );
                        }
                    }
                }
            }
            Message::MicMonitorTick => {
                if let Some(session) = self.mic_recording.as_ref() {
                    self.mic_level = session.snapshot();
                    if let Some(err_msg) = session.take_error() {
                        self.mic_recording = None;
                        self.mic_level = MicLevelSnapshot::default();
                        self.report_error_message(
                            "Microphone Stream Interrupted",
                            err_msg,
                            Some("Check your microphone connection and try again.".to_string()),
                        );
                    } else if session.is_finished()
                        && let Some(finished_session) = self.mic_recording.take()
                    {
                        self.finalize_test_recording(finished_session);
                    }
                } else if let Some(monitor) = self.mic_monitor.as_ref() {
                    self.mic_level = monitor.snapshot();
                    if let Some(err_msg) = monitor.take_error() {
                        self.mic_monitor = None;
                        self.mic_level = MicLevelSnapshot::default();
                        self.report_error_message(
                            "Microphone Monitor Interrupted",
                            err_msg,
                            Some("Reconnect your microphone or switch input devices.".to_string()),
                        );
                    }
                }

                if !self.practice_state.is_speaking_step() {
                    if let Some(session) = self.practice_recording.take() {
                        drop(session);
                        self.practice_mic_level = MicLevelSnapshot::default();
                    }
                } else if let Some(session) = self.practice_recording.as_ref() {
                    self.practice_mic_level = session.snapshot();
                    if let Some(err_msg) = session.take_error() {
                        self.practice_recording = None;
                        self.practice_mic_level = MicLevelSnapshot::default();
                        self.report_error_message(
                            "Practice Microphone Interrupted",
                            err_msg,
                            Some("Check your microphone connection and press R to record again.".to_string()),
                        );
                    } else if session.is_finished()
                        && let Some(finished_session) = self.practice_recording.take()
                    {
                        return ControlFlow::Break(self.finalize_practice_recording(finished_session));
                    }
                }

                let countdown_finished = self
                    .practice_state
                    .active_step_mut()
                    .and_then(LessonStep::speaking_mut)
                    .is_some_and(|speaking| speaking.advance_countdown(Instant::now()));
                if countdown_finished
                    && self.active_tab == NavTab::Practice
                    && self.practice_state.is_speaking_step()
                    && self.practice_recording.is_none()
                {
                    self.start_practice_recording();
                }
            }
            Message::ToggleTestRecording => {
                if let Some(mut monitor) = self.mic_monitor.take() {
                    monitor.stop();
                }
                if let Some(session) = self.mic_recording.take() {
                    self.finalize_test_recording(session);
                } else {
                    let vad_config = VadConfig::from_settings(&self.settings);
                    match RecordingSession::start(
                        self.settings.preferred_input_device.as_deref(),
                        vad_config,
                    ) {
                        Ok(session) => {
                            self.mic_level = session.snapshot();
                            self.mic_recording = Some(session);
                        }
                        Err(err) => {
                            self.report_error(
                                "Could Not Start Test Recording",
                                &err,
                                Some("Check your microphone selection in Settings and try again.".to_string()),
                            );
                        }
                    }
                }
            }
            Message::PlayTestTake => {
                let Some(take) = self.last_test_take.as_ref() else {
                    self.report_warning(
                        "No Test Recording Yet",
                        "Record a short test clip first to preview playback.",
                        None,
                    );
                    return ControlFlow::Break(Task::none());
                };
                let audio = take.playable_audio().clone();
                if audio.samples.is_empty() {
                    self.report_warning(
                        "Empty Test Recording",
                        "The recorded clip contained zero audio samples.",
                        Some("Try speaking a little louder or lower the speech detection slider in Settings.".to_string()),
                    );
                    return ControlFlow::Break(Task::none());
                }
                let speed = self.settings.playback_speed;
                self.is_playing_test_take = true;
                return ControlFlow::Break(Task::perform(
                    run_blocking(move || playback::play_decoded_audio(audio, speed)),
                    Message::TestTakePlaybackFinished,
                ));
            }
            Message::TestTakePlaybackFinished(result) => {
                self.is_playing_test_take = false;
                if let Err(err_msg) = result {
                    self.report_error_message(
                        "Test Playback Failed",
                        err_msg,
                        Some("Verify your output speaker or headphone device is connected.".to_string()),
                    );
                }
            }
            other => return ControlFlow::Continue(other),
        }
        ControlFlow::Break(Task::none())
    }

    pub(crate) fn stop_mic_activity(&mut self) {
        if let Some(mut monitor) = self.mic_monitor.take() {
            monitor.stop();
        }
        if let Some(session) = self.mic_recording.take() {
            drop(session);
        }
        self.mic_level = MicLevelSnapshot::default();
    }

    fn finalize_test_recording(&mut self, session: RecordingSession) {
        self.mic_level = MicLevelSnapshot::default();
        match session.finish() {
            Ok(take) => {
                if !take.speech_detected {
                    self.report_warning(
                        "Couldn't Hear Speech",
                        "Couldn't hear speech — try speaking a little louder.",
                        Some("You can also lower the speech detection slider in Settings.".to_string()),
                    );
                }
                self.last_test_take = Some(take);
            }
            Err(err) => {
                self.report_error(
                    "Test Recording Failed",
                    &err,
                    Some("Check your microphone connection and try recording again.".to_string()),
                );
            }
        }
    }
}
