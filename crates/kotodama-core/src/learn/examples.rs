// SPDX-License-Identifier: MPL-2.0

use std::collections::HashSet;

use crate::models::{AnkiCard, DeckAudioExample, MicroLesson};

const LONG_VOWEL_DIGRAPHS: &[&str] = &[
    "ー", "ああ", "いい", "うう", "ええ", "おお", "おう", "えい", "かあ", "きい", "くう", "けえ",
    "こう", "さあ", "しい", "すう", "せえ", "そう", "たあ", "ちい", "つう", "てえ", "とう",
];

fn normalize_to_hiragana(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            '\u{30A1}'..='\u{30F6}' => char::from_u32(ch as u32 - 0x60).unwrap_or(ch),
            _ => ch,
        })
        .collect()
}

fn card_to_example(card: &AnkiCard, matched_token: String) -> DeckAudioExample {
    DeckAudioExample {
        card_id: card.card_id,
        word: card.word.clone(),
        kana: card.kana.clone(),
        audio_filename: card.word_audio.clone(),
        sentence: card.sentence.clone(),
        sentence_audio: card.sentence_audio.clone(),
        matched_token,
    }
}

fn sorted_candidate_cards(cards: &[AnkiCard]) -> Vec<&AnkiCard> {
    let mut candidates: Vec<&AnkiCard> = cards
        .iter()
        .filter(|card| !card.word_audio.trim().is_empty())
        .collect();
    candidates.sort_by_key(|card| {
        (
            card.has_audio_warnings(),
            card.kana.chars().count(),
            card.card_id,
        )
    });
    candidates
}

/// Finds up to `limit` playable Anki deck audio examples containing `mora_kana`.
pub fn find_deck_examples_for_mora(
    cards: &[AnkiCard],
    mora_kana: &str,
    limit: usize,
) -> Vec<DeckAudioExample> {
    if limit == 0 || mora_kana.trim().is_empty() {
        return Vec::new();
    }
    let normalized_mora = normalize_to_hiragana(mora_kana.trim());
    let mut seen_cards = HashSet::new();
    let mut results = Vec::new();

    for card in sorted_candidate_cards(cards) {
        if results.len() >= limit {
            break;
        }
        if !seen_cards.insert(card.card_id) {
            continue;
        }
        let normalized_kana = normalize_to_hiragana(&card.kana);
        let matches = if normalized_mora == "ー" {
            LONG_VOWEL_DIGRAPHS
                .iter()
                .any(|pattern| normalized_kana.contains(pattern))
        } else {
            normalized_kana.contains(&normalized_mora)
        };
        if matches {
            results.push(card_to_example(card, mora_kana.to_string()));
        }
    }

    results
}

/// Finds up to `limit` playable Anki deck audio examples illustrating `lesson`.
pub fn find_deck_examples_for_lesson(
    cards: &[AnkiCard],
    lesson: &MicroLesson,
    limit: usize,
) -> Vec<DeckAudioExample> {
    if limit == 0 {
        return Vec::new();
    }
    let mut seen_cards = HashSet::new();
    let mut results = Vec::new();
    let candidates = sorted_candidate_cards(cards);

    for pattern in lesson.example_patterns {
        let normalized_pattern = normalize_to_hiragana(pattern);
        for card in &candidates {
            if results.len() >= limit {
                return results;
            }
            if seen_cards.contains(&card.card_id) {
                continue;
            }
            let normalized_word_kana = normalize_to_hiragana(&card.kana);
            let normalized_sentence_kana = card
                .sentence_kana
                .as_deref()
                .map(normalize_to_hiragana)
                .unwrap_or_default();
            if normalized_word_kana.contains(&normalized_pattern)
                || normalized_sentence_kana.contains(&normalized_pattern)
            {
                seen_cards.insert(card.card_id);
                results.push(card_to_example(card, (*pattern).to_string()));
            }
        }
    }

    results
}
