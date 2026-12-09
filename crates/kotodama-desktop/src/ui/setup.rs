// SPDX-License-Identifier: MPL-2.0

use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Result, bail};
use iced::widget::text::Wrapping;
use iced::widget::{
    button, column, container, pick_list, progress_bar, row, space, text, text_input,
};
use iced::{Alignment, Element, Length};

use kotodama_core::anki::{reader, validator};
use kotodama_core::models::{
    AnkiCard, AnkiCollectionSummary, AnkiRawNote, AudioQualityIssue, DeckAudioReport, DeckConfig,
    DeckSource, DeckWorkspaceConfig, FieldMapping, ImportProgress, ResolvedTheme,
};
use crate::ui::Message;
use crate::ui::theme::{self, ThemeTokens};

/// Sentinel label representing an unset optional note field mapping.
pub const NONE_FIELD_OPTION: &str = "(None)";

const DEFAULT_ANKICONNECT_URL: &str = "http://127.0.0.1:8765";

/// Active Anki connection mode selected in the Setup view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupSourceMode {
    /// Local `collection.anki2` SQLite file and `collection.media` folder.
    LocalCollection,
    /// Running AnkiConnect HTTP endpoint.
    AnkiConnect,
}

impl SetupSourceMode {
    const ALL: [Self; 2] = [Self::LocalCollection, Self::AnkiConnect];

    const fn label(self) -> &'static str {
        match self {
            Self::LocalCollection => "Local collection.anki2",
            Self::AnkiConnect => "AnkiConnect (localhost:8765)",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DeckPickerOption {
    deck_name: String,
    learned_card_count: Option<usize>,
}

impl fmt::Display for DeckPickerOption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.learned_card_count {
            Some(count) => write!(f, "{} ({} learned)", self.deck_name, count),
            None => write!(f, "{}", self.deck_name),
        }
    }
}

/// Mutable state backing the interactive Setup, Field Mapper, and Live Preview view.
#[derive(Debug, Clone)]
pub struct SetupState {
    /// Selected Anki source mode.
    pub source_mode: SetupSourceMode,
    /// User-entered path to `collection.anki2`.
    pub collection_path_input: String,
    /// User-entered path to `collection.media`.
    pub media_dir_input: String,
    /// User-entered AnkiConnect URL.
    pub ankiconnect_url_input: String,
    /// Loaded collection metadata (decks and note types).
    pub collection: Option<AnkiCollectionSummary>,
    /// Currently selected deck name in the mapper.
    pub selected_deck_name: Option<String>,
    /// Ordered field names available for dropdown mapping.
    pub available_fields: Vec<String>,
    /// Draft field mapping edited in the dropdowns.
    pub draft_mapping: FieldMapping,
    /// Sample learned (`queue = 2`) notes loaded for live preview.
    pub sample_notes: Vec<AnkiRawNote>,
    /// Index of the currently previewed sample note.
    pub sample_index: usize,
    /// Live GIGO audio quality issues for the current preview card.
    pub preview_audio_issues: Vec<AudioQualityIssue>,
    /// Most recent full-deck GIGO validation report.
    pub audio_report: Option<DeckAudioReport>,
    /// Whether an async inspection/import operation is running.
    pub is_busy: bool,
    /// Human-readable status text describing the active background task.
    pub busy_label: Option<String>,
    /// Live staged progress streamed during deck import and audio validation.
    pub import_progress: Option<ImportProgress>,
    /// Whether a sample test audio clip is currently playing.
    pub is_playing_audio: bool,
    /// Whether the expandable list of excluded cards is visible in Setup.
    pub show_excluded_list: bool,
}

impl Default for SetupState {
    fn default() -> Self {
        Self {
            source_mode: SetupSourceMode::LocalCollection,
            collection_path_input: String::new(),
            media_dir_input: String::new(),
            ankiconnect_url_input: DEFAULT_ANKICONNECT_URL.to_string(),
            collection: None,
            selected_deck_name: None,
            available_fields: Vec::new(),
            draft_mapping: FieldMapping {
                word_field: String::new(),
                kana_field: String::new(),
                sentence_field: None,
                sentence_kana_field: None,
                word_audio_field: String::new(),
                sentence_audio_field: None,
            },
            sample_notes: Vec::new(),
            sample_index: 0,
            preview_audio_issues: Vec::new(),
            audio_report: None,
            is_busy: false,
            busy_label: None,
            import_progress: None,
            is_playing_audio: false,
            show_excluded_list: false,
        }
    }
}

impl SetupState {
    /// Restores saved paths, deck name, and field mappings from a persisted [`DeckWorkspaceConfig`].
    pub fn apply_workspace(&mut self, workspace: &DeckWorkspaceConfig) {
        let Some(active) = &workspace.active_deck else {
            return;
        };

        match &active.source {
            DeckSource::LocalCollection {
                collection_path,
                media_dir,
            } => {
                self.source_mode = SetupSourceMode::LocalCollection;
                self.collection_path_input = collection_path.display().to_string();
                let resolved_media = if media_dir.as_os_str().is_empty()
                    && !collection_path.as_os_str().is_empty()
                {
                    reader::infer_media_dir(collection_path)
                } else {
                    media_dir.clone()
                };
                self.media_dir_input = resolved_media.display().to_string();
            }
            DeckSource::AnkiConnect {
                endpoint_url,
                media_dir,
            } => {
                self.source_mode = SetupSourceMode::AnkiConnect;
                self.ankiconnect_url_input = endpoint_url.clone();
                if let Some(dir) = media_dir
                    && !dir.as_os_str().is_empty()
                {
                    self.media_dir_input = dir.display().to_string();
                }
            }
        }

        self.selected_deck_name = Some(active.deck_name.clone());
        self.draft_mapping = active.field_mapping.clone();
        self.seed_fields_from_mapping(&active.field_mapping);
    }

    /// Builds a validated [`DeckSource`] from the active source inputs.
    pub fn build_deck_source(&self) -> Result<DeckSource> {
        match self.source_mode {
            SetupSourceMode::LocalCollection => {
                let raw_collection = self.collection_path_input.trim();
                if raw_collection.is_empty() {
                    bail!("Please select or enter a path to collection.anki2");
                }
                let collection_path = PathBuf::from(raw_collection);
                let raw_media = self.media_dir_input.trim();
                let media_dir = if raw_media.is_empty() {
                    reader::infer_media_dir(&collection_path)
                } else {
                    PathBuf::from(raw_media)
                };
                Ok(DeckSource::LocalCollection {
                    collection_path,
                    media_dir,
                })
            }
            SetupSourceMode::AnkiConnect => {
                let url = self.ankiconnect_url_input.trim();
                if !url.starts_with("http://") && !url.starts_with("https://") {
                    bail!("AnkiConnect URL must start with http:// or https://");
                }
                Ok(DeckSource::AnkiConnect {
                    endpoint_url: url.to_string(),
                    media_dir: self.effective_media_dir(),
                })
            }
        }
    }

    /// Returns the media directory path used for audio pre-flight validation and preview playback.
    pub fn effective_media_dir(&self) -> Option<PathBuf> {
        let trimmed = self.media_dir_input.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }

        if self.source_mode == SetupSourceMode::LocalCollection {
            let col_trimmed = self.collection_path_input.trim();
            if !col_trimmed.is_empty() {
                return Some(reader::infer_media_dir(&PathBuf::from(col_trimmed)));
            }
        }

        None
    }

    /// Stores inspected collection metadata and auto-fills discovered media directory paths.
    pub fn set_collection(
        &mut self,
        summary: AnkiCollectionSummary,
        discovered_media_dir: Option<PathBuf>,
    ) {
        if let Some(media_dir) = discovered_media_dir
            && !media_dir.as_os_str().is_empty()
            && (self.source_mode == SetupSourceMode::AnkiConnect
                || self.media_dir_input.trim().is_empty())
        {
            self.media_dir_input = media_dir.display().to_string();
        }

        let keep_selected = self.selected_deck_name.as_ref().is_some_and(|selected| {
            summary.decks.iter().any(|deck| &deck.name == selected)
        });
        if !keep_selected {
            self.selected_deck_name = None;
            self.sample_notes.clear();
            self.sample_index = 0;
            self.preview_audio_issues.clear();
        }

        self.collection = Some(summary);
    }

    /// Updates preview sample notes, refreshes available note fields, and selects a deck mapping.
    pub fn set_sample_notes(
        &mut self,
        notes: Vec<AnkiRawNote>,
        saved_mappings: &BTreeMap<String, FieldMapping>,
    ) {
        self.sample_notes = notes;
        self.sample_index = 0;
        self.available_fields = self.collect_available_fields();

        if let Some(deck_name) = &self.selected_deck_name
            && let Some(saved) = saved_mappings.get(deck_name)
            && self.mapping_fits_available_fields(saved)
        {
            self.draft_mapping = saved.clone();
        } else if !self.available_fields.is_empty() {
            self.draft_mapping =
                reader::suggest_field_mapping(&self.available_fields, &self.sample_notes);
        }

        self.refresh_preview_audio_issues();
    }

    /// Re-evaluates audio quality issues for the currently displayed sample preview card.
    pub fn refresh_preview_audio_issues(&mut self) {
        let Some(note) = self.sample_notes.get(self.sample_index) else {
            self.preview_audio_issues.clear();
            return;
        };

        let Some(media_dir) = self.effective_media_dir() else {
            self.preview_audio_issues.clear();
            return;
        };

        let mut card = reader::build_anki_card(note, &self.draft_mapping);
        let _ = validator::validate_card_audio(&mut card, &media_dir);
        self.preview_audio_issues = card.audio_issues;
    }

    /// Builds the live [`AnkiCard`] preview from the active sample note and draft field mapping.
    pub fn current_preview_card(&self) -> Option<AnkiCard> {
        let note = self.sample_notes.get(self.sample_index)?;
        let mut card = reader::build_anki_card(note, &self.draft_mapping);
        card.audio_issues = self.preview_audio_issues.clone();
        Some(card)
    }

    fn optional_field_options(&self) -> Vec<String> {
        let mut options = Vec::with_capacity(self.available_fields.len() + 1);
        options.push(NONE_FIELD_OPTION.to_string());
        options.extend(self.available_fields.iter().cloned());
        options
    }

    fn seed_fields_from_mapping(&mut self, mapping: &FieldMapping) {
        let mut fields = BTreeSet::new();
        for name in [
            Some(mapping.word_field.as_str()),
            Some(mapping.kana_field.as_str()),
            mapping.sentence_field.as_deref(),
            mapping.sentence_kana_field.as_deref(),
            Some(mapping.word_audio_field.as_str()),
            mapping.sentence_audio_field.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            let trimmed = name.trim();
            if !trimmed.is_empty() {
                fields.insert(trimmed.to_string());
            }
        }
        self.available_fields = fields.into_iter().collect();
    }

    fn collect_available_fields(&self) -> Vec<String> {
        let mut ordered = Vec::new();
        let mut seen: BTreeSet<&str> = BTreeSet::new();

        if let Some(first_note) = self.sample_notes.first()
            && let Some(collection) = &self.collection
            && let Some(nt) = collection
                .note_types
                .iter()
                .find(|nt| nt.id == first_note.note_type_id)
        {
            for name in &nt.field_names {
                if seen.insert(name.as_str()) {
                    ordered.push(name.clone());
                }
            }
        }

        for note in &self.sample_notes {
            for name in note.fields.keys() {
                if seen.insert(name.as_str()) {
                    ordered.push(name.clone());
                }
            }
        }

        if ordered.is_empty()
            && let Some(collection) = &self.collection
        {
            for nt in &collection.note_types {
                for name in &nt.field_names {
                    if seen.insert(name.as_str()) {
                        ordered.push(name.clone());
                    }
                }
            }
        }

        ordered
    }

    fn mapping_fits_available_fields(&self, mapping: &FieldMapping) -> bool {
        if self.available_fields.is_empty() {
            return true;
        }
        self.available_fields.contains(&mapping.word_field)
            && self.available_fields.contains(&mapping.kana_field)
            && self.available_fields.contains(&mapping.word_audio_field)
    }
}

/// Renders the interactive Anki deck setup, field mapper, GIGO notice, and live preview view.
pub fn view<'a>(
    state: &'a SetupState,
    workspace: &'a DeckWorkspaceConfig,
    loaded_cards: &'a [AnkiCard],
    resolved_theme: ResolvedTheme,
) -> Element<'a, Message> {
    let colors = theme::tokens(resolved_theme);
    let active_deck_name = state
        .selected_deck_name
        .as_deref()
        .or_else(|| workspace.active_deck.as_ref().map(|deck| deck.deck_name.as_str()));

    let active_card_count = active_deck_name
        .map(|name| workspace.active_card_count(name, loaded_cards))
        .unwrap_or(0);

    let gigo_banner = render_gigo_banner(
        state,
        workspace,
        loaded_cards,
        active_deck_name,
        colors,
    );
    let source_card = render_source_card(
        state,
        workspace.active_deck.as_ref(),
        active_card_count,
        colors,
    );
    let mapper_card = render_field_mapper_card(state, colors);
    let preview_card = render_preview_card(state, workspace, active_deck_name, colors);

    column![gigo_banner, source_card, mapper_card, preview_card]
        .spacing(18)
        .width(Length::Fill)
        .into()
}

/// Renders a staged import/sync progress bar with stage label and `completed / total` counter.
pub(super) fn render_staged_progress_block<'a>(
    progress: &ImportProgress,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let counter = if progress.total > 0 {
        format!("{} / {}", progress.completed, progress.total)
    } else {
        "...".to_string()
    };

    container(
        column![
            row![
                text(progress.stage_label.clone())
                    .size(13)
                    .color(colors.text_primary),
                space().width(Length::Fill),
                text(counter).size(12).color(colors.coral_text),
            ]
            .align_y(Alignment::Center),
            progress_bar(0.0..=1.0, progress.ratio())
                .girth(8)
                .style(theme::progress_bar_style(colors.coral)),
        ]
        .spacing(8),
    )
    .width(Length::Fill)
    .padding([10, 14])
    .style(theme::muted_card_style)
    .into()
}

/// Renders an interactive list of excluded cards with individual Restore buttons and exclusion reasons.
pub(super) fn render_excluded_entries_list<'a>(
    deck_name: &str,
    entries: &[(i64, String, Option<String>)],
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let rows = entries
        .iter()
        .fold(column![].spacing(8), |col, (card_id, label, reason)| {
            let deck = deck_name.to_string();
            let id = *card_id;
            let mut info = column![
                text(label.clone()).size(13).color(colors.text_primary),
                text(format!("Card ID: {id}"))
                    .size(11)
                    .color(colors.text_muted),
            ]
            .spacing(2)
            .width(Length::Fill);

            if let Some(reason_text) = reason.as_deref().filter(|r| !r.trim().is_empty()) {
                info = info.push(
                    text(format!("Reason: {reason_text}"))
                        .wrapping(Wrapping::WordOrGlyph)
                        .size(11)
                        .color(colors.amber),
                );
            }

            col.push(
                container(
                    row![
                        info,
                        button(text("Restore").size(12))
                            .padding([6, 12])
                            .style(theme::secondary_button_style)
                            .on_press(Message::RestoreCard {
                                deck_name: deck,
                                card_id: id,
                            }),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([8, 12])
                .style(theme::muted_card_style),
            )
        });

    rows.into()
}

fn render_gigo_banner<'a>(
    state: &'a SetupState,
    workspace: &'a DeckWorkspaceConfig,
    loaded_cards: &'a [AnkiCard],
    active_deck_name: Option<&str>,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let mut header = row![
        text("Audio Quality Notice (Garbage-In, Garbage-Out)")
            .size(17)
            .color(colors.amber),
        space().width(Length::Fill),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let excluded_entries = active_deck_name
        .map(|name| workspace.excluded_entries_with_reasons_for_deck(name))
        .unwrap_or_default();
    let excluded_count = excluded_entries.len();

    if excluded_count > 0 {
        header = header.push(
            container(
                text(format!("{excluded_count} excluded"))
                    .size(12)
                    .color(colors.text_muted),
            )
            .padding([4, 10])
            .style(theme::badge_style(colors.card_muted, colors.border)),
        );
    }

    if let Some(report) = &state.audio_report {
        let badge = if report.has_issues() {
            container(
                text(format!("{} flagged", report.flagged_cards))
                    .size(12)
                    .color(colors.amber),
            )
            .padding([4, 10])
            .style(theme::badge_style(colors.amber_soft, colors.amber))
        } else {
            container(text("Audio checks passed").size(12).color(colors.sage))
                .padding([4, 10])
                .style(theme::badge_style(colors.sage_soft, colors.sage))
        };
        header = header.push(badge);
    }

    let mut content = column![
        header,
        text("Kotodama grades your pronunciation and pitch contour directly against your Anki deck's audio. Missing, short (< 200 ms), clipped, or canonical G2P reading/pitch-mismatched recordings are flagged automatically before practice.")
            .size(14)
            .color(colors.text_primary),
    ]
    .spacing(10);

    if let Some(report) = &state.audio_report {
        let report_color = if report.has_issues() {
            colors.amber
        } else {
            colors.sage
        };
        content = content.push(text(report.summary_line()).size(13).color(report_color));
    }

    let unexcluded_invalid_count = active_deck_name.map_or(0, |deck_name| {
        loaded_cards
            .iter()
            .filter(|card| {
                card.has_audio_warnings() && !workspace.is_card_excluded(deck_name, card.card_id)
            })
            .count()
    });

    let mut action_row = row![].spacing(10).align_y(Alignment::Center);
    let mut has_actions = false;

    if unexcluded_invalid_count > 0 {
        has_actions = true;
        action_row = action_row.push(
            button(
                text(format!(
                    "Auto-Exclude Invalid Audio Cards ({unexcluded_invalid_count})"
                ))
                .size(13),
            )
            .padding([8, 14])
            .style(theme::secondary_button_style)
            .on_press(Message::AutoExcludeInvalidAudioCards),
        );
    }

    if excluded_count > 0
        && let Some(deck_name) = active_deck_name
    {
        has_actions = true;
        let toggle_label = if state.show_excluded_list {
            "Hide Excluded"
        } else {
            "View Excluded"
        };
        action_row = action_row
            .push(
                button(text(toggle_label).size(13))
                    .padding([8, 14])
                    .style(theme::secondary_button_style)
                    .on_press(Message::ToggleExcludedCardsList),
            )
            .push(
                button(text("Restore Excluded").size(13))
                    .padding([8, 14])
                    .style(theme::secondary_button_style)
                    .on_press(Message::RestoreAllExcludedCards(deck_name.to_string())),
            );
    }

    if has_actions {
        content = content.push(action_row);
    }

    if state.show_excluded_list
        && !excluded_entries.is_empty()
        && let Some(deck_name) = active_deck_name
    {
        content = content.push(render_excluded_entries_list(
            deck_name,
            &excluded_entries,
            colors,
        ));
    }

    container(content)
        .width(Length::Fill)
        .padding(16)
        .style(theme::gigo_banner_style)
        .into()
}

fn render_source_card<'a>(
    state: &'a SetupState,
    deck_config: Option<&'a DeckConfig>,
    loaded_card_count: usize,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let mode_pills = SetupSourceMode::ALL.into_iter().fold(
        row![].spacing(10).align_y(Alignment::Center),
        |r, mode| {
            r.push(
                button(text(mode.label()).size(13))
                    .padding([8, 14])
                    .style(theme::pill_button_style(state.source_mode == mode))
                    .on_press(Message::SelectSetupSourceMode(mode)),
            )
        },
    );

    let mut header = row![
        text("1. Connect Anki Source")
            .size(19)
            .color(colors.text_primary),
        space().width(Length::Fill),
    ]
    .align_y(Alignment::Center);

    if let Some(config) = deck_config {
        let badge_text = if loaded_card_count > 0 {
            format!("Saved: {} ({loaded_card_count} learned)", config.deck_name)
        } else {
            format!("Saved: {}", config.deck_name)
        };
        header = header.push(
            container(text(badge_text).size(12).color(colors.sage))
                .padding([4, 10])
                .style(theme::badge_style(colors.sage_soft, colors.sage)),
        );
    }

    let source_inputs: Element<'a, Message> = match state.source_mode {
        SetupSourceMode::LocalCollection => {
            let collection_row = row![
                text_input(
                    "Path to collection.anki2...",
                    &state.collection_path_input,
                )
                .on_input(Message::CollectionPathChanged)
                .padding([10, 12])
                .style(theme::text_input_style)
                .width(Length::Fill),
                button(text("Browse...").size(13))
                    .padding([10, 16])
                    .style(theme::secondary_button_style)
                    .on_press_maybe((!state.is_busy).then_some(Message::BrowseCollectionFile)),
            ]
            .spacing(10)
            .align_y(Alignment::Center);

            let media_row = render_media_dir_row(
                "Path to collection.media folder...",
                &state.media_dir_input,
                state.is_busy,
            );

            let load_btn = button(text("Load Collection (Temp Copy)").size(14))
                .padding([10, 18])
                .style(theme::primary_button_style)
                .on_press_maybe((!state.is_busy).then_some(Message::LoadCollection));

            column![
                text("collection.anki2 (read via safe temporary copy — never locks Anki)")
                    .size(13)
                    .color(colors.text_muted),
                collection_row,
                text("collection.media directory (auto-inferred next to collection.anki2)")
                    .size(13)
                    .color(colors.text_muted),
                media_row,
                load_btn,
            ]
            .spacing(10)
            .into()
        }
        SetupSourceMode::AnkiConnect => {
            let url_row = row![
                text_input("http://127.0.0.1:8765", &state.ankiconnect_url_input)
                    .on_input(Message::AnkiConnectUrlChanged)
                    .padding([10, 12])
                    .style(theme::text_input_style)
                    .width(Length::Fill),
                button(text("Connect to AnkiConnect").size(14))
                    .padding([10, 18])
                    .style(theme::primary_button_style)
                    .on_press_maybe((!state.is_busy).then_some(Message::LoadCollection)),
            ]
            .spacing(10)
            .align_y(Alignment::Center);

            let media_row = render_media_dir_row(
                "Path to collection.media folder (auto-detected on connect)...",
                &state.media_dir_input,
                state.is_busy,
            );

            column![
                text("Ensure Anki is running locally with the AnkiConnect add-on enabled.")
                    .size(13)
                    .color(colors.text_muted),
                url_row,
                text("collection.media directory (auto-discovered via AnkiConnect or chosen manually)")
                    .size(13)
                    .color(colors.text_muted),
                media_row,
            ]
            .spacing(10)
            .into()
        }
    };

    let mut card_col = column![
        header,
        text("Only graduated cards in the Learned / Review state (queue = 2) are imported, leaving Anki's intervals untouched.")
            .size(14)
            .color(colors.text_muted),
        mode_pills,
        source_inputs,
    ]
    .spacing(12);

    if let Some(status) = &state.busy_label {
        card_col = card_col.push(text(status).size(13).color(colors.coral_text));
    }

    container(card_col)
        .width(Length::Fill)
        .padding(20)
        .style(theme::card_style)
        .into()
}

fn render_media_dir_row<'a>(
    placeholder: &'a str,
    media_dir_input: &'a str,
    is_busy: bool,
) -> Element<'a, Message> {
    row![
        text_input(placeholder, media_dir_input)
            .on_input(Message::MediaDirChanged)
            .padding([10, 12])
            .style(theme::text_input_style)
            .width(Length::Fill),
        button(text("Browse Folder...").size(13))
            .padding([10, 16])
            .style(theme::secondary_button_style)
            .on_press_maybe((!is_busy).then_some(Message::BrowseMediaDir)),
    ]
    .spacing(10)
    .align_y(Alignment::Center)
    .into()
}

fn render_field_mapper_card<'a>(
    state: &'a SetupState,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let deck_options: Vec<DeckPickerOption> = state
        .collection
        .as_ref()
        .map(|summary| {
            summary
                .decks
                .iter()
                .map(|deck| DeckPickerOption {
                    deck_name: deck.name.clone(),
                    learned_card_count: (deck.total_card_count > 0)
                        .then_some(deck.learned_card_count),
                })
                .collect()
        })
        .unwrap_or_default();

    let selected_deck_option = state.selected_deck_name.as_ref().and_then(|name| {
        deck_options
            .iter()
            .find(|option| &option.deck_name == name)
            .cloned()
    });

    let deck_picker_row = if deck_options.is_empty() {
        container(
            text("Load a collection above to choose a deck and map its note fields.")
                .size(13)
                .color(colors.text_muted),
        )
        .width(Length::Fill)
        .padding([10, 14])
        .style(theme::muted_card_style)
        .into()
    } else {
        Element::from(
            row![
                text("Deck")
                    .size(14)
                    .color(colors.text_primary)
                    .width(Length::FillPortion(2)),
                pick_list(deck_options, selected_deck_option, |option| {
                    Message::SelectDeck(option.deck_name)
                })
                .placeholder("Choose an Anki deck...")
                .padding([8, 12])
                .style(theme::pick_list_style)
                .menu_style(theme::pick_list_menu_style)
                .width(Length::FillPortion(3)),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        )
    };

    let required_fields = state.available_fields.as_slice();
    let optional_fields: Arc<[String]> = Arc::from(state.optional_field_options());

    let selected_word = (!state.draft_mapping.word_field.is_empty())
        .then_some(state.draft_mapping.word_field.clone());
    let selected_kana = (!state.draft_mapping.kana_field.is_empty())
        .then_some(state.draft_mapping.kana_field.clone());
    let selected_sentence = Some(
        state
            .draft_mapping
            .sentence_field
            .clone()
            .unwrap_or_else(|| NONE_FIELD_OPTION.to_string()),
    );
    let selected_sentence_kana = Some(
        state
            .draft_mapping
            .sentence_kana_field
            .clone()
            .unwrap_or_else(|| NONE_FIELD_OPTION.to_string()),
    );
    let selected_word_audio = (!state.draft_mapping.word_audio_field.is_empty())
        .then_some(state.draft_mapping.word_audio_field.clone());
    let selected_sentence_audio = Some(
        state
            .draft_mapping
            .sentence_audio_field
            .clone()
            .unwrap_or_else(|| NONE_FIELD_OPTION.to_string()),
    );

    let can_validate_and_save = !state.is_busy
        && state.collection.is_some()
        && state.selected_deck_name.is_some()
        && state.draft_mapping.validate().is_ok();

    let save_button = button(text("Validate Audio & Save Deck").size(14))
        .padding([10, 18])
        .style(theme::primary_button_style)
        .on_press_maybe(can_validate_and_save.then_some(Message::ValidateAndSaveDeck));

    let mut mapper_col = column![
        text("2. Deck Picker & Note Field Mapping")
            .size(18)
            .color(colors.text_primary),
        text("Map your note fields once per deck. Changes update the sample preview below immediately.")
            .size(14)
            .color(colors.text_muted),
        deck_picker_row,
        field_picker_row(
            "Target Word / Expression",
            required_fields,
            selected_word,
            "Select word field...",
            Message::MapWordField,
            colors,
        ),
        field_picker_row(
            "Kana Reading",
            required_fields,
            selected_kana,
            "Select kana field...",
            Message::MapKanaField,
            colors,
        ),
        field_picker_row(
            "Example Sentence (Optional)",
            Arc::clone(&optional_fields),
            selected_sentence,
            NONE_FIELD_OPTION,
            Message::MapSentenceField,
            colors,
        ),
        field_picker_row(
            "Sentence Kana / Furigana (Optional)",
            Arc::clone(&optional_fields),
            selected_sentence_kana,
            NONE_FIELD_OPTION,
            Message::MapSentenceKanaField,
            colors,
        ),
        field_picker_row(
            "Word Audio [sound:...]",
            required_fields,
            selected_word_audio,
            "Select word audio field...",
            Message::MapWordAudioField,
            colors,
        ),
        field_picker_row(
            "Sentence Audio [sound:...] (Optional)",
            optional_fields,
            selected_sentence_audio,
            NONE_FIELD_OPTION,
            Message::MapSentenceAudioField,
            colors,
        ),
        save_button,
    ]
    .spacing(12);

    if let Some(progress) = &state.import_progress {
        mapper_col = mapper_col.push(render_staged_progress_block(progress, colors));
    }

    container(mapper_col)
        .width(Length::Fill)
        .padding(20)
        .style(theme::card_style)
        .into()
}

fn field_picker_row<'a, F>(
    label: &'a str,
    options: impl Borrow<[String]> + 'a,
    selected: Option<String>,
    placeholder: &'a str,
    on_select: F,
    colors: &'static ThemeTokens,
) -> Element<'a, Message>
where
    F: Fn(String) -> Message + 'a,
{
    container(
        row![
            text(label)
                .size(14)
                .color(colors.text_primary)
                .width(Length::FillPortion(2)),
            pick_list(options, selected, on_select)
                .placeholder(placeholder)
                .padding([8, 12])
                .style(theme::pick_list_style)
                .menu_style(theme::pick_list_menu_style)
                .width(Length::FillPortion(3)),
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([8, 12])
    .style(theme::muted_card_style)
    .into()
}

fn render_preview_card<'a>(
    state: &'a SetupState,
    workspace: &'a DeckWorkspaceConfig,
    active_deck_name: Option<&str>,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    let Some(card) = state.current_preview_card() else {
        return container(
            column![
                text("3. Live Sample Card Preview")
                    .size(18)
                    .color(colors.text_primary),
                text("Select a deck with learned (queue = 2) cards to inspect how your mapped fields and reference audio look before practice.")
                    .size(14)
                    .color(colors.text_muted),
            ]
            .spacing(8),
        )
        .width(Length::Fill)
        .padding(20)
        .style(theme::card_style)
        .into();
    };

    let sample_total = state.sample_notes.len();
    let sample_pos = state.sample_index + 1;
    let card_id = card.card_id;
    let is_excluded = active_deck_name
        .is_some_and(|deck| workspace.is_card_excluded(deck, card_id));

    let mut nav_row = row![
        text("3. Live Sample Card Preview")
            .size(18)
            .color(colors.text_primary),
        space().width(Length::Fill),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    if is_excluded {
        nav_row = nav_row.push(
            container(
                text("Excluded from practice")
                    .size(12)
                    .color(colors.amber),
            )
            .padding([4, 10])
            .style(theme::badge_style(colors.amber_soft, colors.amber)),
        );
    }

    nav_row = nav_row
        .push(
            text(format!("Sample {sample_pos} of {sample_total}"))
                .size(13)
                .color(colors.text_muted),
        )
        .push(
            button(text("Previous").size(13))
                .padding([6, 12])
                .style(theme::secondary_button_style)
                .on_press_maybe((state.sample_index > 0).then_some(Message::PrevPreviewCard)),
        )
        .push(
            button(text("Next").size(13))
                .padding([6, 12])
                .style(theme::secondary_button_style)
                .on_press_maybe(
                    (state.sample_index + 1 < sample_total).then_some(Message::NextPreviewCard),
                ),
        );

    let has_warnings = card.has_audio_warnings();
    let audio_issues = card.audio_issues;
    let has_word_audio = !card.word_audio.is_empty();
    let show_sentence_kana = card.sentence.as_deref() != card.sentence_kana.as_deref();
    let word_display = if card.word.is_empty() {
        "—".to_string()
    } else {
        card.word
    };
    let kana_display = if card.kana.is_empty() {
        "—".to_string()
    } else {
        card.kana
    };

    let mut preview_body = column![
        row![
            preview_kv("Target Word", word_display, 20, colors),
            preview_kv("Kana Reading", kana_display, 18, colors),
        ]
        .spacing(12),
    ]
    .spacing(12);

    if let Some(sentence) = card.sentence {
        preview_body = preview_body.push(preview_kv(
            "Example Sentence",
            sentence,
            15,
            colors,
        ));
    }
    if show_sentence_kana && let Some(sentence_kana) = card.sentence_kana {
        preview_body = preview_body.push(preview_kv(
            "Sentence Kana (Mora Target)",
            sentence_kana,
            14,
            colors,
        ));
    }

    let word_audio_label = if !has_word_audio {
        "No [sound:...] tag found in mapped field".to_string()
    } else {
        card.word_audio
    };
    let can_play_word = !state.is_playing_audio && has_word_audio;

    let mut audio_controls = row![
        container(
            row![
                column![
                    text("Word Audio").size(12).color(colors.text_muted),
                    text(word_audio_label)
                        .size(13)
                        .wrapping(Wrapping::WordOrGlyph)
                        .color(colors.text_primary),
                ]
                .spacing(2)
                .width(Length::Fill),
                button(text(if state.is_playing_audio {
                    "Playing..."
                } else {
                    "Play Test Audio"
                })
                .size(13))
                .padding([8, 14])
                .style(theme::primary_button_style)
                .on_press_maybe(
                    can_play_word.then_some(Message::PlayPreviewAudio { sentence: false })
                ),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding(12)
        .style(theme::muted_card_style),
    ]
    .spacing(12);

    if let Some(sentence_audio) = card.sentence_audio {
        let can_play_sentence = !state.is_playing_audio && !sentence_audio.is_empty();
        audio_controls = audio_controls.push(
            container(
                row![
                    column![
                        text("Sentence Audio").size(12).color(colors.text_muted),
                        text(sentence_audio)
                            .wrapping(Wrapping::WordOrGlyph)
                            .size(13)
                            .color(colors.text_primary),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                    button(text("Play Sentence").size(13))
                        .padding([8, 14])
                        .style(theme::secondary_button_style)
                        .on_press_maybe(
                            can_play_sentence
                                .then_some(Message::PlayPreviewAudio { sentence: true })
                        ),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(12)
            .style(theme::muted_card_style),
        );
    }

    preview_body = preview_body.push(audio_controls);

    if has_warnings {
        let warnings = audio_issues
            .iter()
            .fold(column![].spacing(4), |col, issue| {
                col.push(
                    text(format!("• {}", issue.summary()))
                        .wrapping(Wrapping::WordOrGlyph)
                        .size(13)
                        .color(colors.amber),
                )
            });

        preview_body = preview_body.push(
            container(
                column![
                    text("Pre-Flight Audio Warnings").size(13).color(colors.amber),
                    warnings,
                ]
                .spacing(6),
            )
            .width(Length::Fill)
            .padding(12)
            .style(theme::gigo_banner_style),
        );
    } else if has_word_audio && state.effective_media_dir().is_some() {
        preview_body = preview_body.push(
            container(
                text("Sample clip audio checks passed")
                    .size(12)
                    .color(colors.sage),
            )
            .padding([4, 10])
            .style(theme::badge_style(colors.sage_soft, colors.sage)),
        );
    }

    if let Some(deck_name) = active_deck_name {
        let exclusion_action = if is_excluded {
            button(text("Restore Card").size(13))
                .padding([8, 14])
                .style(theme::secondary_button_style)
                .on_press(Message::RestoreCard {
                    deck_name: deck_name.to_string(),
                    card_id,
                })
        } else {
            button(text("Exclude Card").size(13))
                .padding([8, 14])
                .style(theme::secondary_button_style)
                .on_press(Message::ExcludePreviewCard)
        };

        preview_body = preview_body.push(
            row![
                exclusion_action,
                text("Skips this card in Kotodama without modifying your Anki deck.")
                    .size(12)
                    .color(colors.text_muted),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        );
    }

    container(column![nav_row, preview_body].spacing(14))
        .width(Length::Fill)
        .padding(20)
        .style(theme::card_style)
        .into()
}

fn preview_kv<'a>(
    label: &'a str,
    value: String,
    value_size: u32,
    colors: &'static ThemeTokens,
) -> Element<'a, Message> {
    container(
        column![
            text(label).size(12).color(colors.text_muted),
            text(value).size(value_size).color(colors.text_primary),
        ]
        .spacing(4),
    )
    .width(Length::Fill)
    .padding(12)
    .style(theme::muted_card_style)
    .into()
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;
    use std::fs;
    use std::path::Path;

    use anyhow::Result;
    use tempfile::TempDir;

    use super::*;
    use kotodama_core::models::{AnkiDeckSummary, AnkiNoteType};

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
            let sample = (TAU * 220.0 * t).sin() * amplitude;
            let pcm = (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16;
            bytes.extend_from_slice(&pcm.to_le_bytes());
        }

        fs::write(path, bytes)?;
        Ok(())
    }

    fn sample_mapping() -> FieldMapping {
        FieldMapping {
            word_field: "Expression".to_string(),
            kana_field: "Reading".to_string(),
            sentence_field: Some("Sentence".to_string()),
            sentence_kana_field: Some("SentenceKana".to_string()),
            word_audio_field: "WordAudio".to_string(),
            sentence_audio_field: Some("SentenceAudio".to_string()),
        }
    }

    fn sample_note(card_id: i64, word_audio: &str) -> AnkiRawNote {
        let mut fields = BTreeMap::new();
        fields.insert("Expression".to_string(), "水".to_string());
        fields.insert("Reading".to_string(), "みず".to_string());
        fields.insert("Sentence".to_string(), "水を飲む。".to_string());
        fields.insert("SentenceKana".to_string(), "みずをのむ。".to_string());
        fields.insert("WordAudio".to_string(), format!("[sound:{word_audio}]"));
        fields.insert("SentenceAudio".to_string(), "[sound:sent.wav]".to_string());
        fields.insert("ExtraNote".to_string(), "notes".to_string());

        AnkiRawNote {
            card_id,
            note_id: card_id + 1000,
            deck_name: "Core 2k".to_string(),
            note_type_id: 10,
            anki_queue: AnkiCard::LEARNED_QUEUE,
            fields,
        }
    }

    fn sample_collection(source: DeckSource) -> AnkiCollectionSummary {
        AnkiCollectionSummary {
            source,
            decks: vec![
                AnkiDeckSummary {
                    deck_id: 1,
                    name: "Core 2k".to_string(),
                    learned_card_count: 12,
                    total_card_count: 20,
                },
                AnkiDeckSummary {
                    deck_id: 2,
                    name: "Kaishi 1.5k".to_string(),
                    learned_card_count: 0,
                    total_card_count: 0,
                },
            ],
            note_types: vec![AnkiNoteType {
                id: 10,
                name: "Japanese Core".to_string(),
                field_names: vec![
                    "Expression".to_string(),
                    "Reading".to_string(),
                    "WordAudio".to_string(),
                    "Sentence".to_string(),
                    "SentenceKana".to_string(),
                    "SentenceAudio".to_string(),
                ],
            }],
        }
    }

    #[test]
    fn setup_state_default_and_apply_workspace_restore_local_and_ankiconnect() {
        let defaults = SetupState::default();
        assert_eq!(defaults.source_mode, SetupSourceMode::LocalCollection);
        assert_eq!(defaults.ankiconnect_url_input, DEFAULT_ANKICONNECT_URL);
        assert!(defaults.collection_path_input.is_empty());
        assert!(defaults.draft_mapping.word_field.is_empty());

        let collection_path = PathBuf::from("/anki/User 1/collection.anki2");
        let inferred_media = reader::infer_media_dir(&collection_path);
        let mut local_ws = DeckWorkspaceConfig {
            active_deck: Some(DeckConfig {
                deck_name: "Core 2k".to_string(),
                source: DeckSource::LocalCollection {
                    collection_path: collection_path.clone(),
                    media_dir: PathBuf::new(),
                },
                field_mapping: sample_mapping(),
                last_synced_at: None,
                flagged_audio_count: 0,
            }),
            ..Default::default()
        };

        let mut state = SetupState::default();
        state.apply_workspace(&local_ws);
        assert_eq!(state.source_mode, SetupSourceMode::LocalCollection);
        assert_eq!(
            state.collection_path_input,
            collection_path.display().to_string()
        );
        assert_eq!(state.media_dir_input, inferred_media.display().to_string());
        assert_eq!(state.selected_deck_name.as_deref(), Some("Core 2k"));
        assert_eq!(state.draft_mapping, sample_mapping());
        assert!(state.available_fields.contains(&"Expression".to_string()));
        assert!(state.available_fields.contains(&"SentenceKana".to_string()));

        let explicit_media = PathBuf::from("/custom/media");
        local_ws.active_deck = Some(DeckConfig {
            deck_name: "Core 2k".to_string(),
            source: DeckSource::LocalCollection {
                collection_path,
                media_dir: explicit_media.clone(),
            },
            field_mapping: sample_mapping(),
            last_synced_at: None,
            flagged_audio_count: 0,
        });
        state.apply_workspace(&local_ws);
        assert_eq!(state.media_dir_input, explicit_media.display().to_string());

        let ac_media = PathBuf::from("/anki/ankiconnect_media");
        let ac_ws = DeckWorkspaceConfig {
            active_deck: Some(DeckConfig {
                deck_name: "Core 2k".to_string(),
                source: DeckSource::AnkiConnect {
                    endpoint_url: "http://127.0.0.1:8765".to_string(),
                    media_dir: Some(ac_media.clone()),
                },
                field_mapping: sample_mapping(),
                last_synced_at: None,
                flagged_audio_count: 0,
            }),
            ..Default::default()
        };
        let mut ac_state = SetupState::default();
        ac_state.apply_workspace(&ac_ws);
        assert_eq!(ac_state.source_mode, SetupSourceMode::AnkiConnect);
        assert_eq!(ac_state.ankiconnect_url_input, "http://127.0.0.1:8765");
        assert_eq!(ac_state.media_dir_input, ac_media.display().to_string());

        let ac_no_media_ws = DeckWorkspaceConfig {
            active_deck: Some(DeckConfig {
                deck_name: "Core 2k".to_string(),
                source: DeckSource::AnkiConnect {
                    endpoint_url: "https://anki.local:8765".to_string(),
                    media_dir: None,
                },
                field_mapping: sample_mapping(),
                last_synced_at: None,
                flagged_audio_count: 0,
            }),
            ..Default::default()
        };
        let mut ac_no_media_state = SetupState::default();
        ac_no_media_state.apply_workspace(&ac_no_media_ws);
        assert_eq!(ac_no_media_state.source_mode, SetupSourceMode::AnkiConnect);
        assert_eq!(ac_no_media_state.ankiconnect_url_input, "https://anki.local:8765");
        assert!(ac_no_media_state.media_dir_input.is_empty());
    }

    #[test]
    fn build_deck_source_validates_local_and_ankiconnect_inputs() -> Result<()> {
        let mut state = SetupState::default();
        assert!(state.build_deck_source().is_err());

        let col_path = PathBuf::from("/tmp/anki/collection.anki2");
        state.collection_path_input = format!("  {}  ", col_path.display());
        let expected_inferred = reader::infer_media_dir(&col_path);
        assert_eq!(state.effective_media_dir(), Some(expected_inferred.clone()));
        assert_eq!(
            state.build_deck_source()?,
            DeckSource::LocalCollection {
                collection_path: col_path.clone(),
                media_dir: expected_inferred,
            }
        );

        let custom_media = PathBuf::from("/tmp/custom.media");
        state.media_dir_input = custom_media.display().to_string();
        assert_eq!(state.effective_media_dir(), Some(custom_media.clone()));
        assert_eq!(
            state.build_deck_source()?,
            DeckSource::LocalCollection {
                collection_path: col_path,
                media_dir: custom_media.clone(),
            }
        );

        state.source_mode = SetupSourceMode::AnkiConnect;
        state.ankiconnect_url_input = "ftp://127.0.0.1:8765".to_string();
        assert!(state.build_deck_source().is_err());

        state.ankiconnect_url_input = "  http://127.0.0.1:8765  ".to_string();
        assert_eq!(
            state.build_deck_source()?,
            DeckSource::AnkiConnect {
                endpoint_url: "http://127.0.0.1:8765".to_string(),
                media_dir: Some(custom_media),
            }
        );

        state.media_dir_input.clear();
        assert_eq!(state.effective_media_dir(), None);
        assert_eq!(
            state.build_deck_source()?,
            DeckSource::AnkiConnect {
                endpoint_url: "http://127.0.0.1:8765".to_string(),
                media_dir: None,
            }
        );
        Ok(())
    }

    #[test]
    fn set_collection_auto_fills_media_dir_and_resets_missing_deck_selection() {
        let discovered = PathBuf::from("/anki/discovered.media");
        let summary = sample_collection(DeckSource::AnkiConnect {
            endpoint_url: DEFAULT_ANKICONNECT_URL.to_string(),
            media_dir: Some(discovered.clone()),
        });

        let mut state = SetupState {
            source_mode: SetupSourceMode::AnkiConnect,
            selected_deck_name: Some("Core 2k".to_string()),
            sample_notes: vec![sample_note(1, "clean.wav")],
            ..Default::default()
        };
        state.set_collection(summary.clone(), Some(discovered.clone()));
        assert_eq!(state.media_dir_input, discovered.display().to_string());
        assert_eq!(state.selected_deck_name.as_deref(), Some("Core 2k"));
        assert_eq!(state.sample_notes.len(), 1);

        state.selected_deck_name = Some("Deleted Deck".to_string());
        state.sample_index = 2;
        state.preview_audio_issues = vec![AudioQualityIssue::MissingFile];
        state.set_collection(summary, None);
        assert!(state.selected_deck_name.is_none());
        assert!(state.sample_notes.is_empty());
        assert_eq!(state.sample_index, 0);
        assert!(state.preview_audio_issues.is_empty());
    }

    #[test]
    fn set_sample_notes_collects_ordered_fields_and_applies_compatible_saved_mapping() {
        let mut state = SetupState {
            selected_deck_name: Some("Core 2k".to_string()),
            collection: Some(sample_collection(DeckSource::AnkiConnect {
                endpoint_url: DEFAULT_ANKICONNECT_URL.to_string(),
                media_dir: None,
            })),
            ..Default::default()
        };

        let saved_ok = FieldMapping {
            word_field: "Expression".to_string(),
            kana_field: "Reading".to_string(),
            sentence_field: None,
            sentence_kana_field: None,
            word_audio_field: "WordAudio".to_string(),
            sentence_audio_field: None,
        };
        let mut saved_mappings = BTreeMap::new();
        saved_mappings.insert("Core 2k".to_string(), saved_ok.clone());

        state.set_sample_notes(vec![sample_note(101, "mizu.wav")], &saved_mappings);
        assert_eq!(
            state.available_fields,
            vec![
                "Expression",
                "Reading",
                "WordAudio",
                "Sentence",
                "SentenceKana",
                "SentenceAudio",
                "ExtraNote",
            ]
        );
        assert_eq!(state.draft_mapping, saved_ok);

        let incompatible_saved = FieldMapping {
            word_field: "MissingWordField".to_string(),
            kana_field: "Reading".to_string(),
            sentence_field: None,
            sentence_kana_field: None,
            word_audio_field: "WordAudio".to_string(),
            sentence_audio_field: None,
        };
        saved_mappings.insert("Core 2k".to_string(), incompatible_saved);
        state.set_sample_notes(vec![sample_note(101, "mizu.wav")], &saved_mappings);
        assert_eq!(state.draft_mapping.word_field, "Expression");
        assert_eq!(state.draft_mapping.kana_field, "Reading");
        assert_eq!(state.draft_mapping.word_audio_field, "WordAudio");
    }

    #[test]
    fn refresh_preview_audio_issues_and_current_preview_card_detect_real_wav_issues() -> Result<()> {
        let dir = TempDir::new()?;
        let media_dir = dir.path().join("collection.media");
        fs::create_dir_all(&media_dir)?;
        write_test_wav(&media_dir.join("clean.wav"), 16_000, 500, 0.3)?;
        write_test_wav(&media_dir.join("short.wav"), 16_000, 80, 0.3)?;
        write_test_wav(&media_dir.join("sent.wav"), 16_000, 700, 0.3)?;

        let mut state = SetupState {
            media_dir_input: media_dir.display().to_string(),
            draft_mapping: sample_mapping(),
            sample_notes: vec![
                sample_note(1, "clean.wav"),
                sample_note(2, "short.wav"),
                sample_note(3, "missing.wav"),
            ],
            ..Default::default()
        };

        state.refresh_preview_audio_issues();
        assert!(state.preview_audio_issues.is_empty());
        let preview = state.current_preview_card().expect("preview card exists");
        assert_eq!(preview.word, "水");
        assert_eq!(preview.kana, "みず");
        assert!(preview.audio_issues.is_empty());

        state.sample_index = 1;
        state.refresh_preview_audio_issues();
        assert!(matches!(
            state.preview_audio_issues.as_slice(),
            [AudioQualityIssue::TooShort { .. }]
        ));
        let short_preview = state.current_preview_card().expect("short preview exists");
        assert_eq!(short_preview.audio_issues, state.preview_audio_issues);

        state.sample_index = 2;
        state.refresh_preview_audio_issues();
        assert!(matches!(
            state.preview_audio_issues.as_slice(),
            [AudioQualityIssue::MissingFile]
        ));

        state.media_dir_input.clear();
        state.refresh_preview_audio_issues();
        assert!(state.preview_audio_issues.is_empty());

        state.sample_notes.clear();
        state.refresh_preview_audio_issues();
        assert!(state.current_preview_card().is_none());
        Ok(())
    }

    #[test]
    fn optional_field_options_and_deck_picker_display_format_correctly() {
        let state = SetupState {
            available_fields: vec!["Expression".to_string(), "Reading".to_string()],
            ..Default::default()
        };
        assert_eq!(
            state.optional_field_options(),
            vec![
                NONE_FIELD_OPTION.to_string(),
                "Expression".to_string(),
                "Reading".to_string(),
            ]
        );

        let with_count = DeckPickerOption {
            deck_name: "Core 2k".to_string(),
            learned_card_count: Some(42),
        };
        let without_count = DeckPickerOption {
            deck_name: "Kaishi 1.5k".to_string(),
            learned_card_count: None,
        };
        assert_eq!(with_count.to_string(), "Core 2k (42 learned)");
        assert_eq!(without_count.to_string(), "Kaishi 1.5k");
    }

    #[test]
    fn setup_view_and_excluded_list_render_across_modes_and_themes() {
        let mut state = SetupState {
            source_mode: SetupSourceMode::LocalCollection,
            collection_path_input: "/anki/collection.anki2".to_string(),
            media_dir_input: "/anki/collection.media".to_string(),
            collection: Some(sample_collection(DeckSource::LocalCollection {
                collection_path: PathBuf::from("/anki/collection.anki2"),
                media_dir: PathBuf::from("/anki/collection.media"),
            })),
            selected_deck_name: Some("Core 2k".to_string()),
            available_fields: vec![
                "Expression".to_string(),
                "Reading".to_string(),
                "WordAudio".to_string(),
                "Sentence".to_string(),
                "SentenceKana".to_string(),
                "SentenceAudio".to_string(),
            ],
            draft_mapping: sample_mapping(),
            sample_notes: vec![sample_note(501, "clean.wav")],
            preview_audio_issues: vec![AudioQualityIssue::TooShort {
                duration_ms: 90,
            }],
            audio_report: Some(DeckAudioReport {
                total_cards: 2,
                total_clips_checked: 2,
                flagged_cards: 1,
                missing_files: 0,
                too_short_clips: 1,
                clipped_clips: 0,
                decode_failures: 0,
                ..DeckAudioReport::default()
            }),
            show_excluded_list: true,
            ..Default::default()
        };

        let mut workspace = DeckWorkspaceConfig {
            active_deck: Some(DeckConfig {
                deck_name: "Core 2k".to_string(),
                source: DeckSource::LocalCollection {
                    collection_path: PathBuf::from("/anki/collection.anki2"),
                    media_dir: PathBuf::from("/anki/collection.media"),
                },
                field_mapping: sample_mapping(),
                last_synced_at: None,
                flagged_audio_count: 1,
            }),
            ..Default::default()
        };
        workspace.exclude_card("Core 2k", 502, Some("靴 (くつ)".to_string()));

        let cards = vec![AnkiCard {
            card_id: 501,
            note_id: 1501,
            deck_name: "Core 2k".to_string(),
            word: "水".to_string(),
            kana: "みず".to_string(),
            sentence: Some("水を飲む。".to_string()),
            sentence_kana: Some("みずをのむ。".to_string()),
            word_audio: "clean.wav".to_string(),
            word_audio_sha256: None,
            sentence_audio: Some("sent.wav".to_string()),
            sentence_audio_sha256: None,
            anki_queue: AnkiCard::LEARNED_QUEUE,
            audio_issues: state.preview_audio_issues.clone(),
            last_pitch_error_percent: None,
            phonetic_profile: None,
        }];

        let _ = view(&state, &workspace, &cards, ResolvedTheme::Light);

        state.source_mode = SetupSourceMode::AnkiConnect;
        state.show_excluded_list = false;
        state.preview_audio_issues.clear();
        state.audio_report = Some(DeckAudioReport {
            total_cards: 2,
            total_clips_checked: 2,
            flagged_cards: 0,
            ..Default::default()
        });
        workspace.exclude_card_with_reason(
            "Core 2k",
            501,
            Some("水 (みず)".to_string()),
            Some("Pitch accent mismatch (expected LH, heard HL)".to_string()),
        );
        let _ = view(&state, &workspace, &cards, ResolvedTheme::Dark);

        let entries = workspace.excluded_entries_with_reasons_for_deck("Core 2k");
        assert_eq!(entries[0].2.as_deref(), Some("Pitch accent mismatch (expected LH, heard HL)"));
        let _ = render_excluded_entries_list("Core 2k", &entries, theme::tokens(ResolvedTheme::Dark));
    }
}
