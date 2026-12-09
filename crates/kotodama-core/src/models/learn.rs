// SPDX-License-Identifier: MPL-2.0

use serde::{Deserialize, Serialize};

/// Category grouping for entries in the interactive Kana & Mora Pronunciation Chart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MoraChartCategory {
    /// Basic 46 gojūon morae (`あ` through `を`).
    Gojuon,
    /// Voiced and semi-voiced morae (`が`-row through `ぱ`-row).
    DakutenHandakuten,
    /// Palatalized glide combinations (`きゃ`, `しゃ`, `ちゃ`, etc.).
    Yoon,
    /// Timing and nasal morae (`っ`, `ん`, and long-vowel `ー`).
    SpecialMorae,
}

impl MoraChartCategory {
    /// All categories in display order.
    pub const ALL: [Self; 4] = [
        Self::Gojuon,
        Self::DakutenHandakuten,
        Self::Yoon,
        Self::SpecialMorae,
    ];

    /// Human-readable tab label for the category.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Gojuon => "Gojūon (Basic)",
            Self::DakutenHandakuten => "Dakuten / Handakuten",
            Self::Yoon => "Yōon (Glides)",
            Self::SpecialMorae => "Special Morae (っ / ん / ー)",
        }
    }
}

/// Single mora cell inside a [`PitchDiagramSpec`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PitchMoraSpec {
    /// Kana text for this mora (for example, `"は"` or `"しゃ"`).
    pub kana: &'static str,
    /// Whether this mora is pronounced at the high (`H`) pitch level.
    pub is_high: bool,
    /// Whether a pitch accent drop (`滝`) occurs immediately after this mora.
    pub drop_after: bool,
}

/// Specification for a visual kana pitch-shape diagram embedded in a micro-lesson.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PitchDiagramSpec {
    /// Display orthography (kanji/kana, for example, `"橋"` or `"食べない"`).
    pub word: &'static str,
    /// Full kana reading matching the diagram morae.
    pub kana: &'static str,
    /// Ordered mora pitch cells rendered left-to-right.
    pub morae: &'static [PitchMoraSpec],
    /// Concise pattern badge (for example, `"Odaka [2]"` or `"Heiban [0]"`).
    pub pattern_label: &'static str,
    /// Short English gloss or grammatical note.
    pub gloss: &'static str,
}

/// Concrete rule takeaway inside a [`LessonSection`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LessonRule {
    /// Short rule headline.
    pub title: &'static str,
    /// Plain-language explanation of the rule and how to apply it.
    pub detail: &'static str,
}

/// Thematic subsection inside a [`MicroLesson`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LessonSection {
    /// Section heading.
    pub heading: &'static str,
    /// Teaching prose explaining the phonetic concept.
    pub body: &'static str,
    /// Structured rules summarizing actionable takeaways.
    pub rules: &'static [LessonRule],
    /// Visual pitch-shape diagrams illustrating this section.
    pub diagrams: &'static [PitchDiagramSpec],
}

/// Complete built-in phonetics micro-lesson guide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MicroLesson {
    /// Stable slug identifier (for example, `"four-pitch-patterns"`).
    pub id: &'static str,
    /// 1-based curriculum order number (`1..=6`).
    pub number: u8,
    /// Lesson title shown in navigation and headers.
    pub title: &'static str,
    /// Short subtitle summarizing the lesson scope.
    pub subtitle: &'static str,
    /// One-sentence summary displayed on lesson cards.
    pub summary: &'static str,
    /// Ordered teaching sections with rules and pitch diagrams.
    pub sections: &'static [LessonSection],
    /// Kana patterns used to surface matching examples from the user's Anki deck.
    pub example_patterns: &'static [&'static str],
}

/// Reference entry for a single Japanese kana/mora in the pronunciation chart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MoraReferenceEntry {
    /// Primary hiragana symbol (or `"ー"` for long vowels).
    pub kana: &'static str,
    /// Corresponding katakana symbol.
    pub katakana: &'static str,
    /// Hepburn-style romaji label.
    pub romaji: &'static str,
    /// Gojūon row or grouping label (for example, `"は-row"`).
    pub row_label: &'static str,
    /// Chart category for filtering/tabs.
    pub category: MoraChartCategory,
    /// Primary IPA transcription.
    pub ipa: &'static str,
    /// Physical articulation mechanics (lips, tongue, airflow, timing).
    pub articulation: &'static str,
    /// Common English-speaker interference trap to avoid.
    pub english_trap: &'static str,
    /// Native speaker allophones, devoicing rules, and positional variations.
    pub allophones_and_variations: &'static str,
    /// Optional ID of the micro-lesson that covers this mora in depth.
    pub related_lesson_id: Option<&'static str>,
}

/// Playable example clip matched from the user's imported Anki deck.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeckAudioExample {
    /// Anki card ID owning this example.
    pub card_id: i64,
    /// Target word or expression.
    pub word: String,
    /// Kana reading of the card.
    pub kana: String,
    /// Audio filename inside Anki's `collection.media` directory.
    pub audio_filename: String,
    /// Optional example sentence text.
    pub sentence: Option<String>,
    /// Optional sentence audio filename inside `collection.media`.
    pub sentence_audio: Option<String>,
    /// Pattern or mora that matched this card.
    pub matched_token: String,
}
