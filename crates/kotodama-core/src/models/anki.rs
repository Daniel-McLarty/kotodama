// SPDX-License-Identifier: MPL-2.0

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use anyhow::{Result, bail};
use chrono::{DateTime, Utc};
use kotodama_scoring::models::{PhoneticProfile, ReferenceRealization};
use serde::{Deserialize, Serialize};

/// Source location for reading graduated Anki cards and media files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeckSource {
    /// Local Anki SQLite collection copied to a temporary file before reading.
    LocalCollection {
        /// Path to the user's `collection.anki2` database file.
        collection_path: PathBuf,
        /// Path to the `collection.media` directory containing audio clips.
        media_dir: PathBuf,
    },
    /// Live AnkiConnect HTTP endpoint (typically `http://127.0.0.1:8765`).
    AnkiConnect {
        /// Base URL of the AnkiConnect server.
        endpoint_url: String,
        /// Cached path to Anki's `collection.media` directory discovered via AnkiConnect or configured by the user.
        #[serde(default)]
        media_dir: Option<PathBuf>,
    },
}

impl DeckSource {
    /// Returns the resolved `collection.media` directory path for this Anki source, if known.
    pub fn resolved_media_dir(&self) -> Option<PathBuf> {
        match self {
            Self::LocalCollection {
                collection_path,
                media_dir,
            } => {
                if !media_dir.as_os_str().is_empty() {
                    Some(media_dir.clone())
                } else if !collection_path.as_os_str().is_empty() {
                    Some(match collection_path.parent() {
                        Some(parent) if !parent.as_os_str().is_empty() => {
                            parent.join("collection.media")
                        }
                        _ => PathBuf::from("collection.media"),
                    })
                } else {
                    None
                }
            }
            Self::AnkiConnect { media_dir, .. } => media_dir
                .as_ref()
                .filter(|p| !p.as_os_str().is_empty())
                .cloned(),
        }
    }

    /// Updates the cached `collection.media` directory path on this Anki source.
    pub fn set_media_dir(&mut self, dir: PathBuf) {
        match self {
            Self::LocalCollection { media_dir, .. } => {
                *media_dir = dir;
            }
            Self::AnkiConnect { media_dir, .. } => {
                *media_dir = (!dir.as_os_str().is_empty()).then_some(dir);
            }
        }
    }
}

/// Maps Anki note field names to Kotodama's expected card fields.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldMapping {
    /// Note field containing the target word or expression.
    pub word_field: String,
    /// Note field containing the kana reading.
    pub kana_field: String,
    /// Optional note field containing an example sentence.
    pub sentence_field: Option<String>,
    /// Optional note field containing the kana or furigana reading for the example sentence.
    #[serde(default)]
    pub sentence_kana_field: Option<String>,
    /// Note field containing the `[sound:...]` tag for word audio.
    pub word_audio_field: String,
    /// Optional note field containing the `[sound:...]` tag for sentence audio.
    pub sentence_audio_field: Option<String>,
}

impl FieldMapping {
    /// Validates that required note field mappings are non-empty.
    pub fn validate(&self) -> Result<()> {
        if self.word_field.trim().is_empty() {
            bail!("Word / Expression field mapping cannot be empty");
        }
        if self.kana_field.trim().is_empty() {
            bail!("Kana Reading field mapping cannot be empty");
        }
        if self.word_audio_field.trim().is_empty() {
            bail!("Word Audio field mapping cannot be empty");
        }
        Ok(())
    }
}

/// Persisted configuration for a connected Anki deck.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeckConfig {
    /// Selected Anki deck name.
    pub deck_name: String,
    /// Underlying Anki data source.
    pub source: DeckSource,
    /// Field mapping used to extract words, kana, sentences, and audio.
    pub field_mapping: FieldMapping,
    /// Timestamp of the most recent successful sync.
    pub last_synced_at: Option<DateTime<Utc>>,
    /// Number of cards flagged by audio quality pre-flight validation.
    pub flagged_audio_count: usize,
}

impl DeckConfig {
    /// Validates deck selection, source configuration, and field mappings.
    pub fn validate(&self) -> Result<()> {
        if self.deck_name.trim().is_empty() {
            bail!("Deck name cannot be empty");
        }
        match &self.source {
            DeckSource::LocalCollection {
                collection_path,
                media_dir,
            } => {
                if collection_path.as_os_str().is_empty() {
                    bail!("Collection database path cannot be empty");
                }
                if media_dir.as_os_str().is_empty() {
                    bail!("Media directory path cannot be empty");
                }
            }
            DeckSource::AnkiConnect { endpoint_url, .. } => {
                let trimmed = endpoint_url.trim();
                if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
                    bail!("AnkiConnect endpoint URL must start with http:// or https://");
                }
            }
        }
        self.field_mapping.validate()
    }

    /// Returns the resolved `collection.media` directory path for this deck's source, if known.
    pub fn resolved_media_dir(&self) -> Option<PathBuf> {
        self.source.resolved_media_dir()
    }
}

/// Summary metadata for a single deck discovered in an Anki collection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnkiDeckSummary {
    /// Numeric Anki deck identifier.
    pub deck_id: i64,
    /// Display name of the deck using `::` as the hierarchy separator.
    pub name: String,
    /// Number of unique graduated (`queue = 2`) notes in this deck and its subdecks.
    pub learned_card_count: usize,
    /// Total number of cards in this deck and its subdecks.
    pub total_card_count: usize,
}

/// Note type definition and ordered field list from an Anki collection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnkiNoteType {
    /// Numeric Anki note type (model) identifier.
    pub id: i64,
    /// Human-readable name of the note type.
    pub name: String,
    /// Ordered list of field names belonging to this note type.
    pub field_names: Vec<String>,
}

/// Raw graduated Anki note fields prior to applying a user [`FieldMapping`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnkiRawNote {
    /// Representative Anki card ID (`cards.id`).
    pub card_id: i64,
    /// Anki note ID (`notes.id`).
    pub note_id: i64,
    /// Name of the deck containing this card.
    pub deck_name: String,
    /// Associated note type (model) ID.
    pub note_type_id: i64,
    /// Anki card queue state (`2` indicates a graduated review card).
    pub anki_queue: i32,
    /// Raw field values keyed by note field name.
    pub fields: BTreeMap<String, String>,
}

/// Discovered decks and note types loaded from an Anki collection source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnkiCollectionSummary {
    /// Source connection details used to inspect the collection.
    pub source: DeckSource,
    /// Discovered decks in the collection.
    pub decks: Vec<AnkiDeckSummary>,
    /// Discovered note types and their field names.
    pub note_types: Vec<AnkiNoteType>,
}

/// Aggregated audio pre-flight quality report for a deck's reference clips.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeckAudioReport {
    /// Total graduated cards inspected.
    pub total_cards: usize,
    /// Total audio clip references checked across all cards.
    pub total_clips_checked: usize,
    /// Number of cards with at least one flagged audio quality issue.
    pub flagged_cards: usize,
    /// Number of missing or unreadable clip references.
    pub missing_files: usize,
    /// Number of clips shorter than the minimum 200 ms threshold.
    pub too_short_clips: usize,
    /// Number of clips reaching digital clipping levels.
    pub clipped_clips: usize,
    /// Number of clips that failed audio decoding.
    pub decode_failures: usize,
    /// Number of clips flagged for canonical reading/phoneme mismatch against `jpreprocess`.
    #[serde(default)]
    pub canonical_mora_mismatches: usize,
    /// Number of clips flagged for canonical `H`/`L` pitch-accent mismatch against `jpreprocess`.
    #[serde(default)]
    pub canonical_pitch_mismatches: usize,
    /// Number of clips newly evaluated by the canonical reference verifier during this sync.
    #[serde(default)]
    pub verified_clips: usize,
    /// Number of clips whose canonical verification was reused from the SQLite SHA-256 cache.
    #[serde(default)]
    pub cached_verifications: usize,
    /// Number of cards automatically excluded due to failed canonical reference verification.
    #[serde(default)]
    pub auto_excluded_cards: usize,
}

impl DeckAudioReport {
    /// Returns `true` when any audio quality warning or error was detected.
    pub const fn has_issues(&self) -> bool {
        self.flagged_cards > 0
    }

    /// Formats a concise one-line summary of the deck audio pre-flight check.
    pub fn summary_line(&self) -> String {
        if self.total_cards == 0 {
            return "No learned cards checked yet.".to_string();
        }
        if !self.has_issues() {
            return format!(
                "All {} clips across {} learned cards passed audio checks.",
                self.total_clips_checked, self.total_cards
            );
        }

        if self.canonical_mora_mismatches == 0 && self.canonical_pitch_mismatches == 0 {
            return format!(
                "{} of {} cards flagged ({} missing, {} < 200ms, {} clipped, {} decode errors).",
                self.flagged_cards,
                self.total_cards,
                self.missing_files,
                self.too_short_clips,
                self.clipped_clips,
                self.decode_failures
            );
        }

        format!(
            "{} of {} cards flagged ({} missing, {} < 200ms, {} clipped, {} decode errors, {} reading mismatches, {} pitch mismatches; {} auto-excluded).",
            self.flagged_cards,
            self.total_cards,
            self.missing_files,
            self.too_short_clips,
            self.clipped_clips,
            self.decode_failures,
            self.canonical_mora_mismatches,
            self.canonical_pitch_mismatches,
            self.auto_excluded_cards
        )
    }
}

/// Summary of an incremental Anki deck import or sync into Kotodama's local SQLite store.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeckSyncReport {
    /// Name of the synced Anki deck.
    pub deck_name: String,
    /// Number of newly graduated cards added to local storage.
    pub added_cards: usize,
    /// Number of existing cards whose text, audio, or warning metadata changed.
    pub updated_cards: usize,
    /// Number of previously imported cards no longer present in the Anki deck.
    pub removed_cards: usize,
    /// Total graduated cards currently persisted for the deck after syncing.
    pub total_cards: usize,
    /// Number of per-deck excluded cards preserved across the sync.
    pub preserved_exclusions: usize,
    /// Number of local FSRS card scheduling states preserved across the sync.
    pub preserved_fsrs_states: usize,
    /// Audio pre-flight validation summary for the synced deck.
    pub audio_report: DeckAudioReport,
}

impl DeckSyncReport {
    /// Formats a concise one-line summary of an incremental Anki deck sync.
    pub fn summary_line(&self) -> String {
        format!(
            "Synced '{}': +{} new, {} updated, {} removed ({} total; {} FSRS states & {} exclusions preserved).",
            self.deck_name,
            self.added_cards,
            self.updated_cards,
            self.removed_cards,
            self.total_cards,
            self.preserved_fsrs_states,
            self.preserved_exclusions
        )
    }
}

/// Persisted deck workspace containing the active deck, field mappings, and card exclusions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeckWorkspaceConfig {
    /// Most recently configured active Anki deck.
    pub active_deck: Option<DeckConfig>,
    /// Per-deck saved field mappings keyed by deck name.
    pub saved_mappings: BTreeMap<String, FieldMapping>,
    /// Per-deck sets of Anki card IDs permanently excluded from Kotodama practice.
    #[serde(default)]
    pub excluded_card_ids: BTreeMap<String, BTreeSet<i64>>,
    /// Cached display labels for excluded Anki cards keyed by card ID.
    #[serde(default)]
    pub excluded_card_labels: BTreeMap<i64, String>,
    /// Optional human-readable reason explaining why an excluded card was flagged.
    #[serde(default)]
    pub excluded_card_reasons: BTreeMap<i64, String>,
}

impl DeckWorkspaceConfig {
    /// Returns `true` when `card_id` is excluded from practice in `deck_name`.
    pub fn is_card_excluded(&self, deck_name: &str, card_id: i64) -> bool {
        self.excluded_card_ids
            .get(deck_name)
            .is_some_and(|ids| ids.contains(&card_id))
    }

    /// Returns the count of excluded cards recorded for `deck_name`.
    pub fn excluded_count_for_deck(&self, deck_name: &str) -> usize {
        self.excluded_card_ids
            .get(deck_name)
            .map_or(0, BTreeSet::len)
    }

    /// Excludes `card_id` from `deck_name` with an optional display label, returning `true` if newly added.
    pub fn exclude_card(&mut self, deck_name: &str, card_id: i64, label: Option<String>) -> bool {
        self.exclude_card_with_reason(deck_name, card_id, label, None)
    }

    /// Excludes `card_id` from `deck_name` with an optional display label and failure reason.
    pub fn exclude_card_with_reason(
        &mut self,
        deck_name: &str,
        card_id: i64,
        label: Option<String>,
        reason: Option<String>,
    ) -> bool {
        if let Some(text) = label
            && !text.trim().is_empty()
        {
            self.excluded_card_labels.insert(card_id, text);
        }
        if let Some(reason_text) = reason
            && !reason_text.trim().is_empty()
        {
            self.excluded_card_reasons.insert(card_id, reason_text);
        }
        self.excluded_card_ids
            .entry(deck_name.to_string())
            .or_default()
            .insert(card_id)
    }

    /// Restores a previously excluded `card_id` back into `deck_name`, returning `true` if it was excluded.
    pub fn restore_card(&mut self, deck_name: &str, card_id: i64) -> bool {
        let Some(ids) = self.excluded_card_ids.get_mut(deck_name) else {
            return false;
        };
        let removed = ids.remove(&card_id);
        if ids.is_empty() {
            self.excluded_card_ids.remove(deck_name);
        }
        if removed && !self.is_card_excluded_anywhere(card_id) {
            self.excluded_card_labels.remove(&card_id);
            self.excluded_card_reasons.remove(&card_id);
        }
        removed
    }

    /// Restores all excluded cards for `deck_name`, returning how many cards were restored.
    pub fn restore_all_for_deck(&mut self, deck_name: &str) -> usize {
        let Some(removed_ids) = self.excluded_card_ids.remove(deck_name) else {
            return 0;
        };
        let count = removed_ids.len();
        for card_id in removed_ids {
            if !self.is_card_excluded_anywhere(card_id) {
                self.excluded_card_labels.remove(&card_id);
                self.excluded_card_reasons.remove(&card_id);
            }
        }
        count
    }

    /// Excludes every card in `cards` that carries audio quality warnings, returning how many were newly excluded.
    pub fn exclude_invalid_audio_cards(&mut self, deck_name: &str, cards: &[AnkiCard]) -> usize {
        let mut added = 0_usize;
        for card in cards {
            if card.has_audio_warnings() {
                let reason = card
                    .audio_issues
                    .first()
                    .map(AudioQualityIssue::summary);
                if self.exclude_card_with_reason(
                    deck_name,
                    card.card_id,
                    Some(card.display_label()),
                    reason,
                ) {
                    added = added.saturating_add(1);
                }
            }
        }
        added
    }

    /// Filters `cards` to exclude any card IDs listed as excluded for `deck_name`.
    pub fn filter_active_cards<'a>(&self, deck_name: &str, cards: &'a [AnkiCard]) -> Vec<&'a AnkiCard> {
        let Some(excluded) = self.excluded_card_ids.get(deck_name) else {
            return cards.iter().collect();
        };
        cards
            .iter()
            .filter(|card| !excluded.contains(&card.card_id))
            .collect()
    }

    /// Counts non-excluded cards in `cards` for `deck_name` without allocating a temporary `Vec`.
    pub fn active_card_count(&self, deck_name: &str, cards: &[AnkiCard]) -> usize {
        let Some(excluded) = self.excluded_card_ids.get(deck_name) else {
            return cards.len();
        };
        cards
            .iter()
            .filter(|card| !excluded.contains(&card.card_id))
            .count()
    }

    /// Returns sorted `(card_id, display_label)` entries for all excluded cards in `deck_name`.
    pub fn excluded_entries_for_deck(&self, deck_name: &str) -> Vec<(i64, String)> {
        self.excluded_entries_with_reasons_for_deck(deck_name)
            .into_iter()
            .map(|(id, label, _)| (id, label))
            .collect()
    }

    /// Returns sorted `(card_id, display_label, optional_reason)` entries for all excluded cards in `deck_name`.
    pub fn excluded_entries_with_reasons_for_deck(
        &self,
        deck_name: &str,
    ) -> Vec<(i64, String, Option<String>)> {
        let Some(excluded) = self.excluded_card_ids.get(deck_name) else {
            return Vec::new();
        };
        excluded
            .iter()
            .map(|&card_id| {
                let label = self
                    .excluded_card_labels
                    .get(&card_id)
                    .cloned()
                    .unwrap_or_else(|| format!("Card #{card_id}"));
                let reason = self
                    .excluded_card_reasons
                    .get(&card_id)
                    .filter(|r| !r.trim().is_empty())
                    .cloned();
                (card_id, label, reason)
            })
            .collect()
    }

    fn is_card_excluded_anywhere(&self, card_id: i64) -> bool {
        self.excluded_card_ids
            .values()
            .any(|ids| ids.contains(&card_id))
    }
}

/// Audio quality problems detected during pre-flight deck validation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AudioQualityIssue {
    /// Referenced media file could not be found in `collection.media`.
    MissingFile,
    /// Audio clip is shorter than the minimum usable threshold (200 ms).
    TooShort {
        /// Measured duration in milliseconds.
        duration_ms: u64,
    },
    /// Audio waveform reaches clipping levels near full scale.
    ClippedAudio {
        /// Normalized peak amplitude ratio (0.0 to 1.0+).
        peak_ratio: f32,
    },
    /// Audio file could not be decoded into PCM samples.
    DecodeFailed {
        /// Human-readable reason describing the decode failure.
        reason: String,
    },
    /// Reference clip did not match its canonical `jpreprocess` reading/phoneme target.
    CanonicalMoraMismatch {
        /// Reference clip mora clarity percentage against the canonical reading.
        mora_accuracy_percent: f32,
        /// Expected canonical kana reading.
        expected_kana: String,
        /// Summary of phonemes recognized by CTC.
        recognized_summary: String,
    },
    /// Reference clip did not match its canonical `jpreprocess` `H`/`L` pitch-accent pattern.
    CanonicalPitchMismatch {
        /// Expected canonical `H`/`L` pitch pattern.
        expected_pattern: String,
        /// Observed Viterbi `H`/`L` pitch pattern.
        observed_pattern: String,
        /// Concise diagnosis of the pitch mismatch.
        detail: String,
    },
}

impl AudioQualityIssue {
    /// Returns a concise, user-facing description of the audio quality issue.
    pub fn summary(&self) -> String {
        match self {
            Self::MissingFile => "Missing audio file".to_string(),
            Self::TooShort { duration_ms } => {
                format!("Too short ({duration_ms} ms < 200 ms)")
            }
            Self::ClippedAudio { peak_ratio } => {
                format!("Clipped audio (peak {peak_ratio:.2})")
            }
            Self::DecodeFailed { reason } => format!("Decode failed: {reason}"),
            Self::CanonicalMoraMismatch {
                mora_accuracy_percent,
                expected_kana,
                recognized_summary,
            } => {
                if recognized_summary.trim().is_empty() {
                    format!(
                        "Reading/audio mismatch ({mora_accuracy_percent:.0}% match for '{expected_kana}')"
                    )
                } else {
                    format!(
                        "Reading/audio mismatch ({mora_accuracy_percent:.0}% match for '{expected_kana}'; heard [{recognized_summary}])"
                    )
                }
            }
            Self::CanonicalPitchMismatch {
                expected_pattern,
                observed_pattern,
                detail,
            } => format!(
                "Pitch accent mismatch (expected {expected_pattern}, heard {observed_pattern}: {detail})"
            ),
        }
    }
}

/// Cached SQLite verification outcome for a reference audio clip keyed by `(audio_sha256, canonical_target_key)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReferenceVerificationRecord {
    /// Lowercase SHA-256 hex digest of the verified audio clip.
    pub audio_sha256: String,
    /// Deterministic key encoding canonical kana and `H`/`L` pitch pattern.
    pub canonical_target_key: String,
    /// Whether the reference audio passed canonical verification.
    pub passed: bool,
    /// Canonical mora clarity percentage (`0.0..=100.0`) measured on the reference clip.
    pub mora_accuracy_percent: Option<f32>,
    /// Whether the reference clip matched the canonical `H`/`L` pitch-accent pattern (`None` if unvoiced/skipped).
    pub pitch_matched: Option<bool>,
    /// Any canonical verification issues recorded for this clip.
    pub issues: Vec<AudioQualityIssue>,
    /// Acoustic kana and Viterbi `H`/`L` pitch realization observed on the verified native reference clip.
    #[serde(default)]
    pub reference_realization: Option<ReferenceRealization>,
    /// Semitone pitch-contrast magnitude measured across the canonical `H`/`L` contour.
    #[serde(default)]
    pub pitch_contrast_st: Option<f32>,
    /// UTC timestamp when this verification ran.
    pub verified_at: DateTime<Utc>,
}

/// Staged progress snapshot streamed from Anki import, deck sync, or background verification workers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportProgress {
    /// Human-readable label describing the active processing stage.
    pub stage_label: String,
    /// Number of items completed in the current stage.
    pub completed: usize,
    /// Total number of items in the current stage (`0` when indeterminate).
    pub total: usize,
}

impl ImportProgress {
    /// Returns normalized stage progress ratio clamped to `0.0..=1.0`.
    pub fn ratio(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            (self.completed as f32 / self.total as f32).clamp(0.0, 1.0)
        }
    }
}

/// Cached file-level audio validation metadata keyed by resolved file path to skip re-hashing unchanged files.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CachedAudioFileValidation {
    /// Normalized path string for the audio file on disk.
    pub file_path: String,
    /// File size in bytes at validation time.
    pub file_size: u64,
    /// Whole seconds since Unix epoch for the file modification timestamp.
    pub modified_secs: i64,
    /// Sub-second nanoseconds for the file modification timestamp.
    pub modified_nanos: u32,
    /// Lowercase hex SHA-256 digest computed from raw file bytes.
    pub audio_sha256: String,
    /// File-level pre-flight audio quality issues (`TooShort`, `ClippedAudio`, `DecodeFailed`).
    pub issues: Vec<AudioQualityIssue>,
}

/// Graduated Anki card imported into Kotodama for pronunciation practice.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnkiCard {
    /// Anki card ID (`cards.id`).
    pub card_id: i64,
    /// Anki note ID (`notes.id`).
    pub note_id: i64,
    /// Owning deck name.
    pub deck_name: String,
    /// Target Japanese word or expression.
    pub word: String,
    /// Target kana reading.
    pub kana: String,
    /// Optional example sentence text.
    pub sentence: Option<String>,
    /// Optional kana reading extracted for the example sentence.
    #[serde(default)]
    pub sentence_kana: Option<String>,
    /// Extracted audio filename for the word.
    pub word_audio: String,
    /// SHA-256 hex digest of the validated word audio file, if computed.
    #[serde(default)]
    pub word_audio_sha256: Option<String>,
    /// Optional extracted audio filename for the sentence.
    pub sentence_audio: Option<String>,
    /// SHA-256 hex digest of the validated sentence audio file, if computed.
    #[serde(default)]
    pub sentence_audio_sha256: Option<String>,
    /// Anki card queue state (`2` indicates a graduated review card).
    pub anki_queue: i32,
    /// Any audio quality issues discovered for this card's reference clips.
    pub audio_issues: Vec<AudioQualityIssue>,
    /// Most recent pitch accent error percentage recorded for this card.
    pub last_pitch_error_percent: Option<f32>,
    /// Deterministic phonetic hazard profile and difficulty score.
    #[serde(default)]
    pub phonetic_profile: Option<PhoneticProfile>,
}

impl AnkiCard {
    /// Anki queue value representing graduated cards in the review state.
    pub const LEARNED_QUEUE: i32 = 2;

    /// Returns `true` when the card is in Anki's graduated/learned review queue.
    #[cfg(test)]
    pub const fn is_learned(&self) -> bool {
        self.anki_queue == Self::LEARNED_QUEUE
    }

    /// Returns `true` when one or more reference audio quality issues were flagged.
    pub fn has_audio_warnings(&self) -> bool {
        !self.audio_issues.is_empty()
    }

    /// Formats a concise human-readable label for preview badges and exclusion lists.
    pub fn display_label(&self) -> String {
        super::format_card_display_label(self.card_id, &self.word, &self.kana)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::sample_time;

    fn valid_mapping() -> FieldMapping {
        FieldMapping {
            word_field: "Expression".to_string(),
            kana_field: "Reading".to_string(),
            sentence_field: Some("Sentence".to_string()),
            sentence_kana_field: None,
            word_audio_field: "WordAudio".to_string(),
            sentence_audio_field: Some("SentenceAudio".to_string()),
        }
    }

    #[test]
    fn field_mapping_validation_rejects_blank_required_fields() {
        let mut mapping = valid_mapping();
        assert!(mapping.validate().is_ok());

        mapping.word_field = "   ".to_string();
        assert!(mapping.validate().is_err());

        mapping.word_field = "Expression".to_string();
        mapping.kana_field.clear();
        assert!(mapping.validate().is_err());

        mapping.kana_field = "Reading".to_string();
        mapping.word_audio_field = "\t".to_string();
        assert!(mapping.validate().is_err());
    }

    #[test]
    fn deck_config_validation_checks_source_and_deck_name() {
        let config = DeckConfig {
            deck_name: "Core 2k".to_string(),
            source: DeckSource::LocalCollection {
                collection_path: PathBuf::from("/tmp/collection.anki2"),
                media_dir: PathBuf::from("/tmp/collection.media"),
            },
            field_mapping: valid_mapping(),
            last_synced_at: Some(sample_time()),
            flagged_audio_count: 2,
        };
        assert!(config.validate().is_ok());

        let bad_url = DeckConfig {
            deck_name: "Core 2k".to_string(),
            source: DeckSource::AnkiConnect {
                endpoint_url: "localhost:8765".to_string(),
                media_dir: None,
            },
            field_mapping: valid_mapping(),
            last_synced_at: None,
            flagged_audio_count: 0,
        };
        assert!(bad_url.validate().is_err());
    }

    #[test]
    fn anki_card_learned_and_warning_flags() {
        let card = AnkiCard {
            card_id: 101,
            note_id: 202,
            deck_name: "Core 2k".to_string(),
            word: "靴".to_string(),
            kana: "くつ".to_string(),
            sentence: None,
            sentence_kana: None,
            word_audio: "kutsu.mp3".to_string(),
            word_audio_sha256: None,
            sentence_audio: None,
            sentence_audio_sha256: None,
            anki_queue: AnkiCard::LEARNED_QUEUE,
            audio_issues: vec![AudioQualityIssue::TooShort { duration_ms: 140 }],
            last_pitch_error_percent: Some(12.5),
            phonetic_profile: None,
        };
        assert!(card.is_learned());
        assert!(card.has_audio_warnings());

        let new_card = AnkiCard {
            anki_queue: 0,
            audio_issues: Vec::new(),
            ..card
        };
        assert!(!new_card.is_learned());
        assert!(!new_card.has_audio_warnings());
    }

    #[test]
    fn deck_sync_report_formats_summary_line() {
        let report = DeckSyncReport {
            deck_name: "Core 2k".to_string(),
            added_cards: 5,
            updated_cards: 2,
            removed_cards: 1,
            total_cards: 120,
            preserved_exclusions: 3,
            preserved_fsrs_states: 40,
            audio_report: DeckAudioReport::default(),
        };
        assert_eq!(
            report.summary_line(),
            "Synced 'Core 2k': +5 new, 2 updated, 1 removed (120 total; 40 FSRS states & 3 exclusions preserved)."
        );
    }

    #[test]
    fn audio_quality_issue_summary_and_deck_report_format_concisely() {
        assert_eq!(AudioQualityIssue::MissingFile.summary(), "Missing audio file");
        assert_eq!(
            AudioQualityIssue::TooShort { duration_ms: 120 }.summary(),
            "Too short (120 ms < 200 ms)"
        );
        assert_eq!(
            AudioQualityIssue::ClippedAudio { peak_ratio: 1.0 }.summary(),
            "Clipped audio (peak 1.00)"
        );
        assert_eq!(
            AudioQualityIssue::DecodeFailed {
                reason: "bad header".to_string()
            }
            .summary(),
            "Decode failed: bad header"
        );

        let clean = DeckAudioReport {
            total_cards: 12,
            total_clips_checked: 20,
            ..DeckAudioReport::default()
        };
        assert!(!clean.has_issues());
        assert_eq!(
            clean.summary_line(),
            "All 20 clips across 12 learned cards passed audio checks."
        );

        let flagged = DeckAudioReport {
            total_cards: 12,
            total_clips_checked: 20,
            flagged_cards: 3,
            missing_files: 1,
            too_short_clips: 1,
            clipped_clips: 1,
            decode_failures: 0,
            ..DeckAudioReport::default()
        };
        assert!(flagged.has_issues());
        assert_eq!(
            flagged.summary_line(),
            "3 of 12 cards flagged (1 missing, 1 < 200ms, 1 clipped, 0 decode errors)."
        );
    }

    #[test]
    fn workspace_config_round_trip_and_legacy_deserialization() -> Result<()> {
        let mut config = DeckConfig {
            deck_name: "Core 2k".to_string(),
            source: DeckSource::AnkiConnect {
                endpoint_url: "http://127.0.0.1:8765".to_string(),
                media_dir: Some(PathBuf::from("/tmp/anki/collection.media")),
            },
            field_mapping: valid_mapping(),
            last_synced_at: Some(sample_time()),
            flagged_audio_count: 1,
        };
        assert_eq!(
            config.resolved_media_dir(),
            Some(PathBuf::from("/tmp/anki/collection.media"))
        );
        config
            .source
            .set_media_dir(PathBuf::from("/tmp/anki2/collection.media"));
        assert_eq!(
            config.resolved_media_dir(),
            Some(PathBuf::from("/tmp/anki2/collection.media"))
        );

        let local_empty_media = DeckSource::LocalCollection {
            collection_path: PathBuf::from("/tmp/profile/collection.anki2"),
            media_dir: PathBuf::new(),
        };
        assert_eq!(
            local_empty_media.resolved_media_dir(),
            Some(PathBuf::from("/tmp/profile/collection.media"))
        );

        let mut saved_mappings = BTreeMap::new();
        saved_mappings.insert("Core 2k".to_string(), valid_mapping());
        let workspace = DeckWorkspaceConfig {
            active_deck: Some(config),
            saved_mappings,
            excluded_card_ids: BTreeMap::from([(
                "Core 2k".to_string(),
                BTreeSet::from([101_i64, 202_i64]),
            )]),
            excluded_card_labels: BTreeMap::from([
                (101_i64, "靴 (くつ)".to_string()),
                (202_i64, "橋 (はし)".to_string()),
            ]),
            excluded_card_reasons: BTreeMap::new(),
        };

        let encoded = serde_json::to_string(&workspace)?;
        let decoded: DeckWorkspaceConfig = serde_json::from_str(&encoded)?;
        assert_eq!(workspace, decoded);

        let v08_deck_json = r#"{
            "deck_name": "Legacy Deck",
            "source": { "AnkiConnect": { "endpoint_url": "http://127.0.0.1:8765" } },
            "field_mapping": {
                "word_field": "Expression",
                "kana_field": "Reading",
                "sentence_field": "Sentence",
                "word_audio_field": "WordAudio",
                "sentence_audio_field": null
            },
            "last_synced_at": null,
            "flagged_audio_count": 0
        }"#;
        let legacy_config: DeckConfig = serde_json::from_str(v08_deck_json)?;
        assert_eq!(legacy_config.resolved_media_dir(), None);
        assert_eq!(legacy_config.field_mapping.sentence_kana_field, None);

        let v08_card_json = r#"{
            "card_id": 1,
            "note_id": 2,
            "deck_name": "Legacy Deck",
            "word": "水",
            "kana": "みず",
            "sentence": "水を飲む。",
            "word_audio": "mizu.mp3",
            "sentence_audio": "mizu_s.mp3",
            "anki_queue": 2,
            "audio_issues": [],
            "last_pitch_error_percent": null
        }"#;
        let legacy_card: AnkiCard = serde_json::from_str(v08_card_json)?;
        assert_eq!(legacy_card.sentence_kana, None);
        assert_eq!(legacy_card.word_audio_sha256, None);
        assert_eq!(legacy_card.sentence_audio_sha256, None);
        Ok(())
    }

    #[test]
    fn deck_workspace_exclusions_filter_active_queue_and_migrate_legacy_json() -> Result<()> {
        let legacy_json = r#"{
            "active_deck": null,
            "saved_mappings": {}
        }"#;
        let mut workspace: DeckWorkspaceConfig = serde_json::from_str(legacy_json)?;
        assert!(workspace.excluded_card_ids.is_empty());

        let clean_card = AnkiCard {
            card_id: 1,
            note_id: 10,
            deck_name: "Core 2k".to_string(),
            word: "水".to_string(),
            kana: "みず".to_string(),
            sentence: None,
            sentence_kana: None,
            word_audio: "mizu.mp3".to_string(),
            word_audio_sha256: None,
            sentence_audio: None,
            sentence_audio_sha256: None,
            anki_queue: AnkiCard::LEARNED_QUEUE,
            audio_issues: Vec::new(),
            last_pitch_error_percent: None,
            phonetic_profile: None,
        };
        let bad_card = AnkiCard {
            card_id: 2,
            note_id: 20,
            deck_name: "Core 2k".to_string(),
            word: "靴".to_string(),
            kana: "くつ".to_string(),
            sentence: None,
            sentence_kana: None,
            word_audio: "missing.mp3".to_string(),
            word_audio_sha256: None,
            sentence_audio: None,
            sentence_audio_sha256: None,
            anki_queue: AnkiCard::LEARNED_QUEUE,
            audio_issues: vec![AudioQualityIssue::MissingFile],
            last_pitch_error_percent: None,
            phonetic_profile: None,
        };
        let cards = vec![clean_card.clone(), bad_card.clone()];

        assert_eq!(workspace.filter_active_cards("Core 2k", &cards).len(), 2);
        assert_eq!(workspace.active_card_count("Core 2k", &cards), 2);
        assert_eq!(
            workspace.exclude_invalid_audio_cards("Core 2k", &cards),
            1
        );
        assert!(workspace.is_card_excluded("Core 2k", 2));
        assert!(!workspace.is_card_excluded("Core 2k", 1));
        assert_eq!(workspace.excluded_count_for_deck("Core 2k"), 1);
        assert_eq!(workspace.active_card_count("Core 2k", &cards), 1);
        assert_eq!(
            workspace.excluded_entries_for_deck("Core 2k"),
            vec![(2, "靴 (くつ)".to_string())]
        );

        let active = workspace.filter_active_cards("Core 2k", &cards);
        assert_eq!(active, vec![&clean_card]);

        assert!(workspace.restore_card("Core 2k", 2));
        assert!(!workspace.is_card_excluded("Core 2k", 2));
        assert_eq!(workspace.excluded_count_for_deck("Core 2k"), 0);
        assert_eq!(workspace.filter_active_cards("Core 2k", &cards).len(), 2);

        assert!(workspace.exclude_card("Core 2k", 1, Some(clean_card.display_label())));
        assert_eq!(workspace.restore_all_for_deck("Core 2k"), 1);
        assert_eq!(workspace.excluded_count_for_deck("Core 2k"), 0);
        Ok(())
    }
}
