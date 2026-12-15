// SPDX-License-Identifier: MPL-2.0

mod complete;
mod contour;
mod lesson;
mod lobby;
mod speaking;
pub mod state;

pub use contour::PitchContourTimingMode;
pub use state::{LessonStep, PracticePhase, PracticeState};

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers, key};
use iced::widget::{button, column, container, progress_bar, row, space, text};
use iced::{Alignment, Color, Element, Length};

use kotodama_core::models::{
    AppSettings, DailyLessonPlan, DailyStreak, LearnerSkillProfile, LearningStage,
    PhonemeModelStatus, PracticeDeckStatus, PracticeMicViewState, PracticeShortcutAction,
    ResolvedTheme,
};

use crate::ui::Message;
use crate::ui::theme::{self, ThemeTokens};

/// Borrowed inputs required to render the Practice view.
pub struct PracticeViewContext<'a> {
    pub state: &'a PracticeState,
    pub settings: &'a AppSettings,
    pub streak: &'a DailyStreak,
    pub deck_info: PracticeDeckStatus,
    pub mic_state: PracticeMicViewState,
    pub phoneme_model_status: &'a PhonemeModelStatus,
    pub skill_profile: &'a LearnerSkillProfile,
    pub daily_lesson: Option<&'a DailyLessonPlan>,
    pub is_deck_processing: bool,
    pub resolved_theme: ResolvedTheme,
}

/// Renders the Practice view according to the active [`PracticePhase`] and [`LessonStep`].
pub fn view<'a>(ctx: PracticeViewContext<'a>) -> Element<'a, Message> {
    let colors = theme::tokens(ctx.resolved_theme);
    match &ctx.state.phase {
        PracticePhase::Lobby => lobby::render_lobby(&ctx, colors),
        PracticePhase::InLesson(step) => match step.as_ref() {
            LessonStep::LessonComplete(summary) => {
                complete::render_lesson_complete(summary, ctx.streak, ctx.skill_profile, colors)
            }
            LessonStep::Teaching(teaching) => {
                let Some(block) = ctx.state.current_lesson_block() else {
                    return lobby::render_lobby(&ctx, colors);
                };
                let Some(item) = ctx.state.current_lesson_item() else {
                    return lobby::render_lobby(&ctx, colors);
                };
                lesson::render_teaching_step(
                    ctx.state,
                    teaching,
                    block,
                    item,
                    ctx.settings.playback_speed,
                    ctx.resolved_theme,
                    colors,
                )
            }
            LessonStep::ListeningQuiz(quiz) => {
                let Some(block) = ctx.state.current_lesson_block() else {
                    return lobby::render_lobby(&ctx, colors);
                };
                let Some(item) = ctx.state.current_lesson_item() else {
                    return lobby::render_lobby(&ctx, colors);
                };
                lesson::render_listening_quiz_step(
                    ctx.state,
                    quiz,
                    block,
                    item,
                    ctx.settings.playback_speed,
                    ctx.resolved_theme,
                    colors,
                )
            }
            LessonStep::SpeakingWarmup(speaking_state)
            | LessonStep::SpeakingDrill(speaking_state) => {
                let Some(block) = ctx.state.current_lesson_block() else {
                    return lobby::render_lobby(&ctx, colors);
                };
                let Some(item) = ctx.state.current_lesson_item() else {
                    return lobby::render_lobby(&ctx, colors);
                };
                speaking::render_speaking_step(&ctx, speaking_state, block, item, colors)
            }
        },
    }
}

/// Renders the visible 3-stage Learning Path bar shared across Practice Lobby, Lesson Complete, and Dashboard.
pub fn render_learning_path_bar<'a>(
    profile: &'a LearnerSkillProfile,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let current = profile.current_learning_stage();
    let unlocked_speaking = profile.is_production_unlocked();

    let mut stages_row = row![].spacing(10).align_y(Alignment::Center);
    for stage in LearningStage::ALL {
        let is_current = stage == current;
        let is_done = stage.number() < current.number();
        let is_locked = stage != LearningStage::PitchListening && !unlocked_speaking;

        let (status_label, fg, bg, border) = if is_done {
            ("Done", colors.sage, colors.sage_soft, colors.sage)
        } else if is_current {
            ("Current", colors.coral_text, colors.coral_soft, colors.coral)
        } else if is_locked {
            ("Locked", colors.text_muted, colors.card_muted, colors.border)
        } else {
            ("Available", colors.sage, colors.card_muted, colors.border)
        };

        stages_row = stages_row.push(
            container(
                column![
                    row![
                        text(format!("{}. {}", stage.number(), stage.title()))
                            .size(14)
                            .color(colors.text_primary),
                        space().width(Length::Fill),
                        container(text(status_label).size(11).color(fg))
                            .padding([3, 8])
                            .style(theme::badge_style(bg, border)),
                    ]
                    .align_y(Alignment::Center),
                    text(stage.description()).size(12).color(colors.text_muted),
                ]
                .spacing(6),
            )
            .width(Length::Fill)
            .padding(12)
            .style(theme::badge_style(
                if is_current { bg } else { colors.card_muted },
                border,
            )),
        );
    }

    container(
        column![
            row![
                text("Your Learning Path")
                    .size(17)
                    .color(colors.text_primary),
                space().width(Length::Fill),
                text(format!("Stage {} of 3", current.number()))
                    .size(12)
                    .color(colors.coral_text),
            ]
            .align_y(Alignment::Center),
            stages_row,
            text(profile.next_stage_unlock_hint())
                .size(13)
                .color(colors.text_muted),
        ]
        .spacing(12),
    )
    .width(Length::Fill)
    .padding(18)
    .style(theme::card_style)
    .into()
}

pub(super) fn render_phoneme_model_banner<'a>(
    status: &'a PhonemeModelStatus,
    colors: &'static ThemeTokens,
) -> Option<Element<'a, Message>> {
    match status {
        PhonemeModelStatus::Ready { .. } => None,
        PhonemeModelStatus::Downloading(progress) => {
            let downloaded_mb = progress.bytes_downloaded as f64 / (1024.0 * 1024.0);
            let total_label = progress
                .total_bytes
                .map(|t| format!("{:.1} MB", t as f64 / (1024.0 * 1024.0)))
                .unwrap_or_else(|| "~63 MB".to_string());
            Some(
                container(
                    column![
                        row![
                            text(format!(
                                "Downloading Japanese Speech Model ({downloaded_mb:.1} / {total_label})"
                            ))
                            .size(13)
                            .color(colors.text_primary),
                            space().width(Length::Fill),
                            text(format!("{:.0}%", progress.progress_ratio() * 100.0))
                                .size(12)
                                .color(colors.amber),
                            button(text("Cancel").size(12))
                                .padding([4, 10])
                                .style(theme::secondary_button_style)
                                .on_press(Message::CancelPhonemeModelDownload),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                        progress_bar(0.0..=1.0, progress.progress_ratio())
                            .length(Length::Fill)
                            .girth(8)
                            .style(theme::progress_bar_style(colors.amber)),
                    ]
                    .spacing(8),
                )
                .width(Length::Fill)
                .padding([12, 16])
                .style(theme::card_style)
                .into(),
            )
        }
        PhonemeModelStatus::NotDownloaded => Some(
            container(
                row![
                    text("Japanese speech model (~63 MB) not downloaded yet — needed for mora clarity grading.")
                        .size(13)
                        .color(colors.text_primary)
                        .width(Length::Fill),
                    button(text("Download Model").size(13))
                        .padding([6, 14])
                        .style(theme::primary_button_style)
                        .on_press(Message::DownloadPhonemeModel),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([12, 16])
            .style(theme::gigo_banner_style)
            .into(),
        ),
        PhonemeModelStatus::Error {
            message,
            is_offline,
        } => {
            let headline = if *is_offline {
                "Offline: Speech model unavailable (Pitch Listening and pitch curve checks still work offline)."
            } else {
                "Speech model error:"
            };
            Some(
                container(
                    row![
                        column![
                            text(headline).size(13).color(colors.danger),
                            text(message).size(12).color(colors.text_muted),
                        ]
                        .spacing(2)
                        .width(Length::Fill),
                        button(text("Retry Download").size(13))
                            .padding([6, 14])
                            .style(theme::primary_button_style)
                            .on_press(Message::DownloadPhonemeModel),
                    ]
                    .spacing(12)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([12, 16])
                .style(theme::gigo_banner_style)
                .into(),
            )
        }
    }
}

/// Maps an Iced keyboard press to a logical [`PracticeShortcutAction`], supporting IME layouts via physical keys.
pub fn map_key_to_shortcut(
    key: &Key,
    physical_key: key::Physical,
    modifiers: Modifiers,
) -> Option<PracticeShortcutAction> {
    if modifiers.control() || modifiers.alt() || modifiers.logo() {
        return None;
    }

    match key {
        Key::Named(Named::Space) => Some(PracticeShortcutAction::PlayReference),
        Key::Named(Named::Enter) => Some(PracticeShortcutAction::ContinueStep),
        Key::Named(Named::Escape) => Some(PracticeShortcutAction::CancelActive),
        _ => match key.to_latin(physical_key).map(|ch| ch.to_ascii_lowercase()) {
            Some('r') => Some(PracticeShortcutAction::ToggleRecord),
            Some('t') => Some(PracticeShortcutAction::PlayUserTake),
            Some('b') => Some(PracticeShortcutAction::ToggleBlindMode),
            Some('s') => Some(PracticeShortcutAction::TogglePlaybackSpeed),
            Some('1') => Some(PracticeShortcutAction::SelectChoice(0)),
            Some('2') => Some(PracticeShortcutAction::SelectChoice(1)),
            Some('3') => Some(PracticeShortcutAction::SelectChoice(2)),
            Some('4') => Some(PracticeShortcutAction::SelectChoice(3)),
            _ => None,
        },
    }
}

pub(super) fn metric_pill<'a>(
    label: &'a str,
    value: String,
    value_color: Color,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    container(
        column![
            text(label).size(12).color(colors.text_muted),
            text(value).size(18).color(value_color),
        ]
        .spacing(4),
    )
    .width(Length::Fill)
    .padding(12)
    .style(theme::muted_card_style)
    .into()
}

pub(super) fn shortcut_chip<'a>(
    key: &'a str,
    action: &'a str,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    container(
        column![
            text(key).size(14).color(colors.coral_text),
            text(action).size(12).color(colors.text_muted),
        ]
        .spacing(4),
    )
    .width(Length::Fill)
    .padding(12)
    .style(theme::muted_card_style)
    .into()
}

pub(super) fn plural_word<'a>(count: usize, singular: &'a str, plural: &'a str) -> &'a str {
    if count == 1 { singular } else { plural }
}

pub(super) fn format_elapsed_mm_ss(elapsed_ms: u64) -> String {
    let total_secs = elapsed_ms / 1000;
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    format!("{mins:02}:{secs:02}")
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use iced::Rectangle;
    use iced::keyboard::key::{Code, Physical};

    use super::contour::{
        PitchContourTimingMode, compute_semitone_bounds, map_contour_points,
        map_contour_points_on_timeline,
    };
    use super::speaking::render_pitch_panel;
    use super::state::SpeakingStepState;
    use super::*;
    use kotodama_core::models::{
        AccentDropDiagnosis, CombinedScoreBreakdown, FsrsRating, LessonBlockKind, LessonItem,
        MoraPitchAnalysis, MoraPitchComparison, PitchAnalysis, PitchLevel, PitchTransition,
        PracticeEvaluationResult, PracticeMode, PracticeTargetClip, SkillKey,
    };

    #[test]
    fn keyboard_shortcut_mapper_handles_keys_ime_fallbacks_and_modifiers() {
        let none = Modifiers::empty();
        assert_eq!(
            map_key_to_shortcut(&Key::Named(Named::Space), Physical::Code(Code::Space), none),
            Some(PracticeShortcutAction::PlayReference)
        );
        assert_eq!(
            map_key_to_shortcut(&Key::Named(Named::Enter), Physical::Code(Code::Enter), none),
            Some(PracticeShortcutAction::ContinueStep)
        );
        assert_eq!(
            map_key_to_shortcut(&Key::Named(Named::Escape), Physical::Code(Code::Escape), none),
            Some(PracticeShortcutAction::CancelActive)
        );
        assert_eq!(
            map_key_to_shortcut(
                &Key::Character("R".into()),
                Physical::Code(Code::KeyR),
                Modifiers::SHIFT
            ),
            Some(PracticeShortcutAction::ToggleRecord)
        );
        assert_eq!(
            map_key_to_shortcut(
                &Key::Character("あ".into()),
                Physical::Code(Code::KeyT),
                none
            ),
            Some(PracticeShortcutAction::PlayUserTake)
        );
        assert_eq!(
            map_key_to_shortcut(
                &Key::Character("b".into()),
                Physical::Code(Code::KeyB),
                none
            ),
            Some(PracticeShortcutAction::ToggleBlindMode)
        );
        assert_eq!(
            map_key_to_shortcut(
                &Key::Character("s".into()),
                Physical::Code(Code::KeyS),
                none
            ),
            Some(PracticeShortcutAction::TogglePlaybackSpeed)
        );
        assert_eq!(
            map_key_to_shortcut(
                &Key::Character("1".into()),
                Physical::Code(Code::Digit1),
                none
            ),
            Some(PracticeShortcutAction::SelectChoice(0))
        );
        assert_eq!(
            map_key_to_shortcut(
                &Key::Character("4".into()),
                Physical::Code(Code::Digit4),
                none
            ),
            Some(PracticeShortcutAction::SelectChoice(3))
        );
        assert_eq!(
            map_key_to_shortcut(
                &Key::Character("r".into()),
                Physical::Code(Code::KeyR),
                Modifiers::CTRL
            ),
            None
        );
    }

    #[test]
    fn semitone_bounds_and_contour_point_mapping_split_unvoiced_gaps() {
        assert_eq!(compute_semitone_bounds(&[], &[]), (-6.0, 6.0));

        let reference = vec![Some(-2.0), Some(4.0), None, Some(8.2)];
        let user = vec![Some(-8.3), None, Some(1.5)];
        let (min_st, max_st) = compute_semitone_bounds(&reference, &user);
        assert!(min_st <= -9.0);
        assert!(max_st >= 9.0);

        let plot = Rectangle {
            x: 10.0,
            y: 20.0,
            width: 100.0,
            height: 80.0,
        };
        let segments = map_contour_points(&reference, plot, -10.0, 10.0);
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].len(), 2);
        assert_eq!(segments[1].len(), 1);
        assert!((segments[0][0].x - 10.0).abs() < 1e-4);
        assert!((segments[1][0].x - 110.0).abs() < 1e-4);
        assert!(segments[0][1].y < segments[0][0].y);
    }

    #[test]
    fn pitch_panel_renders_with_and_without_mora_pitch_across_themes() -> anyhow::Result<()> {
        let card = kotodama_core::models::AnkiCard {
            card_id: 11,
            note_id: 110,
            deck_name: "Core 2k".to_string(),
            word: "心".to_string(),
            kana: "こころ".to_string(),
            sentence: None,
            sentence_kana: None,
            word_audio: "kokoro.mp3".to_string(),
            word_audio_sha256: None,
            sentence_audio: None,
            sentence_audio_sha256: None,
            anki_queue: kotodama_core::models::AnkiCard::LEARNED_QUEUE,
            audio_issues: Vec::new(),
            last_pitch_error_percent: None,
            phonetic_profile: None,
        };
        let item = LessonItem {
            card,
            target_clip: PracticeTargetClip::Word,
            target_skill: SkillKey::ProductionNakadaka,
            perception: None,
            teaching: None,
            audio_slice_ms: None,
            phrase_slice: None,
        };
        let mut step = SpeakingStepState::from_item(&item, LessonBlockKind::BlockedProduction, false);

        let base = PitchAnalysis::new(
            vec![Some(-1.0), Some(1.0), Some(-1.0)],
            vec![Some(-1.0), Some(-0.5), Some(-0.5)],
            0.42,
            19.1,
            190.0,
            145.0,
            Utc::now(),
        )?;

        for mora_pitch in [
            None,
            Some(MoraPitchAnalysis {
                morae: vec![
                    MoraPitchComparison {
                        mora_index: 0,
                        kana: "こ".to_string(),
                        reference_median_z: Some(-0.9),
                        user_median_z: Some(-0.8),
                        reference_median_semitones: Some(-1.5),
                        user_median_semitones: Some(-1.2),
                        reference_transition: PitchTransition::Start,
                        user_transition: PitchTransition::Start,
                        canonical_pitch: Some(PitchLevel::Low),
                        reference_pitch: Some(PitchLevel::Low),
                        user_pitch: Some(PitchLevel::Low),
                        transition_matched: true,
                        note: None,
                    },
                    MoraPitchComparison {
                        mora_index: 1,
                        kana: "こ".to_string(),
                        reference_median_z: Some(1.1),
                        user_median_z: Some(-1.2),
                        reference_median_semitones: Some(2.0),
                        user_median_semitones: Some(-1.8),
                        reference_transition: PitchTransition::Rise,
                        user_transition: PitchTransition::Drop,
                        canonical_pitch: Some(PitchLevel::High),
                        reference_pitch: Some(PitchLevel::High),
                        user_pitch: Some(PitchLevel::Low),
                        transition_matched: false,
                        note: Some("Dropped early".to_string()),
                    },
                    MoraPitchComparison {
                        mora_index: 2,
                        kana: "ろ".to_string(),
                        reference_median_z: Some(-1.0),
                        user_median_z: Some(-1.0),
                        reference_median_semitones: Some(-1.6),
                        user_median_semitones: Some(-1.5),
                        reference_transition: PitchTransition::Drop,
                        user_transition: PitchTransition::Flat,
                        canonical_pitch: Some(PitchLevel::Low),
                        reference_pitch: Some(PitchLevel::Low),
                        user_pitch: Some(PitchLevel::Low),
                        transition_matched: false,
                        note: Some("Expected drop here".to_string()),
                    },
                ],
                transition_accuracy_percent: 0.0,
                drop_diagnosis: AccentDropDiagnosis::DroppedEarly {
                    user_mora_index: 1,
                    user_kana: "こ".to_string(),
                    expected_mora_index: Some(2),
                    expected_kana: Some("ろ".to_string()),
                },
                feedback_summary: "Pitch dropped early on 'こ' (mora 2) — expected drop on 'ろ' (mora 3).".to_string(),
            }),
        ] {
            let pitch_analysis = match mora_pitch {
                Some(mp) => base.clone().with_mora_pitch(mp, 25.0)?,
                None => base.clone(),
            };
            step.last_evaluation = Some(PracticeEvaluationResult {
                card_id: 11,
                mode: PracticeMode::CombinedShadowing,
                mora_evaluation: None,
                pitch_analysis: Some(pitch_analysis),
                breakdown: CombinedScoreBreakdown {
                    mode: PracticeMode::CombinedShadowing,
                    mora_accuracy_percent: None,
                    pitch_accuracy_percent: Some(75.0),
                    pitch_error_percent: Some(25.0),
                    combined_score_percent: 75.0,
                    recommended_rating: FsrsRating::Good,
                },
                duration_ms: 600,
                evaluated_at: Utc::now(),
                coaching_cues: vec!["Mid-drop pattern (Nakadaka): step up on beat 2 and drop right after beat 2.".to_string()],
            });

            for resolved in [ResolvedTheme::Light, ResolvedTheme::Dark] {
                for timing_mode in [
                    PitchContourTimingMode::ActualTiming,
                    PitchContourTimingMode::AlignedToNative,
                ] {
                    let _panel =
                        render_pitch_panel(&step, timing_mode, resolved, theme::tokens(resolved));
                }
            }
        }

        // ActualTiming preserves proportional real-time duration vs. stretched AlignedToNative.
        let plot = Rectangle {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 50.0,
        };
        let short_user = vec![Some(0.0); 5];
        let actual_pts = map_contour_points_on_timeline(&short_user, 10, plot, -6.0, 6.0);
        let aligned_pts = map_contour_points(&short_user, plot, -6.0, 6.0);
        let actual_end_x = actual_pts[0].last().expect("actual point").x;
        let aligned_end_x = aligned_pts[0].last().expect("aligned point").x;
        assert!(actual_end_x < 60.0, "expected unwarped user curve to end mid-plot, got {actual_end_x}");
        assert!((aligned_end_x - 100.0).abs() < 1e-4);
        Ok(())
    }
}
