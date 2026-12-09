// SPDX-License-Identifier: MPL-2.0

//! Deterministic phonetic hazard classification and curriculum difficulty scoring.

use std::collections::{BTreeSet, HashMap};

use crate::models::{CanonicalUtterance, PhoneticProfile, PronunciationHazard};
use crate::mora::normalize_to_hiragana;

/// Scans a canonical `jpreprocess` utterance and classifies its structural pronunciation hazards
/// along with a deterministic difficulty score (zero ONNX inference).
pub fn analyze_utterance_hazards(utterance: &CanonicalUtterance) -> PhoneticProfile {
    let mut hazard_set = BTreeSet::new();
    let base_mora_count = utterance.morae.len();
    let mut voiced_mora_count = 0_usize;

    for mora in &utterance.morae {
        let hira = normalize_to_hiragana(&mora.kana);
        if mora.is_geminate || hira == "っ" {
            hazard_set.insert(PronunciationHazard::Sokuon);
        }
        if mora.is_long_vowel_continuation || hira == "ー" {
            hazard_set.insert(PronunciationHazard::LongVowel);
        }
        if !mora.is_devoiced_canonical && !mora.is_geminate {
            voiced_mora_count += 1;
        }
        if mora.is_devoiced_canonical || is_tricky_mora_kana(&hira) {
            hazard_set.insert(PronunciationHazard::TrickyMora);
        }
    }

    if voiced_mora_count >= 3 {
        hazard_set.insert(PronunciationHazard::MultiMoraPitch);
    }

    let hazards: Vec<PronunciationHazard> = hazard_set.into_iter().collect();
    let difficulty_score = compute_difficulty_score(base_mora_count, &hazards, false);

    PhoneticProfile {
        hazards,
        base_mora_count,
        voiced_mora_count,
        difficulty_score,
        is_minimal_pair: false,
    }
}

/// Marks `profile` as participating in a deck-internal minimal pair and updates its difficulty score.
pub fn apply_minimal_pair_hazard(profile: &mut PhoneticProfile) {
    if !profile.hazards.contains(&PronunciationHazard::MinimalPair) {
        profile.hazards.push(PronunciationHazard::MinimalPair);
    }
    profile.is_minimal_pair = true;
    profile.difficulty_score =
        compute_difficulty_score(profile.base_mora_count, &profile.hazards, true);
}

/// Identifies deck-internal minimal pairs (same reading with differing pitch accent, or
/// single-mora vowel-length / geminate contrasts) across a slice of optional utterances.
pub fn detect_minimal_pair_indices(utterances: &[Option<&CanonicalUtterance>]) -> Vec<bool> {
    let mut flags = vec![false; utterances.len()];

    // 1. Pitch-accent minimal pairs: identical normalized kana reading, different downsteps.
    let mut by_kana: HashMap<String, Vec<(usize, &[usize])>> = HashMap::new();
    for (idx, utt_opt) in utterances.iter().enumerate() {
        let Some(utt) = utt_opt else { continue };
        let norm_kana = normalize_to_hiragana(&utt.canonical_kana);
        if norm_kana.is_empty() {
            continue;
        }
        by_kana
            .entry(norm_kana)
            .or_default()
            .push((idx, utt.downstep_mora_indices.as_slice()));
    }
    for group in by_kana.values() {
        if group.len() < 2 {
            continue;
        }
        let first_downstep = group[0].1;
        if group.iter().any(|&(_, ds)| ds != first_downstep) {
            for &(idx, _) in group {
                flags[idx] = true;
            }
        }
    }

    // 2. Single-mora length/geminate minimal pairs (e.g. おばさん/おばあさん, きて/きって).
    let mut by_skeleton: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
    for (idx, utt_opt) in utterances.iter().enumerate() {
        let Some(utt) = utt_opt else { continue };
        let skeleton: String = utt
            .morae
            .iter()
            .filter(|m| !m.is_long_vowel_continuation && !m.is_geminate && m.kana != "ー" && m.kana != "っ")
            .map(|m| normalize_to_hiragana(&m.kana))
            .collect();
        if skeleton.is_empty() {
            continue;
        }
        by_skeleton
            .entry(skeleton)
            .or_default()
            .push((idx, utt.morae.len()));
    }
    for group in by_skeleton.values() {
        if group.len() < 2 {
            continue;
        }
        for i in 0..group.len() {
            for j in (i + 1)..group.len() {
                let (idx_a, len_a) = group[i];
                let (idx_b, len_b) = group[j];
                if len_a.abs_diff(len_b) == 1 {
                    flags[idx_a] = true;
                    flags[idx_b] = true;
                }
            }
        }
    }

    flags
}

fn is_tricky_mora_kana(hira: &str) -> bool {
    matches!(
        hira,
        "ふ"
            | "つ"
            | "す"
            | "ず"
            | "づ"
            | "ら"
            | "り"
            | "る"
            | "れ"
            | "ろ"
            | "りゃ"
            | "りゅ"
            | "りょ"
            | "ん"
    )
}

fn compute_difficulty_score(
    base_mora_count: usize,
    hazards: &[PronunciationHazard],
    is_minimal_pair: bool,
) -> u16 {
    let feature_hazards = hazards
        .iter()
        .filter(|h| {
            matches!(
                h,
                PronunciationHazard::Sokuon
                    | PronunciationHazard::LongVowel
                    | PronunciationHazard::TrickyMora
            )
        })
        .count() as u16;
    let len_bonus = (base_mora_count.min(10) as u16) * 2;

    if is_minimal_pair || feature_hazards >= 2 {
        80 + feature_hazards * 25 + if is_minimal_pair { 35 } else { 0 } + len_bonus
    } else if feature_hazards == 1 {
        let single_weight = if hazards.contains(&PronunciationHazard::Sokuon) {
            12
        } else if hazards.contains(&PronunciationHazard::LongVowel) {
            10
        } else {
            6
        };
        40 + single_weight + len_bonus
    } else if base_mora_count <= 2 {
        5 + len_bonus
    } else {
        15 + len_bonus
    }
}

#[cfg(test)]
mod tests {
    use anyhow::Result;

    use super::*;
    use crate::g2p::analyze_japanese_text;

    #[test]
    fn analyzes_sokuon_long_vowel_tricky_mora_and_multi_mora_pitch() -> Result<()> {
        let kitte = analyze_japanese_text("切手")?;
        let kitte_profile = analyze_utterance_hazards(&kitte);
        assert!(kitte_profile.has_hazard(PronunciationHazard::Sokuon));
        assert!(!kitte_profile.has_hazard(PronunciationHazard::LongVowel));

        let obaasan = analyze_japanese_text("おばあさん")?;
        let obaasan_profile = analyze_utterance_hazards(&obaasan);
        assert!(obaasan_profile.has_hazard(PronunciationHazard::LongVowel));
        assert!(obaasan_profile.has_hazard(PronunciationHazard::TrickyMora)); // ん
        assert!(obaasan_profile.has_hazard(PronunciationHazard::MultiMoraPitch));

        let suki = analyze_japanese_text("好き")?;
        let suki_profile = analyze_utterance_hazards(&suki);
        assert!(suki_profile.has_hazard(PronunciationHazard::TrickyMora));
        assert!(!suki_profile.is_basic_short_word());

        let hai = analyze_japanese_text("はい")?;
        let hai_profile = analyze_utterance_hazards(&hai);
        assert!(hai_profile.is_basic_short_word());
        Ok(())
    }

    #[test]
    fn progressive_difficulty_orders_clean_baseline_before_traps_and_minimal_pairs() -> Result<()> {
        let clean = analyze_utterance_hazards(&analyze_japanese_text("バナナ")?);
        let single_trap = analyze_utterance_hazards(&analyze_japanese_text("切手")?);
        let mut minimal = analyze_utterance_hazards(&analyze_japanese_text("橋")?);
        apply_minimal_pair_hazard(&mut minimal);

        assert!(
            clean.difficulty_score < single_trap.difficulty_score,
            "clean ({}) should precede single trap ({})",
            clean.difficulty_score,
            single_trap.difficulty_score
        );
        assert!(
            single_trap.difficulty_score < minimal.difficulty_score,
            "single trap ({}) should precede minimal pair ({})",
            single_trap.difficulty_score,
            minimal.difficulty_score
        );
        Ok(())
    }

    #[test]
    fn detects_pitch_and_length_minimal_pairs_within_deck() -> Result<()> {
        let hashi_bridge = analyze_japanese_text("橋")?;
        let hashi_chopsticks = analyze_japanese_text("箸")?;
        let obasan = analyze_japanese_text("おばさん")?;
        let obaasan = analyze_japanese_text("おばあさん")?;
        let neko = analyze_japanese_text("猫")?;

        let list = [
            Some(&hashi_bridge),
            Some(&hashi_chopsticks),
            Some(&obasan),
            Some(&obaasan),
            Some(&neko),
        ];
        let pairs = detect_minimal_pair_indices(&list);
        assert_eq!(pairs, vec![true, true, true, true, false]);
        Ok(())
    }
}
