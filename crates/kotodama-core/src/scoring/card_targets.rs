// SPDX-License-Identifier: MPL-2.0

//! Anki-card G2P and mora target resolution helpers.

use anyhow::Result;
use kotodama_scoring::g2p::analyze_japanese_text;
use kotodama_scoring::hazards::{
    analyze_utterance_hazards, apply_minimal_pair_hazard, detect_minimal_pair_indices,
};
use kotodama_scoring::mora::{normalize_to_hiragana, segment_kana_into_morae};
use kotodama_scoring::text::{
    clean_anki_field_text, extract_kana_reading_from_anki_text, split_dialogue_turns,
    strip_parenthetical_annotations,
};

use crate::models::{
    AnkiCard, CanonicalUtterance, MoraTargetResolution, PracticeTargetClip, WordParticlePhrase,
};

/// Japanese particles matched directly after a target word for phrase slicing and particle contrast drills.
pub const SUPPORTED_PARTICLES: [&str; 11] = [
    "から", "まで", "が", "を", "に", "は", "も", "へ", "で", "と", "の",
];

/// Extracts a target word + trailing particle pairing (and optional canonical sentence mora span) from `card`.
pub fn extract_word_particle_phrase(
    card: &AnkiCard,
    word_utt: Option<&CanonicalUtterance>,
    sentence_utt: Option<&CanonicalUtterance>,
) -> Option<WordParticlePhrase> {
    let raw_sentence = card
        .sentence
        .as_deref()
        .map(clean_anki_field_text)
        .filter(|s| !s.trim().is_empty())?;
    let clean_sentence = strip_parenthetical_annotations(&raw_sentence);

    let clean_word = clean_anki_field_text(&card.word);
    let explicit_kana = extract_kana_reading_from_anki_text(&card.kana);

    let mut matched: Option<(String, &'static str)> = None;
    for candidate in [clean_word.as_str(), explicit_kana.as_str()] {
        let base = candidate.trim();
        if base.is_empty() {
            continue;
        }
        if let Some(found) = find_word_plus_particle_in_text(&clean_sentence, base) {
            matched = Some(found);
            break;
        }
    }
    let (target_phrase, particle) = matched?;
    let particle_morae = segment_kana_into_morae(particle);

    let sentence_mora_range = match (word_utt, sentence_utt) {
        (Some(w_utt), Some(s_utt)) if !w_utt.morae.is_empty() && !s_utt.morae.is_empty() => {
            find_word_particle_mora_range(&w_utt.canonical_kana, particle, s_utt)
        }
        _ => None,
    };

    Some(WordParticlePhrase {
        target_phrase,
        particle_surface: particle.to_string(),
        particle_morae,
        sentence_text: clean_sentence,
        sentence_mora_range,
    })
}

fn find_word_plus_particle_in_text(text: &str, base: &str) -> Option<(String, &'static str)> {
    for (byte_idx, _) in text.match_indices(base) {
        let after = &text[byte_idx + base.len()..];
        for &particle in &SUPPORTED_PARTICLES {
            if after.starts_with(particle) {
                return Some((format!("{base}{particle}"), particle));
            }
        }
    }
    None
}

fn particle_canonical_mora_alternatives(particle: &str) -> Vec<Vec<&'static str>> {
    match particle {
        "は" => vec![vec!["わ"], vec!["は"]],
        "へ" => vec![vec!["え"], vec!["へ"]],
        "を" => vec![vec!["お"], vec!["を"]],
        "が" => vec![vec!["が"]],
        "に" => vec![vec!["に"]],
        "も" => vec![vec!["も"]],
        "で" => vec![vec!["で"]],
        "と" => vec![vec!["と"]],
        "の" => vec![vec!["の"]],
        "から" => vec![vec!["か", "ら"]],
        "まで" => vec![vec!["ま", "で"]],
        _ => Vec::new(),
    }
}

fn find_word_particle_mora_range(
    word_canonical_kana: &str,
    particle: &str,
    sentence_utt: &CanonicalUtterance,
) -> Option<(usize, usize)> {
    let word_mora_len = segment_kana_into_morae(&normalize_to_hiragana(word_canonical_kana)).len();
    if word_mora_len == 0 {
        return None;
    }
    let particle_alts = particle_canonical_mora_alternatives(particle);
    let sent_morae: Vec<&str> = sentence_utt.morae.iter().map(|m| m.kana.as_str()).collect();

    for p_alt in &particle_alts {
        let total_len = word_mora_len + p_alt.len();
        if total_len > sent_morae.len() {
            continue;
        }
        for start in 0..=sent_morae.len() - total_len {
            let word_slice = sent_morae[start..start + word_mora_len].concat();
            if !readings_compatible(&word_slice, word_canonical_kana) {
                continue;
            }
            let tail = &sent_morae[start + word_mora_len..start + total_len];
            if tail == p_alt.as_slice() {
                return Some((start, start + total_len));
            }
        }
    }
    None
}

/// Resolves the canonical `jpreprocess` G2P and pitch-accent target for `card` under `clip`.
pub fn resolve_canonical_card_target(
    card: &AnkiCard,
    clip: PracticeTargetClip,
) -> Result<Option<CanonicalUtterance>> {
    let explicit_word_kana = extract_kana_reading_from_anki_text(&card.kana);

    match clip {
        PracticeTargetClip::Word => {
            let clean_word = clean_anki_field_text(&card.word);
            if !clean_word.trim().is_empty()
                && let Ok(word_utterance) = analyze_japanese_text(&clean_word)
                && (explicit_word_kana.trim().is_empty()
                    || readings_compatible(&word_utterance.canonical_kana, &explicit_word_kana))
            {
                return Ok(Some(word_utterance));
            }
            if !explicit_word_kana.trim().is_empty()
                && let Ok(kana_utterance) = analyze_japanese_text(&explicit_word_kana)
            {
                return Ok(Some(kana_utterance));
            }
            if !clean_word.trim().is_empty() {
                return analyze_japanese_text(&clean_word).map(Some);
            }
            Ok(None)
        }
        PracticeTargetClip::Sentence => {
            if let Some(sentence) = card
                .sentence
                .as_deref()
                .map(clean_anki_field_text)
                .filter(|s| !s.trim().is_empty())
                && let Ok(sentence_utterance) = analyze_japanese_text(&sentence)
            {
                return Ok(Some(sentence_utterance));
            }
            if let Some(sentence_kana) = card
                .sentence_kana
                .as_deref()
                .map(extract_kana_reading_from_anki_text)
                .filter(|s| !s.trim().is_empty())
                && let Ok(kana_utterance) = analyze_japanese_text(&sentence_kana)
            {
                return Ok(Some(kana_utterance));
            }
            Ok(None)
        }
    }
}

/// Resolves the primary canonical target plus any individual dialogue-turn targets for `card` under `clip`.
pub fn resolve_canonical_card_target_candidates(
    card: &AnkiCard,
    clip: PracticeTargetClip,
) -> Result<Vec<CanonicalUtterance>> {
    let mut candidates = Vec::new();
    let mut seen_keys = Vec::new();

    if let Some(primary) = resolve_canonical_card_target(card, clip)? {
        seen_keys.push(primary.canonical_target_key());
        candidates.push(primary);
    }

    if clip == PracticeTargetClip::Sentence {
        let raw_sentence = card
            .sentence
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(clean_anki_field_text)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                card.sentence_kana
                    .as_deref()
                    .map(extract_kana_reading_from_anki_text)
                    .filter(|s| !s.trim().is_empty())
            });

        if let Some(sentence_text) = raw_sentence {
            let without_parens = strip_parenthetical_annotations(&sentence_text);
            let turns = split_dialogue_turns(&without_parens);
            for turn in turns {
                if let Ok(turn_utt) = analyze_japanese_text(&turn)
                    && !turn_utt.morae.is_empty()
                {
                    let key = turn_utt.canonical_target_key();
                    if !seen_keys.contains(&key) {
                        seen_keys.push(key);
                        candidates.push(turn_utt);
                    }
                }
            }
        }

        if let Ok(Some(word_utt)) = resolve_canonical_card_target(card, PracticeTargetClip::Word)
            && !word_utt.morae.is_empty()
        {
            let key = word_utt.canonical_target_key();
            if !seen_keys.contains(&key) {
                seen_keys.push(key);
                candidates.push(word_utt);
            }
        }
    }

    Ok(candidates)
}

/// Scans every card in `cards` with canonical G2P (< 10 ms per deck, zero ONNX inference)
/// and populates `phonetic_profile` including deck-internal minimal pairs.
pub fn annotate_deck_phonetic_profiles(cards: &mut [AnkiCard]) {
    let utterances: Vec<Option<CanonicalUtterance>> = cards
        .iter()
        .map(|card| resolve_canonical_card_target(card, PracticeTargetClip::Word).ok().flatten())
        .collect();
    let utt_refs: Vec<Option<&CanonicalUtterance>> = utterances.iter().map(Option::as_ref).collect();
    let minimal_flags = detect_minimal_pair_indices(&utt_refs);

    for (idx, card) in cards.iter_mut().enumerate() {
        if let Some(utt) = &utterances[idx] {
            let mut profile = analyze_utterance_hazards(utt);
            if minimal_flags[idx] {
                apply_minimal_pair_hazard(&mut profile);
            }
            card.phonetic_profile = Some(profile);
        }
    }
}

/// Resolves the scorable Japanese kana sequence and canonical G2P target for `card` under `clip`.
pub fn resolve_card_mora_target(card: &AnkiCard, clip: PracticeTargetClip) -> MoraTargetResolution {
    let is_sentence = clip == PracticeTargetClip::Sentence;
    if let Ok(Some(canonical)) = resolve_canonical_card_target(card, clip)
        && !canonical.morae.is_empty()
    {
        return MoraTargetResolution::Ready {
            kana: canonical.canonical_kana.clone(),
            is_sentence,
            canonical: Some(canonical),
        };
    }

    if clip == PracticeTargetClip::Word {
        let extracted = extract_kana_reading_from_anki_text(&card.kana);
        let fallback = if extracted.trim().is_empty() {
            card.kana.trim().to_string()
        } else {
            extracted
        };
        return MoraTargetResolution::Ready {
            kana: fallback,
            is_sentence: false,
            canonical: None,
        };
    }

    MoraTargetResolution::DeriveFromReferenceAudio {
        sentence_text: card.sentence.clone().unwrap_or_default(),
    }
}

fn readings_compatible(g2p_kana: &str, card_kana: &str) -> bool {
    let left = expand_reading_for_comparison(g2p_kana);
    let right = expand_reading_for_comparison(card_kana);
    !left.is_empty() && left == right
}

fn expand_reading_for_comparison(raw: &str) -> String {
    let morae = segment_kana_into_morae(&normalize_to_hiragana(raw));
    let mut out = String::new();
    let mut last_vowel: Option<&'static str> = None;
    for mora in morae {
        if mora == "ー" {
            if let Some(v) = last_vowel {
                out.push_str(v);
            }
            continue;
        }
        let normalized = match mora.as_str() {
            "を" => "お",
            "ぢ" => "じ",
            "づ" => "ず",
            "ぢゃ" => "じゃ",
            "ぢゅ" => "じゅ",
            "ぢょ" => "じょ",
            other => other,
        };
        if out.ends_with('お') && normalized == "う" {
            out.push('お');
            last_vowel = Some("お");
            continue;
        }
        if out.ends_with('え') && normalized == "い" {
            out.push('え');
            last_vowel = Some("え");
            continue;
        }
        last_vowel = mora_trailing_vowel(normalized);
        out.push_str(normalized);
    }
    out
}

fn mora_trailing_vowel(mora: &str) -> Option<&'static str> {
    let last_char = mora.chars().last()?;
    match last_char {
        'あ' | 'か' | 'が' | 'さ' | 'ざ' | 'た' | 'だ' | 'な' | 'は' | 'ば' | 'ぱ' | 'ま'
        | 'や' | 'ゃ' | 'ら' | 'わ' | 'ぁ' => Some("あ"),
        'い' | 'き' | 'ぎ' | 'し' | 'じ' | 'ち' | 'ぢ' | 'に' | 'ひ' | 'び' | 'ぴ' | 'み'
        | 'り' | 'ぃ' => Some("い"),
        'う' | 'く' | 'ぐ' | 'す' | 'ず' | 'つ' | 'づ' | 'ぬ' | 'ふ' | 'ぶ' | 'ぷ' | 'む'
        | 'ゆ' | 'ゅ' | 'る' | 'ゔ' | 'ぅ' => Some("う"),
        'え' | 'け' | 'げ' | 'せ' | 'ぜ' | 'て' | 'で' | 'ね' | 'へ' | 'べ' | 'ぺ' | 'め'
        | 'れ' | 'ぇ' => Some("え"),
        'お' | 'こ' | 'ご' | 'そ' | 'ぞ' | 'と' | 'ど' | 'の' | 'ほ' | 'ぼ' | 'ぽ' | 'も'
        | 'よ' | 'ょ' | 'ろ' | 'を' | 'ぉ' => Some("お"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_card(word: &str, kana: &str, sentence: Option<&str>) -> AnkiCard {
        AnkiCard {
            card_id: 1,
            note_id: 10,
            deck_name: "Core 2k".to_string(),
            word: word.to_string(),
            kana: kana.to_string(),
            sentence: sentence.map(str::to_string),
            sentence_kana: None,
            word_audio: "word.mp3".to_string(),
            word_audio_sha256: None,
            sentence_audio: sentence.map(|_| "sent.mp3".to_string()),
            sentence_audio_sha256: None,
            anki_queue: AnkiCard::LEARNED_QUEUE,
            audio_issues: Vec::new(),
            last_pitch_error_percent: None,
            phonetic_profile: None,
        }
    }

    #[test]
    fn resolve_canonical_card_target_handles_word_kana_fallback_and_kanji_sentence() -> Result<()> {
        let card_custom_reading = sample_card("明日", "みょうにち", None);
        let resolved_word =
            resolve_canonical_card_target(&card_custom_reading, PracticeTargetClip::Word)?
                .expect("word canonical target should resolve");
        assert_eq!(resolved_word.canonical_kana, "みょおにち");
        assert!(resolved_word.morae[1].is_long_vowel_continuation);

        let sentence_card = sample_card("靴", "くつ", Some("昨日新しい靴を買いました。"));
        let resolved_sentence =
            resolve_canonical_card_target(&sentence_card, PracticeTargetClip::Sentence)?
                .expect("sentence canonical target should resolve");
        assert!(resolved_sentence.canonical_kana.contains("あたらしいくつ"));
        Ok(())
    }

    #[test]
    fn resolve_card_mora_target_uses_canonical_g2p_for_kanji_sentences_and_particles() {
        let card = AnkiCard {
            sentence_audio: Some("kutsu_ex.mp3".to_string()),
            word_audio: "kutsu.mp3".to_string(),
            ..sample_card("靴", "くつ", Some("昨日新しい靴を買いました。"))
        };
        assert!(matches!(
            resolve_card_mora_target(&card, PracticeTargetClip::Word),
            MoraTargetResolution::Ready { kana, is_sentence: false, canonical: Some(_) } if kana == "くつ"
        ));
        assert!(matches!(
            resolve_card_mora_target(&card, PracticeTargetClip::Sentence),
            MoraTargetResolution::Ready { kana, is_sentence: true, canonical: Some(_) } if kana.contains("あたらしいくつおかいました")
        ));
        let no_sentence = AnkiCard {
            sentence: None,
            sentence_kana: None,
            ..card
        };
        assert!(matches!(
            resolve_card_mora_target(&no_sentence, PracticeTargetClip::Sentence),
            MoraTargetResolution::DeriveFromReferenceAudio { .. }
        ));
    }

    #[test]
    fn resolve_canonical_card_target_candidates_strips_html_dialogue_and_includes_word_fallback()
    -> Result<()> {
        let card = sample_card(
            "はい",
            "はい",
            Some("<div>A: 日本人ですか。</div><br>B: はい、そうです。&nbsp;"),
        );
        let candidates =
            resolve_canonical_card_target_candidates(&card, PracticeTargetClip::Sentence)?;
        let kanas: Vec<&str> = candidates.iter().map(|c| c.canonical_kana.as_str()).collect();
        assert!(
            kanas.contains(&"はい"),
            "expected base word reading 'はい' in sentence candidates: {kanas:?}"
        );
        assert!(
            kanas.iter().any(|k| k.contains("じんですか")),
            "expected first dialogue turn in candidates: {kanas:?}"
        );
        assert!(
            kanas.iter().any(|k| k.contains("はいそおです")),
            "expected second dialogue turn in candidates: {kanas:?}"
        );
        assert!(
            !kanas.iter().any(|k| k.contains("えい") || k.contains("びい")),
            "speaker prefixes should not remain in candidates: {kanas:?}"
        );
        Ok(())
    }

    #[test]
    fn annotate_deck_phonetic_profiles_classifies_hazards_and_minimal_pairs() {
        let mut cards = vec![
            sample_card("バナナ", "ばなな", None),
            sample_card("切手", "きって", None),
            sample_card("橋", "はし", None),
            sample_card("箸", "はし", None),
        ];
        cards[0].card_id = 1;
        cards[1].card_id = 2;
        cards[2].card_id = 3;
        cards[3].card_id = 4;

        annotate_deck_phonetic_profiles(&mut cards);
        let banana = cards[0].phonetic_profile.as_ref().expect("banana profile");
        let kitte = cards[1].phonetic_profile.as_ref().expect("kitte profile");
        let bridge = cards[2].phonetic_profile.as_ref().expect("bridge profile");
        let chopsticks = cards[3].phonetic_profile.as_ref().expect("chopsticks profile");

        assert!(banana.difficulty_score < kitte.difficulty_score);
        assert!(kitte.difficulty_score < bridge.difficulty_score);
        assert!(bridge.is_minimal_pair);
        assert!(chopsticks.is_minimal_pair);
    }

    #[test]
    fn extract_word_particle_phrase_finds_surface_pairing_and_sentence_mora_span() -> Result<()> {
        let card = sample_card("桜", "さくら", Some("昨日、桜がきれいに咲いた。"));
        let word_utt = resolve_canonical_card_target(&card, PracticeTargetClip::Word)?
            .expect("word utterance");
        let sent_utt = resolve_canonical_card_target(&card, PracticeTargetClip::Sentence)?
            .expect("sentence utterance");

        let phrase = extract_word_particle_phrase(&card, Some(&word_utt), Some(&sent_utt))
            .expect("桜が should be extracted");
        assert_eq!(phrase.target_phrase, "桜が");
        assert_eq!(phrase.particle_surface, "が");
        assert_eq!(phrase.particle_morae, vec!["が"]);
        let (start, end) = phrase
            .sentence_mora_range
            .expect("mora span inside sentence should resolve");
        let span_kana: String = sent_utt.morae[start..end]
            .iter()
            .map(|m| m.kana.as_str())
            .collect();
        assert_eq!(span_kana, "さくらが");

        // Topic particle は maps to canonical 'わ' in G2P while keeping display particle は.
        let wa_card = sample_card("駅", "えき", Some("駅はすぐそこです。"));
        let wa_word = resolve_canonical_card_target(&wa_card, PracticeTargetClip::Word)?
            .expect("word utt");
        let wa_sent = resolve_canonical_card_target(&wa_card, PracticeTargetClip::Sentence)?
            .expect("sent utt");
        let wa_phrase = extract_word_particle_phrase(&wa_card, Some(&wa_word), Some(&wa_sent))
            .expect("駅は should be extracted");
        assert_eq!(wa_phrase.target_phrase, "駅は");
        assert_eq!(wa_phrase.particle_surface, "は");
        assert!(wa_phrase.sentence_mora_range.is_some());

        // Two-mora particle から is preferred before any shorter prefix.
        let kara_card = sample_card("学校", "がっこう", Some("学校から帰る。"));
        let kara_word = resolve_canonical_card_target(&kara_card, PracticeTargetClip::Word)?
            .expect("word utt");
        let kara_sent = resolve_canonical_card_target(&kara_card, PracticeTargetClip::Sentence)?
            .expect("sent utt");
        let kara_phrase =
            extract_word_particle_phrase(&kara_card, Some(&kara_word), Some(&kara_sent))
                .expect("学校から should be extracted");
        assert_eq!(kara_phrase.target_phrase, "学校から");
        assert_eq!(kara_phrase.particle_surface, "から");
        assert_eq!(kara_phrase.particle_morae, vec!["か", "ら"]);
        assert!(kara_phrase.sentence_mora_range.is_some());
        Ok(())
    }
}
