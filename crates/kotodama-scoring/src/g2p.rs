// SPDX-License-Identifier: MPL-2.0

use std::sync::OnceLock;

use anyhow::{Context, Result, bail};
use jpreprocess::kind::JPreprocessDictionaryKind;
use jpreprocess::{DefaultTokenizer, JPreprocess, SystemDictionaryConfig};

use crate::models::{CanonicalMora, CanonicalUtterance, PitchLevel};
use crate::mora::phonemes_to_kana;
use crate::text::{
    clean_anki_field_text, strip_parenthetical_annotations, strip_speaker_prefixes,
};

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
    let without_parens = strip_parenthetical_annotations(&cleaned);
    let without_speakers = strip_speaker_prefixes(&without_parens);
    let trimmed = without_speakers.trim();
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

    let single_phrase_tail_is_odaka = current_phrase_idx == 0
        && groups
            .first()
            .is_some_and(|g| g.accent_type >= 1 && g.accent_type == g.mora_count)
        && probe_odaka_with_particle(jpp, trimmed, groups[0].mora_count);

    let mut morae: Vec<CanonicalMora> = Vec::with_capacity(groups.len());
    let mut downstep_mora_indices = Vec::new();
    let mut canonical_kana = String::new();

    for (idx, group) in groups.iter().enumerate() {
        let kana = phonemes_group_to_kana(&group.phonemes);
        let pitch_level = tokyo_pitch_level(group.accent_type, group.mora_pos_in_phrase);
        let is_accent_nucleus = group.accent_type >= 1
            && group.mora_pos_in_phrase == group.accent_type
            && (group.accent_type < group.mora_count
                || (current_phrase_idx == 0 && single_phrase_tail_is_odaka));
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

fn probe_odaka_with_particle(
    jpp: &JPreprocess<DefaultTokenizer>,
    trimmed: &str,
    base_mora_count: u8,
) -> bool {
    let base = trimmed.trim_end_matches(['。', '、', '！', '？', '.', '!', '?']);
    if base.is_empty() || base_mora_count == 0 {
        return false;
    }
    let probed = format!("{base}が");
    let Ok(labels) = jpp.extract_fullcontext(&probed) else {
        return false;
    };
    for label in &labels {
        let Some(phoneme) = label.phoneme.c.as_deref() else {
            continue;
        };
        if phoneme == "sil" || phoneme == "pau" {
            continue;
        }
        if let Some(ap) = label.accent_phrase_curr.as_ref() {
            return ap.mora_count == base_mora_count.saturating_add(1)
                && ap.accent_position == base_mora_count;
        }
        return false;
    }
    false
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn g2p_strips_speaker_prefixes_and_parenthetical_annotations() -> Result<()> {
        let dialogue = analyze_japanese_text("A: お元気ですか。 B: はい、元気です。")?;
        assert!(!dialogue.canonical_kana.contains("えい"));
        assert!(!dialogue.canonical_kana.contains("びい"));
        assert_eq!(
            dialogue.canonical_kana,
            "おげんきですかはいげんきです"
        );

        let fullwidth = analyze_japanese_text("Ａ：何(なに・なん)ですか？Ｂ：本（ほん）です。")?;
        assert!(!fullwidth.canonical_kana.contains("えい"));
        assert!(!fullwidth.canonical_kana.contains("びい"));
        assert_eq!(fullwidth.canonical_kana, "なにですかほんです");
        Ok(())
    }

    #[test]
    fn g2p_distinguishes_heiban_from_odaka_accent_nucleus() -> Result<()> {
        for word in ["車", "桜", "魚", "飴"] {
            let utt = analyze_japanese_text(word)?;
            assert!(
                utt.morae.iter().all(|m| !m.is_accent_nucleus),
                "Heiban word '{word}' must not mark a tail accent nucleus: {:?}",
                utt.morae
            );
        }

        for word in ["男", "女", "橋"] {
            let utt = analyze_japanese_text(word)?;
            assert_eq!(
                utt.morae.iter().position(|m| m.is_accent_nucleus),
                Some(utt.morae.len() - 1),
                "Odaka word '{word}' must mark its final mora as the accent nucleus: {:?}",
                utt.morae
            );
        }

        let inochi = analyze_japanese_text("命")?;
        assert_eq!(
            inochi.morae.iter().position(|m| m.is_accent_nucleus),
            Some(0)
        );
        let kokoro = analyze_japanese_text("心")?;
        assert_eq!(
            kokoro.morae.iter().position(|m| m.is_accent_nucleus),
            Some(1)
        );
        Ok(())
    }
}
