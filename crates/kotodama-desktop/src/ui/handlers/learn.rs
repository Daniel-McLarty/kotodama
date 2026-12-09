// SPDX-License-Identifier: MPL-2.0

use std::ops::ControlFlow;

use iced::Task;

use crate::audio::playback;
use kotodama_core::anki::validator;
use kotodama_core::learn::{find_mora_entry, mora_entries_by_category};

use crate::ui::messages::Message;
use crate::ui::state::{KotodamaApp, run_blocking};

impl KotodamaApp {
    pub(crate) fn handle_learn_message(&mut self, message: Message) -> ControlFlow<Task<Message>, Message> {
        match message {
            Message::SelectLearnSubTab(sub_tab) => {
                self.learn_sub_tab = sub_tab;
                ControlFlow::Break(Task::none())
            }
            Message::SelectLearnLesson(lesson_id) => {
                self.selected_lesson_id = lesson_id;
                self.learn_sub_tab = crate::ui::learn::LearnSubTab::MicroLessons;
                ControlFlow::Break(Task::none())
            }
            Message::SelectLearnMoraCategory(category) => {
                self.selected_mora_category = category;
                let belongs = find_mora_entry(self.selected_mora_kana)
                    .is_some_and(|entry| entry.category == category);
                if !belongs
                    && let Some(first) = mora_entries_by_category(category).first()
                {
                    self.selected_mora_kana = first.kana;
                }
                ControlFlow::Break(Task::none())
            }
            Message::SelectLearnMora(kana) => {
                self.selected_mora_kana = kana;
                ControlFlow::Break(Task::none())
            }
            Message::PlayLearnExampleAudio(filename) => {
                ControlFlow::Break(self.handle_play_learn_example_audio(filename))
            }
            Message::LearnExamplePlaybackFinished(result) => {
                self.is_playing_learn_audio = false;
                if let Err(err) = result {
                    self.report_error_message(
                        "Deck Example Playback Failed",
                        err,
                        Some("Check your audio output device and Anki media folder.".to_string()),
                    );
                }
                ControlFlow::Break(Task::none())
            }
            other => ControlFlow::Continue(other),
        }
    }

    fn handle_play_learn_example_audio(&mut self, filename: String) -> Task<Message> {
        let Some(media_dir) = self
            .deck_workspace
            .active_deck
            .as_ref()
            .and_then(|deck| deck.source.resolved_media_dir())
        else {
            self.report_warning(
                "Media Folder Not Configured",
                "Could not locate your Anki collection.media folder.",
                Some("Configure or re-sync your deck in Settings.".to_string()),
            );
            return Task::none();
        };

        let Some(audio_path) = validator::resolve_media_path(&media_dir, &filename) else {
            self.report_warning(
                "Example Audio Missing",
                format!("Could not find audio file '{filename}' in collection.media."),
                None,
            );
            return Task::none();
        };

        self.is_playing_learn_audio = true;
        let speed = self.settings.playback_speed;
        Task::perform(
            run_blocking(move || playback::play_audio_file_at_speed(&audio_path, speed)),
            Message::LearnExamplePlaybackFinished,
        )
    }
}
