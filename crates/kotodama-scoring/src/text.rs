// SPDX-License-Identifier: MPL-2.0

//! Pure-Rust Japanese markup cleaning and kana/furigana extraction helpers.

/// Strips `[sound:...]` tags and basic HTML markup from an Anki note field or Japanese text snippet.
pub fn clean_anki_field_text(raw_field: &str) -> String {
    let without_sound = strip_sound_tags(raw_field);
    let with_breaks = replace_html_line_breaks(&without_sound);
    let without_tags = strip_html_tags(&with_breaks);
    let decoded = decode_common_html_entities(&without_tags);
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Returns `true` when `text` contains at least one CJK kanji or iteration mark (`々`).
pub fn contains_kanji(text: &str) -> bool {
    text.chars().any(is_kanji_char)
}

/// Extracts a kana reading from text containing HTML `<ruby>`/`<rt>` tags, `[furigana]`, or `(furigana)`.
pub fn extract_kana_reading_from_anki_text(raw: &str) -> String {
    let without_sound = strip_sound_tags(raw);
    let with_breaks = replace_html_line_breaks(&without_sound);
    let with_ruby = strip_ruby_tags_keeping_rt(&with_breaks);
    let without_tags = strip_html_tags(&with_ruby);
    let decoded = decode_common_html_entities(&without_tags);
    let without_brackets = replace_bracket_furigana(&decoded);
    let without_parens = replace_parenthesized_furigana(&without_brackets);
    without_parens.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn strip_sound_tags(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0;

    while let Some(rel_idx) = lower[cursor..].find("[sound:") {
        let tag_start = cursor + rel_idx;
        out.push_str(&input[cursor..tag_start]);
        if let Some(rel_end) = input[tag_start..].find(']') {
            cursor = tag_start + rel_end + 1;
        } else {
            cursor = tag_start + "[sound:".len();
        }
    }

    out.push_str(&input[cursor..]);
    out
}

fn replace_html_line_breaks(input: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut cursor = 0;

    while let Some(rel_lt) = input[cursor..].find('<') {
        let lt_idx = cursor + rel_lt;
        result.push_str(&input[cursor..lt_idx]);
        if let Some(rel_gt) = input[lt_idx..].find('>') {
            let tag = &input[lt_idx + 1..lt_idx + rel_gt];
            let trimmed = tag.trim().trim_end_matches('/').trim();
            if trimmed.eq_ignore_ascii_case("br") {
                result.push(' ');
                cursor = lt_idx + rel_gt + 1;
            } else {
                result.push_str(&input[lt_idx..=lt_idx + rel_gt]);
                cursor = lt_idx + rel_gt + 1;
            }
        } else {
            result.push_str(&input[lt_idx..]);
            return result;
        }
    }

    result.push_str(&input[cursor..]);
    result
}

fn strip_html_tags(input: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => result.push(ch),
            _ => {}
        }
    }
    result
}

fn decode_common_html_entities(input: &str) -> String {
    input
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
}

fn is_kanji_char(ch: char) -> bool {
    let code = ch as u32;
    (0x4E00..=0x9FFF).contains(&code)
        || (0x3400..=0x4DBF).contains(&code)
        || (0xF900..=0xFAFF).contains(&code)
        || ch == '々'
}

fn is_kana_or_annotation_char(ch: char) -> bool {
    let code = ch as u32;
    (0x3041..=0x309F).contains(&code)
        || (0x30A0..=0x30FF).contains(&code)
        || ch == 'ー'
        || ch == '・'
        || ch.is_whitespace()
}

fn is_kana_annotation(inner: &str) -> bool {
    let trimmed = inner.trim();
    !trimmed.is_empty()
        && trimmed.chars().any(|ch| !ch.is_whitespace())
        && trimmed.chars().all(is_kana_or_annotation_char)
}

fn pop_trailing_kanji_run(out: &mut String) -> bool {
    let trimmed_len = out.trim_end_matches(' ').len();
    let tail = &out[..trimmed_len];
    let mut kanji_start = trimmed_len;
    for (idx, ch) in tail.char_indices().rev() {
        if is_kanji_char(ch) {
            kanji_start = idx;
        } else {
            break;
        }
    }
    if kanji_start < trimmed_len {
        out.truncate(kanji_start);
        true
    } else {
        false
    }
}

fn strip_ruby_tags_keeping_rt(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0_usize;

    while let Some(rel_start) = lower[cursor..].find("<ruby") {
        let ruby_start = cursor + rel_start;
        out.push_str(&input[cursor..ruby_start]);

        let Some(rel_open_end) = input[ruby_start..].find('>') else {
            out.push_str(&input[ruby_start..]);
            return out;
        };
        let content_start = ruby_start + rel_open_end + 1;
        let Some(rel_close) = lower[content_start..].find("</ruby>") else {
            out.push_str(&input[ruby_start..]);
            return out;
        };
        let content_end = content_start + rel_close;
        let inner = &input[content_start..content_end];
        let inner_lower = &lower[content_start..content_end];

        let mut rt_collected = String::new();
        let mut rt_cursor = 0_usize;
        while let Some(rel_rt) = inner_lower[rt_cursor..].find("<rt") {
            let rt_start = rt_cursor + rel_rt;
            let Some(rel_rt_open_end) = inner[rt_start..].find('>') else {
                break;
            };
            let rt_body_start = rt_start + rel_rt_open_end + 1;
            let Some(rel_rt_close) = inner_lower[rt_body_start..].find("</rt>") else {
                break;
            };
            let rt_body_end = rt_body_start + rel_rt_close;
            rt_collected.push_str(&strip_html_tags(&inner[rt_body_start..rt_body_end]));
            rt_cursor = rt_body_end + "</rt>".len();
        }

        if rt_collected.trim().is_empty() {
            out.push_str(inner);
        } else {
            out.push_str(rt_collected.trim());
        }
        cursor = content_end + "</ruby>".len();
    }

    out.push_str(&input[cursor..]);
    out
}

fn replace_bracket_furigana(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0_usize;

    while let Some(rel_open) = input[cursor..].find('[') {
        let open_idx = cursor + rel_open;
        out.push_str(&input[cursor..open_idx]);
        let Some(rel_close) = input[open_idx + 1..].find(']') else {
            out.push_str(&input[open_idx..]);
            return out;
        };
        let close_idx = open_idx + 1 + rel_close;
        let inner = &input[open_idx + 1..close_idx];
        if is_kana_annotation(inner) && pop_trailing_kanji_run(&mut out) {
            out.push_str(inner.trim());
        } else {
            out.push_str(&input[open_idx..=close_idx]);
        }
        cursor = close_idx + 1;
    }

    out.push_str(&input[cursor..]);
    out
}

fn replace_parenthesized_furigana(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut cursor = 0_usize;

    while cursor < input.len() {
        let rest = &input[cursor..];
        let next_paren = rest
            .char_indices()
            .find(|&(_, ch)| ch == '(' || ch == '（');
        let Some((rel_open, open_ch)) = next_paren else {
            out.push_str(rest);
            break;
        };

        let open_idx = cursor + rel_open;
        out.push_str(&input[cursor..open_idx]);
        let close_ch = if open_ch == '（' { '）' } else { ')' };
        let body_start = open_idx + open_ch.len_utf8();

        if let Some(rel_close) = input[body_start..].find(close_ch) {
            let close_idx = body_start + rel_close;
            let inner = &input[body_start..close_idx];
            if is_kana_annotation(inner) && pop_trailing_kanji_run(&mut out) {
                out.push_str(inner.trim());
            } else {
                out.push_str(&input[open_idx..close_idx + close_ch.len_utf8()]);
            }
            cursor = close_idx + close_ch.len_utf8();
        } else {
            out.push_str(&input[open_idx..]);
            break;
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_anki_field_text_strips_html_and_sound_tags() {
        let raw = "<div>新（あたら）しい<br/>靴 &amp; 傘&nbsp;[sound:clip.mp3]</div>";
        assert_eq!(clean_anki_field_text(raw), "新（あたら）しい 靴 & 傘");
    }

    #[test]
    fn extract_kana_reading_handles_ruby_brackets_and_parens() {
        assert!(contains_kanji("日本語"));
        assert!(!contains_kanji("にほんご カタカナ。"));

        assert_eq!(
            extract_kana_reading_from_anki_text(
                "<ruby>新<rt>あたら</rt></ruby>しい<ruby>靴<rt>くつ</rt></ruby>"
            ),
            "あたらしいくつ"
        );
        assert_eq!(
            extract_kana_reading_from_anki_text(
                "私[わたし]は 日本語[にほんご]を 勉強[べんきょう]します。"
            ),
            "わたしは にほんごを べんきょうします。"
        );
        assert_eq!(
            extract_kana_reading_from_anki_text("新（あたら）しい靴（くつ）を買（か）った。"),
            "あたらしいくつをかった。"
        );
        assert_eq!(
            extract_kana_reading_from_anki_text("これは(テスト)です"),
            "これは(テスト)です"
        );
    }
}
