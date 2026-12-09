// SPDX-License-Identifier: MPL-2.0

//! Built-in Japanese phonetics micro-lessons, interactive kana/mora reference table,
//! and Anki deck audio example matching.

mod examples;
mod lessons;
mod mora_chart;

pub use examples::{find_deck_examples_for_lesson, find_deck_examples_for_mora};
pub use lessons::{MICRO_LESSONS, all_micro_lessons, find_micro_lesson};
pub use mora_chart::{
    MORA_CHART, all_mora_entries, find_mora_entry, mora_entries_by_category,
};

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use crate::models::{AnkiCard, AudioQualityIssue, MoraChartCategory};

    use super::*;

    fn sample_card(card_id: i64, word: &str, kana: &str, audio: &str) -> AnkiCard {
        AnkiCard {
            card_id,
            note_id: card_id,
            deck_name: "Core 2k".to_string(),
            word: word.to_string(),
            kana: kana.to_string(),
            sentence: None,
            sentence_kana: None,
            word_audio: audio.to_string(),
            word_audio_sha256: None,
            sentence_audio: None,
            sentence_audio_sha256: None,
            anki_queue: AnkiCard::LEARNED_QUEUE,
            audio_issues: Vec::new(),
            last_pitch_error_percent: None,
            phonetic_profile: None,
        }
    }

    #[test]
    fn micro_lessons_cover_all_six_curriculum_guides() {
        let lessons = all_micro_lessons();
        assert_eq!(lessons.len(), 6);
        for (idx, lesson) in lessons.iter().enumerate() {
            assert_eq!(lesson.number as usize, idx + 1);
            assert!(!lesson.title.is_empty());
            assert!(!lesson.sections.is_empty());
            assert!(!lesson.example_patterns.is_empty());
            for section in lesson.sections {
                assert!(!section.heading.is_empty());
                assert!(!section.body.is_empty());
                assert!(!section.diagrams.is_empty());
                for diagram in section.diagrams {
                    assert!(!diagram.morae.is_empty());
                }
            }
        }
        assert!(find_micro_lesson("vowel-devoicing").is_some());
    }

    #[test]
    fn mora_chart_contains_complete_gojuon_dakuten_yoon_and_special_morae() {
        assert_eq!(
            mora_entries_by_category(MoraChartCategory::Gojuon).len(),
            45
        );
        assert_eq!(
            mora_entries_by_category(MoraChartCategory::DakutenHandakuten).len(),
            25
        );
        assert_eq!(mora_entries_by_category(MoraChartCategory::Yoon).len(), 33);
        assert_eq!(
            mora_entries_by_category(MoraChartCategory::SpecialMorae).len(),
            3
        );
        assert_eq!(all_mora_entries().len(), 106);

        let unique_kana: HashSet<&str> = all_mora_entries().iter().map(|e| e.kana).collect();
        assert_eq!(unique_kana.len(), 106);

        for entry in all_mora_entries() {
            assert!(!entry.ipa.is_empty());
            assert!(!entry.articulation.is_empty());
            assert!(!entry.english_trap.is_empty());
            assert!(!entry.allophones_and_variations.is_empty());
        }

        let fu = find_mora_entry("ふ").expect("ふ entry exists");
        assert!(fu.ipa.contains("ɸɯ"));
        let ra = find_mora_entry("ら").expect("ら entry exists");
        assert!(ra.ipa.contains('ɾ'));
        let ga = find_mora_entry("が").expect("が entry exists");
        assert!(ga.ipa.contains('ŋ'));
    }

    #[test]
    fn deck_example_matcher_matches_mora_and_prioritizes_clean_audio() {
        let mut flagged = sample_card(1, "布団", "ふとん", "futon_bad.mp3");
        flagged
            .audio_issues
            .push(AudioQualityIssue::ClippedAudio { peak_ratio: 1.0 });
        let clean_short = sample_card(2, "冬", "ふゆ", "fuyu.mp3");
        let clean_kata = sample_card(3, "フルーツ", "フルーツ", "fruits.mp3");

        let cards = vec![flagged, clean_kata, clean_short];
        let matches = find_deck_examples_for_mora(&cards, "ふ", 5);
        assert_eq!(matches.len(), 3);
        assert_eq!(matches[0].card_id, 2);
        assert_eq!(matches[1].card_id, 3);
        assert_eq!(matches[2].card_id, 1);

        let long_matches = find_deck_examples_for_mora(&cards, "ー", 5);
        assert_eq!(long_matches.len(), 1);
        assert_eq!(long_matches[0].card_id, 3);
    }

    #[test]
    fn deck_example_matcher_matches_lesson_patterns() {
        let cards = vec![
            sample_card(10, "好き", "すき", "suki.mp3"),
            sample_card(11, "靴", "くつ", "kutsu.mp3"),
            sample_card(12, "桜", "さくら", "sakura.mp3"),
        ];
        let devoicing = find_micro_lesson("vowel-devoicing").expect("lesson 4 exists");
        let matches = find_deck_examples_for_lesson(&cards, devoicing, 4);
        let matched_ids: Vec<i64> = matches.iter().map(|m| m.card_id).collect();
        assert_eq!(matched_ids, vec![10, 11]);
    }
}
