// SPDX-License-Identifier: MPL-2.0

use crate::models::{MoraEquivalenceRule, PhoneticRealization};

/// Single source of truth mapping normalized Japanese hiragana morae to canonical OpenJTalk phonemes.
const KANA_PHONEME_TABLE: &[(&str, &[&str])] = &[
    ("あ", &["a"]), ("い", &["i"]), ("う", &["u"]), ("え", &["e"]), ("お", &["o"]),
    ("ぁ", &["a"]), ("ぃ", &["i"]), ("ぅ", &["u"]), ("ぇ", &["e"]), ("ぉ", &["o"]),
    ("か", &["k", "a"]), ("き", &["k", "i"]), ("く", &["k", "u"]), ("け", &["k", "e"]), ("こ", &["k", "o"]),
    ("が", &["g", "a"]), ("ぎ", &["g", "i"]), ("ぐ", &["g", "u"]), ("げ", &["g", "e"]), ("ご", &["g", "o"]),
    ("さ", &["s", "a"]), ("し", &["sh", "i"]), ("す", &["s", "u"]), ("せ", &["s", "e"]), ("そ", &["s", "o"]),
    ("ざ", &["z", "a"]), ("じ", &["j", "i"]), ("ず", &["z", "u"]), ("ぜ", &["z", "e"]), ("ぞ", &["z", "o"]),
    ("た", &["t", "a"]), ("ち", &["ch", "i"]), ("つ", &["ts", "u"]), ("て", &["t", "e"]), ("と", &["t", "o"]),
    ("だ", &["d", "a"]), ("で", &["d", "e"]), ("ど", &["d", "o"]),
    ("な", &["n", "a"]), ("に", &["n", "i"]), ("ぬ", &["n", "u"]), ("ね", &["n", "e"]), ("の", &["n", "o"]),
    ("は", &["h", "a"]), ("ひ", &["h", "i"]), ("ふ", &["f", "u"]), ("へ", &["h", "e"]), ("ほ", &["h", "o"]),
    ("ば", &["b", "a"]), ("び", &["b", "i"]), ("ぶ", &["b", "u"]), ("べ", &["b", "e"]), ("ぼ", &["b", "o"]),
    ("ぱ", &["p", "a"]), ("ぴ", &["p", "i"]), ("ぷ", &["p", "u"]), ("ぺ", &["p", "e"]), ("ぽ", &["p", "o"]),
    ("ま", &["m", "a"]), ("み", &["m", "i"]), ("む", &["m", "u"]), ("め", &["m", "e"]), ("も", &["m", "o"]),
    ("や", &["y", "a"]), ("ゆ", &["y", "u"]), ("よ", &["y", "o"]),
    ("ゃ", &["y", "a"]), ("ゅ", &["y", "u"]), ("ょ", &["y", "o"]),
    ("ら", &["r", "a"]), ("り", &["r", "i"]), ("る", &["r", "u"]), ("れ", &["r", "e"]), ("ろ", &["r", "o"]),
    ("わ", &["w", "a"]), ("ゎ", &["w", "a"]), ("ん", &["N"]), ("っ", &["cl"]), ("ゔ", &["v", "u"]),
    ("きゃ", &["ky", "a"]), ("きゅ", &["ky", "u"]), ("きょ", &["ky", "o"]),
    ("ぎゃ", &["gy", "a"]), ("ぎゅ", &["gy", "u"]), ("ぎょ", &["gy", "o"]),
    ("しゃ", &["sh", "a"]), ("しゅ", &["sh", "u"]), ("しぇ", &["sh", "e"]), ("しょ", &["sh", "o"]),
    ("じゃ", &["j", "a"]), ("じゅ", &["j", "u"]), ("じぇ", &["j", "e"]), ("じょ", &["j", "o"]),
    ("ちゃ", &["ch", "a"]), ("ちゅ", &["ch", "u"]), ("ちぇ", &["ch", "e"]), ("ちょ", &["ch", "o"]),
    ("にゃ", &["ny", "a"]), ("にゅ", &["ny", "u"]), ("にょ", &["ny", "o"]),
    ("ひゃ", &["hy", "a"]), ("ひゅ", &["hy", "u"]), ("ひょ", &["hy", "o"]),
    ("びゃ", &["by", "a"]), ("びゅ", &["by", "u"]), ("びょ", &["by", "o"]),
    ("ぴゃ", &["py", "a"]), ("ぴゅ", &["py", "u"]), ("ぴょ", &["py", "o"]),
    ("みゃ", &["my", "a"]), ("みゅ", &["my", "u"]), ("みょ", &["my", "o"]),
    ("りゃ", &["ry", "a"]), ("りゅ", &["ry", "u"]), ("りょ", &["ry", "o"]),
    ("ふぁ", &["f", "a"]), ("ふぃ", &["f", "i"]), ("ふぇ", &["f", "e"]), ("ふぉ", &["f", "o"]), ("ふゅ", &["fy", "u"]),
    ("てぃ", &["ty", "i"]), ("てゅ", &["ty", "u"]), ("でぃ", &["dy", "i"]), ("でゅ", &["dy", "u"]),
    ("すぃ", &["s", "i"]), ("ずぃ", &["z", "i"]), ("とぅ", &["t", "u"]), ("どぅ", &["d", "u"]),
    ("うぁ", &["w", "a"]), ("うぃ", &["w", "i"]), ("うぇ", &["w", "e"]), ("うぉ", &["w", "o"]), ("いぇ", &["y", "e"]),
    ("つぁ", &["ts", "a"]), ("つぃ", &["ts", "i"]), ("つぇ", &["ts", "e"]), ("つぉ", &["ts", "o"]),
    ("くぁ", &["kw", "a"]), ("くぃ", &["kw", "i"]), ("くぇ", &["kw", "e"]), ("くぉ", &["kw", "o"]),
    ("ぐぁ", &["gw", "a"]), ("ぐぃ", &["gw", "i"]), ("ぐぇ", &["gw", "e"]), ("ぐぉ", &["gw", "o"]),
    ("ゔぁ", &["v", "a"]), ("ゔぃ", &["v", "i"]), ("ゔぇ", &["v", "e"]), ("ゔぉ", &["v", "o"]), ("ゔゅ", &["by", "u"]),
];

/// Converts katakana characters (`ァ..ヶ`) into hiragana while preserving other characters.
pub fn normalize_to_hiragana(input: &str) -> String {
    input
        .chars()
        .map(|ch| {
            let code = ch as u32;
            if (0x30A1..=0x30F6).contains(&code) {
                char::from_u32(code - 0x60).unwrap_or(ch)
            } else {
                ch
            }
        })
        .collect()
}

/// Segments a Japanese kana string into normalized hiragana morae, combining yōon digraphs.
pub fn segment_kana_into_morae(reading: &str) -> Vec<String> {
    let normalized = normalize_to_hiragana(reading);
    let mut morae: Vec<String> = Vec::new();
    for ch in normalized.chars() {
        if !is_scorable_kana_char(ch) {
            continue;
        }
        if is_combining_small_kana(ch)
            && let Some(prev) = morae.last_mut()
            && !matches!(prev.as_str(), "っ" | "ん" | "ー")
        {
            let mut combined = String::with_capacity(prev.len() + ch.len_utf8());
            combined.push_str(prev);
            combined.push(ch);
            if kana_to_openjtalk_phonemes(&combined).is_some() {
                *prev = combined;
                continue;
            }
        }
        morae.push(ch.to_string());
    }
    morae
}

/// Returns `true` when an unvoiced `F0` contour on `morae[index]` represents valid Japanese devoicing or gemination.
pub(crate) fn is_acceptable_pitch_devoicing(morae: &[String], index: usize) -> bool {
    let Some(curr) = morae.get(index) else {
        return false;
    };
    if matches!(
        curr.as_str(),
        "k" | "ky" | "kw" | "s" | "sh" | "t" | "ty" | "ch" | "ts" | "h" | "hy" | "f" | "fy"
            | "p" | "py" | "cl"
    ) || curr == "っ"
        || is_devoicing_environment(morae, index)
    {
        return true;
    }
    if index > 0 && has_voiceless_onset(curr) {
        let prev = &morae[index - 1];
        return prev == "っ" || is_devoicing_environment(morae, index - 1);
    }
    false
}

/// Returns the standard Japanese allophone, equivalence, and devoicing rule for `kana`.
pub fn mora_equivalence_rule(kana: &str) -> MoraEquivalenceRule {
    let norm = normalize_to_hiragana(kana.trim());
    match norm.as_str() {
        "が" | "ぎ" | "ぐ" | "げ" | "ご" | "ぎゃ" | "ぎゅ" | "ぎょ" => {
            let (oral, nasal, approx) = ga_row_ipa(&norm);
            MoraEquivalenceRule {
                canonical_kana: norm.clone(),
                equivalent_kana: vec![norm],
                valid_realizations: vec![
                    realization(oral, "Standard oral voiced velar stop [g]", false),
                    realization(nasal, "Standard velar nasal allophone [ŋ] (bidakuon)", false),
                    realization(approx, "Intervocalic velar fricative [ɣ]", false),
                ],
                allows_vowel_devoicing: false,
            }
        }
        "ん" => MoraEquivalenceRule {
            canonical_kana: "ん".to_string(),
            equivalent_kana: vec!["ん".to_string()],
            valid_realizations: vec![
                realization("[m]", "Bilabial nasal assimilation before p/b/m", false),
                realization("[n]", "Alveolar nasal assimilation before t/d/n/r", false),
                realization("[ŋ]", "Velar nasal assimilation before k/g", false),
                realization("[ɴ]", "Word-final uvular nasal", false),
                realization("[ɰ̃]", "Nasalized glide before vowels/semivowels/fricatives", false),
            ],
            allows_vowel_devoicing: false,
        },
        "じ" | "ぢ" | "ず" | "づ" | "じゃ" | "ぢゃ" | "じゅ" | "ぢゅ" | "じょ" | "ぢょ" => {
            let (canon, alt, aff, fric) = yotsugana_rule(&norm);
            MoraEquivalenceRule {
                canonical_kana: canon.to_string(),
                equivalent_kana: vec![canon.to_string(), alt.to_string()],
                valid_realizations: vec![
                    realization(aff, "Affricate realization", false),
                    realization(fric, "Intervocalic fricative realization", false),
                ],
                allows_vowel_devoicing: false,
            }
        }
        _ => {
            if let Some((voiced_ipa, devoiced_ipa)) = devoicable_high_vowel_ipa(&norm) {
                MoraEquivalenceRule {
                    canonical_kana: norm.clone(),
                    equivalent_kana: vec![norm],
                    valid_realizations: vec![
                        realization(voiced_ipa, "Standard voiced high-vowel realization", false),
                        realization(
                            devoiced_ipa,
                            "Standard devoiced mora with sustained voiceless consonant beat",
                            true,
                        ),
                    ],
                    allows_vowel_devoicing: true,
                }
            } else {
                MoraEquivalenceRule {
                    canonical_kana: norm.clone(),
                    equivalent_kana: vec![norm.clone()],
                    valid_realizations: vec![realization(
                        &format!("/{norm}/"),
                        "Standard modal mora realization",
                        false,
                    )],
                    allows_vowel_devoicing: false,
                }
            }
        }
    }
}

pub(super) fn are_kana_equivalent(expected: &str, heard: &str) -> bool {
    let left = normalize_to_hiragana(expected.trim());
    let right = normalize_to_hiragana(heard.trim());
    left == right
        || matches!(
            (left.as_str(), right.as_str()),
            ("じ", "ぢ")
                | ("ぢ", "じ")
                | ("ず", "づ")
                | ("づ", "ず")
                | ("じゃ", "ぢゃ")
                | ("ぢゃ", "じゃ")
                | ("じゅ", "ぢゅ")
                | ("ぢゅ", "じゅ")
                | ("じょ", "ぢょ")
                | ("ぢょ", "じょ")
        )
}

pub(super) fn is_devoicing_environment(morae: &[String], index: usize) -> bool {
    let Some(current) = morae.get(index) else {
        return false;
    };
    if !mora_equivalence_rule(current).allows_vowel_devoicing {
        return false;
    }
    morae.get(index + 1).is_none_or(|next| has_voiceless_onset(next))
}

pub(super) fn kana_to_openjtalk_phonemes(kana: &str) -> Option<&'static [&'static str]> {
    let canonical = match kana {
        "ぢ" => "じ",
        "づ" => "ず",
        "ぢゃ" => "じゃ",
        "ぢゅ" => "じゅ",
        "ぢょ" => "じょ",
        "ぢぇ" => "じぇ",
        "を" => "お",
        "ゐ" => "い",
        "ゑ" => "え",
        other => other,
    };
    KANA_PHONEME_TABLE
        .iter()
        .find(|&&(entry_kana, _)| entry_kana == canonical)
        .map(|&(_, phonemes)| phonemes)
}

pub(crate) fn phonemes_to_kana(phonemes: &[&str]) -> Option<&'static str> {
    fn normalize_vowel(s: &str) -> &str {
        match s {
            "I" => "i",
            "U" => "u",
            other => other,
        }
    }
    match phonemes {
        [a] => {
            let na = match *a {
                "m" | "n" => "N",
                other => normalize_vowel(other),
            };
            KANA_PHONEME_TABLE
                .iter()
                .find(|&&(_, p)| p == [na])
                .map(|&(k, _)| k)
        }
        [a, b] => {
            let na = normalize_vowel(a);
            let nb = normalize_vowel(b);
            if let Some(&(k, _)) = KANA_PHONEME_TABLE.iter().find(|&&(_, p)| p == [na, nb]) {
                return Some(k);
            }
            if nb == "i" {
                match na {
                    "ky" => Some("き"),
                    "gy" => Some("ぎ"),
                    "ny" => Some("に"),
                    "hy" => Some("ひ"),
                    "by" => Some("び"),
                    "py" => Some("ぴ"),
                    "my" => Some("み"),
                    "ry" => Some("り"),
                    "fy" => Some("ふぃ"),
                    _ => None,
                }
            } else {
                None
            }
        }
        _ => None,
    }
}

pub(super) fn is_ga_row(kana: &str) -> bool {
    matches!(
        kana,
        "が" | "ぎ" | "ぐ" | "げ" | "ご" | "ぎゃ" | "ぎゅ" | "ぎょ"
    )
}

pub(super) fn is_vowel_symbol(sym: &str) -> bool {
    matches!(sym, "a" | "i" | "u" | "e" | "o" | "I" | "U")
}

pub(super) fn is_non_speech_symbol(sym: &str) -> bool {
    matches!(sym, "PAD" | "UNK" | "SOS" | "EOS" | "pau" | "sil")
}

fn realization(ipa: &str, label: &str, is_devoiced: bool) -> PhoneticRealization {
    PhoneticRealization {
        ipa: ipa.to_string(),
        label: label.to_string(),
        is_devoiced,
    }
}

fn yotsugana_rule(kana: &str) -> (&'static str, &'static str, &'static str, &'static str) {
    match kana {
        "じ" | "ぢ" => ("じ", "ぢ", "[dʑi]", "[ʑi]"),
        "ず" | "づ" => ("ず", "づ", "[dzɯ]", "[zɯ]"),
        "じゃ" | "ぢゃ" => ("じゃ", "ぢゃ", "[dʑa]", "[ʑa]"),
        "じゅ" | "ぢゅ" => ("じゅ", "ぢゅ", "[dʑɯ]", "[ʑɯ]"),
        _ => ("じょ", "ぢょ", "[dʑo]", "[ʑo]"),
    }
}

fn ga_row_ipa(kana: &str) -> (&'static str, &'static str, &'static str) {
    match kana {
        "が" => ("[ga]", "[ŋa]", "[ɣa]"),
        "ぎ" => ("[ɡʲi]", "[ŋʲi]", "[ɣʲi]"),
        "ぐ" => ("[gɯ]", "[ŋɯ]", "[ɣɯ]"),
        "げ" => ("[ge]", "[ŋe]", "[ɣe]"),
        "ご" => ("[go]", "[ŋo]", "[ɣo]"),
        "ぎゃ" => ("[ɡʲa]", "[ŋʲa]", "[ɣʲa]"),
        "ぎゅ" => ("[ɡʲɯ]", "[ŋʲɯ]", "[ɣʲɯ]"),
        "ぎょ" => ("[ɡʲo]", "[ŋʲo]", "[ɣʲo]"),
        _ => ("[g]", "[ŋ]", "[ɣ]"),
    }
}

fn devoicable_high_vowel_ipa(kana: &str) -> Option<(&'static str, &'static str)> {
    match kana {
        "き" => Some(("[kʲi]", "[kʲi̥]")),
        "く" => Some(("[kɯ]", "[kɯ̥]")),
        "し" => Some(("[ɕi]", "[ɕi̥]")),
        "す" => Some(("[sɯ]", "[sɯ̥]")),
        "ち" => Some(("[tɕi]", "[tɕi̥]")),
        "つ" => Some(("[tsɯ]", "[tsɯ̥]")),
        "ひ" => Some(("[çi]", "[çi̥]")),
        "ふ" => Some(("[ɸɯ]", "[ɸɯ̥]")),
        "ぴ" => Some(("[pʲi]", "[pʲi̥]")),
        "ぷ" => Some(("[pɯ]", "[pɯ̥]")),
        "きゅ" => Some(("[kʲɯ]", "[kʲɯ̥]")),
        "しゅ" => Some(("[ɕɯ]", "[ɕɯ̥]")),
        "ちゅ" => Some(("[tɕɯ]", "[tɕɯ̥]")),
        "ひゅ" => Some(("[çɯ]", "[çɯ̥]")),
        "ぴゅ" => Some(("[pʲɯ]", "[pʲɯ̥]")),
        _ => None,
    }
}

fn has_voiceless_onset(mora: &str) -> bool {
    let norm = normalize_to_hiragana(mora.trim());
    norm.chars().next().is_some_and(|first| {
        matches!(
            first,
            'か' | 'き' | 'く' | 'け' | 'こ'
                | 'さ' | 'し' | 'す' | 'せ' | 'そ'
                | 'た' | 'ち' | 'つ' | 'て' | 'と'
                | 'は' | 'ひ' | 'ふ' | 'へ' | 'ほ'
                | 'ぱ' | 'ぴ' | 'ぷ' | 'ぺ' | 'ぽ'
                | 'っ'
        )
    })
}

fn is_scorable_kana_char(ch: char) -> bool {
    let code = ch as u32;
    (0x3041..=0x3096).contains(&code) || ch == 'ー'
}

fn is_combining_small_kana(ch: char) -> bool {
    matches!(ch, 'ゃ' | 'ゅ' | 'ょ' | 'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ' | 'ゎ')
}
