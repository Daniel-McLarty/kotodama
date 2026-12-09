// SPDX-License-Identifier: MPL-2.0

use std::sync::OnceLock;

use anyhow::{Context, Result, bail};
use jpreprocess::kind::JPreprocessDictionaryKind;
use jpreprocess::{DefaultTokenizer, JPreprocess, SystemDictionaryConfig};

use crate::anki::reader::{clean_anki_field_text, extract_kana_reading_from_anki_text};
use crate::models::{AnkiCard, CanonicalMora, CanonicalUtterance, PitchLevel, PracticeTargetClip};
use crate::scoring::mora::{normalize_to_hiragana, phonemes_to_kana, segment_kana_into_morae};

static JPREPROCESS_INSTANCE: OnceLock<std::result::Result<JPreprocess<DefaultTokenizer>, String>> =
    OnceLock::new();

fn shared_jpreprocess() -> Result<&'static JPreprocess<DefaultTokenizer>> {
    let entry = JPREPROCESS_INSTANCE.get_or_init(|| {
        let system = SystemDictionaryConfig::Bundled(JPreprocessDictionaryKind::NaistJdic)
            .load()
            .map_err(|err| format!("Failed to load bundled NAIST-JDIC dictionary: {err}"))?;
        Ok(JPreprocess::with_dictionaries(system, None))
    });

    match entry {
        Ok(instance) => Ok(instance),
        Err(err) => bail!("{err}"),
    }
}

/// Analyzes Japanese text using `jpreprocess` and NAIST-JDIC into canonical morae and Tokyo pitch levels.
pub fn analyze_japanese_text(text: &str) -> Result<CanonicalUtterance> {
    let without_furigana = strip_ruby_annotations(text);
    let cleaned = clean_anki_field_text(&without_furigana);
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        bail!("Cannot run Japanese G2P on empty text");
    }

    let jpp = shared_jpreprocess()?;
    let labels = jpp
        .extract_fullcontext(trimmed)
        .with_context(|| format!("Failed to extract full-context G2P labels for '{trimmed}'"))?;

    #[derive(Debug)]
    struct RawMoraGroup {
        phonemes: Vec<String>,
        phrase_idx: usize,
        mora_pos_in_phrase: u8,
        accent_type: u8,
        mora_count: u8,
    }

    let mut groups: Vec<RawMoraGroup> = Vec::new();
    let mut current_phrase_idx = 0_usize;
    let mut prev_mora_pos: Option<u8> = None;
    let mut prev_ap_pos: Option<u8> = None;
    let mut saw_pause = false;

    for label in &labels {
        let Some(phoneme) = label.phoneme.c.as_deref() else {
            continue;
        };
        if phoneme == "sil" {
            continue;
        }
        if phoneme == "pau" {
            saw_pause = true;
            continue;
        }

        let mora_pos = label.mora.as_ref().map_or(1, |m| m.position_forward.max(1));
        let (accent_type, mora_count, ap_pos) = label
            .accent_phrase_curr
            .as_ref()
            .map_or((0, 1, 1), |ap| {
                (
                    ap.accent_position,
                    ap.mora_count.max(1),
                    ap.accent_phrase_position_forward.max(1),
                )
            });

        let start_new_mora = match groups.last() {
            None => true,
            Some(last) => {
                saw_pause
                    || mora_pos != last.mora_pos_in_phrase
                    || ap_pos != prev_ap_pos.unwrap_or(ap_pos)
                    || is_terminal_mora_phonemes(&last.phonemes)
            }
        };

        if start_new_mora {
            let is_new_phrase = !groups.is_empty()
                && (saw_pause
                    || ap_pos != prev_ap_pos.unwrap_or(ap_pos)
                    || prev_mora_pos.is_some_and(|prev| mora_pos <= prev));
            if is_new_phrase {
                current_phrase_idx = current_phrase_idx.saturating_add(1);
            }
            groups.push(RawMoraGroup {
                phonemes: vec![phoneme.to_string()],
                phrase_idx: current_phrase_idx,
                mora_pos_in_phrase: mora_pos,
                accent_type,
                mora_count,
            });
        } else if let Some(last) = groups.last_mut() {
            last.phonemes.push(phoneme.to_string());
        }

        prev_mora_pos = Some(mora_pos);
        prev_ap_pos = Some(ap_pos);
        saw_pause = false;
    }

    if groups.is_empty() {
        bail!("No Japanese phonemes extracted from '{trimmed}'");
    }

    let mut morae: Vec<CanonicalMora> = Vec::with_capacity(groups.len());
    let mut downstep_mora_indices = Vec::new();
    let mut canonical_kana = String::new();

    for (idx, group) in groups.iter().enumerate() {
        let kana = phonemes_group_to_kana(&group.phonemes);
        let pitch_level = tokyo_pitch_level(group.accent_type, group.mora_pos_in_phrase);
        let is_accent_nucleus =
            group.accent_type >= 1 && group.mora_pos_in_phrase == group.accent_type;
        if group.accent_type >= 1
            && group.mora_pos_in_phrase == group.accent_type.saturating_add(1)
            && group.mora_pos_in_phrase <= group.mora_count
        {
            downstep_mora_indices.push(idx);
        }

        let is_devoiced_canonical = group
            .phonemes
            .iter()
            .any(|p| matches!(p.as_str(), "I" | "U"));
        let is_geminate = group.phonemes.len() == 1 && group.phonemes[0] == "cl";
        let is_long_vowel_continuation = is_long_vowel_continuation_mora(
            &group.phonemes,
            group.phrase_idx,
            morae.last(),
        );

        canonical_kana.push_str(&kana);
        morae.push(CanonicalMora {
            kana,
            phonemes: group.phonemes.clone(),
            pitch_level,
            is_accent_nucleus,
            is_devoiced_canonical,
            is_long_vowel_continuation,
            is_geminate,
            accent_phrase_index: group.phrase_idx,
        });
    }

    Ok(CanonicalUtterance {
        source_text: trimmed.to_string(),
        canonical_kana,
        morae,
        accent_phrase_count: current_phrase_idx.saturating_add(1),
        downstep_mora_indices,
    })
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
            {
                if explicit_word_kana.trim().is_empty()
                    || readings_compatible(&word_utterance.canonical_kana, &explicit_word_kana)
                {
                    return Ok(Some(word_utterance));
                }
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
                .map(str::trim)
                .filter(|s| !s.is_empty())
                && let Ok(sentence_utterance) = analyze_japanese_text(sentence)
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

fn tokyo_pitch_level(accent_type: u8, mora_pos_in_phrase: u8) -> PitchLevel {
    match accent_type {
        0 => {
            if mora_pos_in_phrase <= 1 {
                PitchLevel::Low
            } else {
                PitchLevel::High
            }
        }
        1 => {
            if mora_pos_in_phrase <= 1 {
                PitchLevel::High
            } else {
                PitchLevel::Low
            }
        }
        nucleus => {
            if mora_pos_in_phrase <= 1 || mora_pos_in_phrase > nucleus {
                PitchLevel::Low
            } else {
                PitchLevel::High
            }
        }
    }
}

fn is_terminal_mora_phonemes(phonemes: &[String]) -> bool {
    phonemes.last().is_some_and(|p| {
        matches!(
            p.as_str(),
            "a" | "i" | "u" | "e" | "o" | "I" | "U" | "N" | "cl"
        )
    })
}

fn strip_ruby_annotations(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while !rest.is_empty() {
        let lower = rest.to_ascii_lowercase();
        let next_rt = lower.find("<rt");
        let next_rp = lower.find("<rp");
        let next_tag = match (next_rt, next_rp) {
            (Some(a), Some(b)) => Some((a.min(b), if a <= b { "</rt>" } else { "</rp>" })),
            (Some(a), None) => Some((a, "</rt>")),
            (None, Some(b)) => Some((b, "</rp>")),
            (None, None) => None,
        };
        let Some((start_idx, close_tag)) = next_tag else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..start_idx]);
        let after_start = &rest[start_idx..];
        let after_lower = &lower[start_idx..];
        if let Some(close_rel) = after_lower.find(close_tag) {
            rest = &after_start[close_rel + close_tag.len()..];
        } else {
            out.push_str(after_start);
            break;
        }
    }
    out
}

fn is_long_vowel_continuation_mora(
    phonemes: &[String],
    phrase_idx: usize,
    prev: Option<&CanonicalMora>,
) -> bool {
    let Some(prev_mora) = prev else {
        return false;
    };
    if prev_mora.accent_phrase_index != phrase_idx || phonemes.len() != 1 {
        return false;
    }
    let Some(curr_vowel) = normalize_vowel_symbol(&phonemes[0]) else {
        return false;
    };
    let Some(prev_last) = prev_mora.phonemes.last() else {
        return false;
    };
    normalize_vowel_symbol(prev_last) == Some(curr_vowel)
}

fn normalize_vowel_symbol(sym: &str) -> Option<char> {
    match sym {
        "a" => Some('a'),
        "i" | "I" => Some('i'),
        "u" | "U" => Some('u'),
        "e" => Some('e'),
        "o" => Some('o'),
        _ => None,
    }
}

fn phonemes_group_to_kana(phonemes: &[String]) -> String {
    let refs: Vec<&str> = phonemes.iter().map(String::as_str).collect();
    if let Some(kana) = phonemes_to_kana(&refs) {
        return kana.to_string();
    }
    if refs.len() == 2 && refs[0] == "w" {
        match refs[1] {
            "i" | "I" => return "うぃ".to_string(),
            "e" => return "うぇ".to_string(),
            "o" => return "お".to_string(),
            _ => {}
        }
    }
    phonemes.concat()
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
        }
    }

    #[test]
    fn g2p_analyzes_kanji_sentence_particles_and_phrases() -> Result<()> {
        let utt = analyze_japanese_text("私は日本へ本を買いに行く。")?;
        let all_phonemes: Vec<&str> = utt
            .morae
            .iter()
            .flat_map(|m| m.phonemes.iter().map(String::as_str))
            .collect();
        assert!(
            all_phonemes.windows(2).any(|w| w == ["w", "a"]),
            "topic particle は should resolve to [w, a], got {all_phonemes:?}"
        );
        assert!(
            utt.morae.iter().any(|m| m.kana == "え" && m.phonemes == ["e"]),
            "directional particle へ should resolve to [e], got {:?}",
            utt.morae
        );
        assert!(
            utt.morae.iter().any(|m| m.kana == "お" && m.phonemes == ["o"]),
            "object particle を should resolve to [o], got {:?}",
            utt.morae
        );
        assert!(utt.canonical_kana.starts_with("わたしわに"));
        assert!(utt.accent_phrase_count >= 3);
        Ok(())
    }

    #[test]
    fn g2p_disambiguates_homograph_pitch_accents() -> Result<()> {
        let hashi_chopsticks = analyze_japanese_text("箸")?;
        let hashi_bridge = analyze_japanese_text("橋")?;
        assert_eq!(hashi_chopsticks.canonical_kana, "はし");
        assert_eq!(hashi_bridge.canonical_kana, "はし");
        assert_ne!(
            hashi_chopsticks.pitch_pattern_string(),
            hashi_bridge.pitch_pattern_string(),
            "箸 and 橋 must have distinct canonical pitch patterns"
        );
        assert_eq!(hashi_chopsticks.pitch_pattern_string(), "HL");
        assert_eq!(hashi_bridge.pitch_pattern_string(), "LH");

        let ame_rain = analyze_japanese_text("雨")?;
        let ame_candy = analyze_japanese_text("飴")?;
        assert_eq!(ame_rain.pitch_pattern_string(), "HL");
        assert_eq!(ame_candy.pitch_pattern_string(), "LH");
        Ok(())
    }

    #[test]
    fn g2p_tags_long_vowels_and_geminates() -> Result<()> {
        let obaasan = analyze_japanese_text("おばあさん")?;
        assert!(
            obaasan.morae.iter().any(|m| m.is_long_vowel_continuation),
            "おばあさん should flag long vowel continuation: {:?}",
            obaasan.morae
        );

        let coffee = analyze_japanese_text("コーヒー")?;
        assert_eq!(
            coffee
                .morae
                .iter()
                .filter(|m| m.is_long_vowel_continuation)
                .count(),
            2
        );

        let kitte = analyze_japanese_text("切手")?;
        assert_eq!(kitte.canonical_kana, "きって");
        assert!(kitte.morae.iter().any(|m| m.is_geminate && m.kana == "っ"));
        Ok(())
    }

    #[test]
    fn resolve_canonical_card_target_handles_word_kana_fallback_and_kanji_sentence() -> Result<()> {
        // Divergent reading on card: falls back to explicit card.kana rather than wrong kanji default.
        let card_custom_reading = sample_card("明日", "みょうにち", None);
        let resolved_word =
            resolve_canonical_card_target(&card_custom_reading, PracticeTargetClip::Word)?
                .expect("word canonical target should resolve");
        assert_eq!(resolved_word.canonical_kana, "みょおにち");
        assert!(resolved_word.morae[1].is_long_vowel_continuation);

        // Unannotated kanji sentence resolves directly without requiring furigana.
        let sentence_card = sample_card("靴", "くつ", Some("昨日新しい靴を買いました。"));
        let resolved_sentence =
            resolve_canonical_card_target(&sentence_card, PracticeTargetClip::Sentence)?
                .expect("sentence canonical target should resolve");
        assert!(resolved_sentence.canonical_kana.contains("あたらしいくつ"));
        Ok(())
    }
}
