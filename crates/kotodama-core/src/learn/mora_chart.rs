// SPDX-License-Identifier: MPL-2.0

use crate::models::{MoraChartCategory, MoraReferenceEntry};

macro_rules! mora {
    ($kana:expr, $kata:expr, $romaji:expr, $row:expr, $cat:expr, $ipa:expr, $art:expr, $trap:expr, $allo:expr, $lesson:expr) => {
        MoraReferenceEntry {
            kana: $kana,
            katakana: $kata,
            romaji: $romaji,
            row_label: $row,
            category: $cat,
            ipa: $ipa,
            articulation: $art,
            english_trap: $trap,
            allophones_and_variations: $allo,
            related_lesson_id: $lesson,
        }
    };
}

const G: MoraChartCategory = MoraChartCategory::Gojuon;
const D: MoraChartCategory = MoraChartCategory::DakutenHandakuten;
const Y: MoraChartCategory = MoraChartCategory::Yoon;
const S: MoraChartCategory = MoraChartCategory::SpecialMorae;

/// Complete Japanese Kana & Mora Pronunciation Reference Table (106 entries).
pub const MORA_CHART: &[MoraReferenceEntry] = &[
    // --- Gojuon: あ-row ---
    mora!("あ", "ア", "a", "あ-row", G, "[a]", "Low central open vowel; jaw relaxed, tongue flat.", "Avoid English /æ/ (cat) or schwa /ə/.", "Short and crisp; steady quality in long ああ.", Some("mora-timing-vs-stress")),
    mora!("い", "イ", "i", "あ-row", G, "[i]", "High front unrounded vowel; tongue blade raised forward.", "Avoid lax English /ɪ/ (sit).", "Devoices to [i̥] between voiceless consonants.", Some("vowel-devoicing")),
    mora!("う", "ウ", "u", "あ-row", G, "[ɯ]", "High back compressed vowel; lips flat/relaxed, not protruded.", "Do not round lips tightly like English 'oo' in 'boot'.", "Often fronted slightly [ɯ̟] after s/t/n; devoices [ɯ̥] between voiceless consonants.", Some("vowel-devoicing")),
    mora!("え", "エ", "e", "あ-row", G, "[e]", "Mid front unrounded vowel, tongue mid-high.", "Do not glide into 'ey' (/eɪ/) at the end.", "Holds steady [eː] in long えい/ええ.", Some("long-vowels-geminates-nasal")),
    mora!("お", "オ", "o", "あ-row", G, "[o]", "Mid back rounded vowel with light lip rounding.", "Do not glide into 'ow' (/oʊ/) like English 'go'.", "Holds steady [oː] in おう/おお.", Some("long-vowels-geminates-nasal")),

    // --- Gojuon: か-row ---
    mora!("か", "カ", "ka", "か-row", G, "[ka]", "Voiceless velar stop [k] with light aspiration + [a].", "Reduce heavy English 'k' puff of air.", "Minimal aspiration word-medially.", None),
    mora!("き", "キ", "ki", "か-row", G, "[kʲi]", "Palatalized velar stop before high front [i].", "Avoid heavy aspiration or lax vowel.", "Devoices [kʲi̥] in きく, きた, etc.", Some("vowel-devoicing")),
    mora!("く", "ク", "ku", "か-row", G, "[kɯ]", "Velar stop [k] + unrounded compressed [ɯ].", "Keep lips flat instead of rounding into 'koo'.", "Frequently devoices [kɯ̥] in くつ, がくせい.", Some("vowel-devoicing")),
    mora!("け", "ケ", "ke", "か-row", G, "[ke]", "Velar stop [k] + pure mid front [e].", "Do not diphthongize into 'kay'.", "Clean [ke] across positions.", None),
    mora!("こ", "コ", "ko", "か-row", G, "[ko]", "Velar stop [k] + pure mid back [o].", "Do not glide into 'kow'.", "Clean [ko] across positions.", None),

    // --- Gojuon: さ-row ---
    mora!("さ", "サ", "sa", "さ-row", G, "[sa]", "Voiceless alveolar fricative + [a].", "Keep crisp [s] without slurring.", "Consistent [sa].", None),
    mora!("し", "シ", "shi", "さ-row", G, "[ɕi]", "Alveolo-palatal fricative (tongue blade flat against hard palate) + [i].", "Do NOT round lips like English 'sh' (/ʃ/).", "Devoices [ɕi̥] in しか, した, あした.", Some("vowel-devoicing")),
    mora!("す", "ス", "su", "さ-row", G, "[sɯ]", "Alveolar fricative + compressed [ɯ].", "Keep lips unrounded; do not turn into 'soo'.", "Strongly devoices [sɯ̥] in です, ます, すき.", Some("vowel-devoicing")),
    mora!("せ", "セ", "se", "さ-row", G, "[se]", "Alveolar fricative + pure [e].", "Avoid 'say' glide.", "Consistent [se].", None),
    mora!("そ", "ソ", "so", "さ-row", G, "[so]", "Alveolar fricative + pure [o].", "Avoid 'sow' glide.", "Consistent [so].", None),

    // --- Gojuon: た-row ---
    mora!("た", "タ", "ta", "た-row", G, "[ta]", "Dental/alveolar voiceless stop + [a] with light aspiration.", "Avoid heavy English aspiration; never flap [ɾ] word-medially like 'butter'.", "Always crisp [t], even between vowels.", None),
    mora!("ち", "チ", "chi", "た-row", G, "[tɕi]", "Voiceless alveolo-palatal affricate + [i]; lips flat.", "Do not round lips like English 'ch' (/tʃ/).", "Devoices [tɕi̥] in ちかい, ちいさい.", Some("vowel-devoicing")),
    mora!("つ", "ツ", "tsu", "た-row", G, "[tsɯ]", "Voiceless alveolar affricate [ts] + unrounded [ɯ].", "Starts with a true 't' stop, even word-initially (e.g. つき).", "Devoices [tsɯ̥] in くつ, つくえ.", Some("vowel-devoicing")),
    mora!("て", "テ", "te", "た-row", G, "[te]", "Dental/alveolar stop + pure [e].", "Do not flap or diphthongize.", "Consistent [te].", None),
    mora!("と", "ト", "to", "た-row", G, "[to]", "Dental/alveolar stop + pure [o].", "Do not glide into 'toe'.", "Consistent [to].", None),

    // --- Gojuon: な-row ---
    mora!("な", "ナ", "na", "な-row", G, "[na]", "Alveolar nasal + [a].", "Avoid nasalizing the following vowel.", "Consistent [na].", None),
    mora!("に", "ニ", "ni", "な-row", G, "[ɲi]", "Palatalized nasal (tongue body raised toward palate) + [i].", "Soften the 'n' toward 'ny' before [i].", "Never devoices.", None),
    mora!("ぬ", "ヌ", "nu", "な-row", G, "[nɯ]", "Alveolar nasal + compressed [ɯ].", "Keep lips unrounded.", "Slight palatalization absent; pure [nɯ].", None),
    mora!("ね", "ネ", "ne", "な-row", G, "[ne]", "Alveolar nasal + pure [e].", "Avoid 'nay' diphthong.", "Consistent [ne].", None),
    mora!("の", "ノ", "no", "な-row", G, "[no]", "Alveolar nasal + pure [o].", "Avoid 'know' diphthong.", "Consistent [no].", Some("particle-attachment")),

    // --- Gojuon: は-row ---
    mora!("は", "ハ", "ha", "は-row", G, "[ha]", "Voiceless glottal fricative + [a].", "Particle は is pronounced [wa].", "Consistent [ha] in content words.", None),
    mora!("ひ", "ヒ", "hi", "は-row", G, "[çi]", "Voiceless palatal fricative (like 'huge' or German 'ich') + [i].", "Do not use a weak glottal 'h'; let air hiss over the raised palate.", "Devoices [çi̥] in ひと, ひかり.", Some("vowel-devoicing")),
    mora!("ふ", "フ", "fu", "は-row", G, "[ɸɯ]", "Bilabial fricative: blow air gently between BOTH lips (no teeth!) + [ɯ].", "Do NOT bite the lower lip like English 'f' (/f/).", "Signature native articulation: soft bilabial [ɸ]. Devoices [ɸɯ̥] in ふく.", Some("vowel-devoicing")),
    mora!("へ", "ヘ", "he", "は-row", G, "[he]", "Glottal fricative + pure [e].", "Particle へ is pronounced [e].", "Consistent [he] in content words.", None),
    mora!("ほ", "ホ", "ho", "は-row", G, "[ho]", "Glottal fricative + pure [o].", "Avoid 'hoe' glide.", "Consistent [ho].", None),

    // --- Gojuon: ま-row ---
    mora!("ま", "マ", "ma", "ま-row", G, "[ma]", "Bilabial nasal + [a].", "Keep [a] clean without English nasal twang.", "Consistent [ma].", None),
    mora!("み", "ミ", "mi", "ま-row", G, "[mʲi]", "Palatalized bilabial nasal + [i].", "Avoid lax /ɪ/.", "Consistent [mʲi].", None),
    mora!("む", "ム", "mu", "ま-row", G, "[mɯ]", "Bilabial nasal + compressed [ɯ].", "Keep lips relaxed after releasing [m].", "Consistent [mɯ].", None),
    mora!("め", "メ", "me", "ま-row", G, "[me]", "Bilabial nasal + pure [e].", "Avoid 'may' glide.", "Consistent [me].", None),
    mora!("も", "モ", "mo", "ま-row", G, "[mo]", "Bilabial nasal + pure [o].", "Avoid 'mow' glide.", "Consistent [mo].", None),

    // --- Gojuon: や-row ---
    mora!("や", "ヤ", "ya", "や-row", G, "[ja]", "Palatal approximant + [a].", "Keep glide brief and smooth.", "Consistent [ja].", None),
    mora!("ゆ", "ユ", "yu", "や-row", G, "[jɯ]", "Palatal approximant + compressed [ɯ].", "Keep lips flat, not 'yoo'.", "Consistent [jɯ].", None),
    mora!("よ", "ヨ", "yo", "や-row", G, "[jo]", "Palatal approximant + pure [o].", "Avoid 'yow' glide.", "Consistent [jo].", None),

    // --- Gojuon: ら-row ---
    mora!("ら", "ラ", "ra", "ら-row", G, "[ɾa]", "Alveolar tap: tongue tip flicks the alveolar ridge ONCE (like 'dd' in 'ladder').", "Never curl the tongue back like English 'r' (/ɹ/) or hold 'l' (/l/).", "Word-initially may sound slightly lateralized [ɺ] or light stop; medially always a quick tap [ɾ].", None),
    mora!("り", "リ", "ri", "ら-row", G, "[ɾʲi]", "Palatalized alveolar tap + [i].", "Single quick tap; avoid English 'r' or 'l'.", "Consistent [ɾʲi].", None),
    mora!("る", "ル", "ru", "ら-row", G, "[ɾɯ]", "Alveolar tap + compressed [ɯ].", "Keep lips flat; single tap.", "Consistent [ɾɯ].", None),
    mora!("れ", "レ", "re", "ら-row", G, "[ɾe]", "Alveolar tap + pure [e].", "Avoid 'ray' glide.", "Consistent [ɾe].", None),
    mora!("ろ", "ロ", "ro", "ら-row", G, "[ɾo]", "Alveolar tap + pure [o].", "Avoid 'row' glide.", "Consistent [ɾo].", None),

    // --- Gojuon: わ-row ---
    mora!("わ", "ワ", "wa", "わ-row", G, "[ɰa]", "Velar/labial-compressed approximant (lips barely rounded) + [a].", "Use much less lip rounding than English 'w'.", "Consistent [ɰa].", None),
    mora!("を", "ヲ", "wo", "わ-row", G, "[o]", "Pronounced [o] as the object particle (rarely [ɰo] in careful song/reading).", "Do NOT pronounce as 'woh' in normal speech.", "Almost exclusively [o] in modern Tokyo Japanese.", Some("particle-attachment")),

    // --- Dakuten / Handakuten ---
    mora!("が", "ガ", "ga", "が-row", D, "[ɡa] / [ŋa]", "Voiced velar stop [ɡ] word-initially; often velar nasal [ŋ] ('ng' in 'singer') word-medially.", "Both [ɡ] and [ŋ] are valid; [ŋ] is traditional in Tokyo medial/particle position.", "Word-medial & particle が frequently realized as [ŋa] by Tokyo speakers.", None),
    mora!("ぎ", "ギ", "gi", "が-row", D, "[ɡʲi] / [ŋʲi]", "Palatalized voiced velar stop/nasal + [i].", "Never pronounce as English 'j' (/dʒ/).", "Word-medial [ŋʲi] variation.", None),
    mora!("ぐ", "グ", "gu", "が-row", D, "[ɡɯ] / [ŋɯ]", "Voiced velar stop/nasal + compressed [ɯ].", "Keep lips unrounded.", "Word-medial [ŋɯ] variation.", None),
    mora!("げ", "ゲ", "ge", "が-row", D, "[ɡe] / [ŋe]", "Voiced velar stop/nasal + pure [e].", "Never 'j' sound; no 'gay' glide.", "Word-medial [ŋe] variation.", None),
    mora!("ご", "ゴ", "go", "が-row", D, "[ɡo] / [ŋo]", "Voiced velar stop/nasal + pure [o].", "Avoid 'goh-w' diphthong.", "Word-medial [ŋo] variation.", None),

    mora!("ざ", "ザ", "za", "ざ-row", D, "[dza] / [za]", "Voiced alveolar affricate [dz] initially/after ん; fricative [z] between vowels.", "Both [dz] and [z] are natural; [dz] is common word-initially.", "Allophonic [dz]~[z] variation.", None),
    mora!("じ", "ジ", "ji", "ざ-row", D, "[dʑi] / [ʑi]", "Voiced alveolo-palatal affricate/fricative + [i] with flat lips.", "Do not round lips like English 'j' (/dʒ/).", "Affricate [dʑi] initially/after ん, often fricative [ʑi] medially.", None),
    mora!("ず", "ズ", "zu", "ざ-row", D, "[dzɯ] / [zɯ]", "Voiced alveolar affricate/fricative + compressed [ɯ].", "Keep lips flat.", "Allophonic [dzɯ]~[zɯ] variation.", None),
    mora!("ぜ", "ゼ", "ze", "ざ-row", D, "[dze] / [ze]", "Voiced alveolar affricate/fricative + pure [e].", "Avoid 'zay' glide.", "Allophonic [dz]~[z] variation.", None),
    mora!("ぞ", "ゾ", "zo", "ざ-row", D, "[dzo] / [zo]", "Voiced alveolar affricate/fricative + pure [o].", "Avoid 'zow' glide.", "Allophonic [dz]~[z] variation.", None),

    mora!("だ", "ダ", "da", "だ-row", D, "[da]", "Voiced dental/alveolar stop + [a].", "Keep tongue forward against teeth/alveolar ridge.", "Consistent [da].", None),
    mora!("ぢ", "ヂ", "ji (di)", "だ-row", D, "[dʑi] / [ʑi]", "Merged with じ in modern standard Tokyo Japanese.", "Pronounce identically to じ.", "Retained in orthography for rendaku/etymology.", None),
    mora!("づ", "ヅ", "zu (du)", "だ-row", D, "[dzɯ] / [zɯ]", "Merged with ず in modern standard Tokyo Japanese.", "Pronounce identically to ず.", "Retained in orthography for rendaku/etymology (e.g. つづく).", None),
    mora!("で", "デ", "de", "だ-row", D, "[de]", "Voiced dental/alveolar stop + pure [e].", "Avoid 'day' glide.", "Consistent [de].", None),
    mora!("ど", "ド", "do", "だ-row", D, "[do]", "Voiced dental/alveolar stop + pure [o].", "Avoid 'dow' glide.", "Consistent [do].", None),

    mora!("ば", "バ", "ba", "ば-row", D, "[ba]", "Voiced bilabial stop + [a].", "Clean closure.", "Consistent [ba].", None),
    mora!("び", "ビ", "bi", "ば-row", D, "[bʲi]", "Palatalized voiced bilabial stop + [i].", "Avoid lax /ɪ/.", "Consistent [bʲi].", None),
    mora!("ぶ", "ブ", "bu", "ば-row", D, "[bɯ]", "Voiced bilabial stop + compressed [ɯ].", "Keep lips unrounded after release.", "Consistent [bɯ].", None),
    mora!("べ", "ベ", "be", "ば-row", D, "[be]", "Voiced bilabial stop + pure [e].", "Avoid 'bay' glide.", "Consistent [be].", None),
    mora!("ぼ", "ボ", "bo", "ば-row", D, "[bo]", "Voiced bilabial stop + pure [o].", "Avoid 'bow' glide.", "Consistent [bo].", None),

    mora!("ぱ", "パ", "pa", "ぱ-row", D, "[pa]", "Voiceless bilabial stop with light aspiration + [a].", "Reduce heavy English 'p' puff.", "Consistent [pa].", None),
    mora!("ぴ", "ピ", "pi", "ぱ-row", D, "[pʲi]", "Palatalized voiceless bilabial stop + [i].", "Light aspiration.", "Can devoice [pʲi̥] between voiceless consonants.", Some("vowel-devoicing")),
    mora!("ぷ", "プ", "pu", "ぱ-row", D, "[pɯ]", "Voiceless bilabial stop + compressed [ɯ].", "Keep lips flat.", "Can devoice [pɯ̥] between voiceless consonants.", Some("vowel-devoicing")),
    mora!("ぺ", "ペ", "pe", "ぱ-row", D, "[pe]", "Voiceless bilabial stop + pure [e].", "Avoid 'pay' glide.", "Consistent [pe].", None),
    mora!("ぽ", "ポ", "po", "ぱ-row", D, "[po]", "Voiceless bilabial stop + pure [o].", "Avoid 'pow' glide.", "Consistent [po].", None),

    // --- Yoon (Glides: 33 entries) ---
    mora!("きゃ", "キャ", "kya", "きゃ-row", Y, "[kʲa]", "Single mora: palatalized [kʲ] releasing directly into [a].", "Keep as 1 beat, not 'ki-ya' (2 beats).", "Clean palatal glide.", Some("mora-timing-vs-stress")),
    mora!("きゅ", "キュ", "kyu", "きゃ-row", Y, "[kʲɯ]", "Single mora: palatalized [kʲ] + compressed [ɯ].", "Keep lips flat; 1 beat.", "Devoices [kʲɯ̥] in きゅうり? No, long vowel resists.", None),
    mora!("きょ", "キョ", "kyo", "きゃ-row", Y, "[kʲo]", "Single mora: palatalized [kʲ] + pure [o].", "1 beat; no 'ow' glide.", "Consistent [kʲo].", None),

    mora!("しゃ", "シャ", "sha", "しゃ-row", Y, "[ɕa]", "Single mora: flat-lipped alveolo-palatal [ɕ] + [a].", "Do not round lips.", "Consistent [ɕa].", None),
    mora!("しゅ", "シュ", "shu", "しゃ-row", Y, "[ɕɯ]", "Single mora: flat-lipped [ɕ] + compressed [ɯ].", "Keep lips unrounded.", "Can devoice [ɕɯ̥] in しゅつ.", Some("vowel-devoicing")),
    mora!("しょ", "ショ", "sho", "しゃ-row", Y, "[ɕo]", "Single mora: flat-lipped [ɕ] + pure [o].", "No 'show' glide.", "Consistent [ɕo].", None),

    mora!("ちゃ", "チャ", "cha", "ちゃ-row", Y, "[tɕa]", "Single mora: flat-lipped affricate [tɕ] + [a].", "Keep lips flat.", "Consistent [tɕa].", None),
    mora!("ちゅ", "チュ", "chu", "ちゃ-row", Y, "[tɕɯ]", "Single mora: flat-lipped affricate [tɕ] + [ɯ].", "Keep lips flat.", "Can devoice [tɕɯ̥].", None),
    mora!("ちょ", "チョ", "cho", "ちゃ-row", Y, "[tɕo]", "Single mora: flat-lipped affricate [tɕ] + [o].", "No 'chow' glide.", "Consistent [tɕo].", None),

    mora!("にゃ", "ニャ", "nya", "にゃ-row", Y, "[ɲa]", "Single mora: palatal nasal [ɲ] + [a].", "1 beat, not 'ni-ya'.", "Consistent [ɲa].", None),
    mora!("にゅ", "ニュ", "nyu", "にゃ-row", Y, "[ɲɯ]", "Single mora: palatal nasal [ɲ] + [ɯ].", "Keep lips unrounded.", "Consistent [ɲɯ].", None),
    mora!("にょ", "ニョ", "nyo", "にゃ-row", Y, "[ɲo]", "Single mora: palatal nasal [ɲ] + [o].", "1 beat.", "Consistent [ɲo].", None),

    mora!("ひゃ", "ヒャ", "hya", "ひゃ-row", Y, "[ça]", "Single mora: voiceless palatal fricative [ç] + [a].", "1 beat.", "Consistent [ça].", None),
    mora!("ひゅ", "ヒュ", "hyu", "ひゃ-row", Y, "[çɯ]", "Single mora: voiceless palatal fricative [ç] + [ɯ].", "Keep lips flat.", "Consistent [çɯ].", None),
    mora!("ひょ", "ヒョ", "hyo", "ひゃ-row", Y, "[ço]", "Single mora: voiceless palatal fricative [ç] + [o].", "1 beat.", "Consistent [ço].", None),

    mora!("みゃ", "ミャ", "mya", "みゃ-row", Y, "[mʲa]", "Single mora: palatalized [mʲ] + [a].", "1 beat.", "Consistent [mʲa].", None),
    mora!("みゅ", "ミュ", "myu", "みゃ-row", Y, "[mʲɯ]", "Single mora: palatalized [mʲ] + [ɯ].", "Keep lips flat after [m].", "Consistent [mʲɯ].", None),
    mora!("みょ", "ミョ", "myo", "みゃ-row", Y, "[mʲo]", "Single mora: palatalized [mʲ] + [o].", "1 beat.", "Consistent [mʲo].", None),

    mora!("りゃ", "リャ", "rya", "りゃ-row", Y, "[ɾʲa]", "Single mora: palatalized alveolar tap [ɾʲ] + [a].", "Quick tap; 1 beat.", "Consistent [ɾʲa].", None),
    mora!("りゅ", "リュ", "ryu", "りゃ-row", Y, "[ɾʲɯ]", "Single mora: palatalized alveolar tap [ɾʲ] + [ɯ].", "Keep lips unrounded.", "Consistent [ɾʲɯ].", None),
    mora!("りょ", "リョ", "ryo", "りゃ-row", Y, "[ɾʲo]", "Single mora: palatalized alveolar tap [ɾʲ] + [o].", "1 beat.", "Consistent [ɾʲo].", None),

    mora!("ぎゃ", "ギャ", "gya", "ぎゃ-row", Y, "[ɡʲa] / [ŋʲa]", "Single mora: palatalized velar stop/nasal + [a].", "1 beat.", "Word-medial [ŋʲa] variation.", None),
    mora!("ぎゅ", "ギュ", "gyu", "ぎゃ-row", Y, "[ɡʲɯ] / [ŋʲɯ]", "Single mora: palatalized velar stop/nasal + [ɯ].", "Keep lips flat.", "Word-medial [ŋʲɯ] variation.", None),
    mora!("ぎょ", "ギョ", "gyo", "ぎゃ-row", Y, "[ɡʲo] / [ŋʲo]", "Single mora: palatalized velar stop/nasal + [o].", "1 beat.", "Word-medial [ŋʲo] variation.", None),

    mora!("じゃ", "ジャ", "ja", "じゃ-row", Y, "[dʑa] / [ʑa]", "Single mora: flat-lipped voiced alveolo-palatal affricate/fricative + [a].", "Do not round lips.", "Affricate [dʑa] initially, fricative [ʑa] medially.", None),
    mora!("じゅ", "ジュ", "ju", "じゃ-row", Y, "[dʑɯ] / [ʑɯ]", "Single mora: flat-lipped voiced alveolo-palatal + [ɯ].", "Keep lips flat.", "Allophonic [dʑɯ]~[ʑɯ].", None),
    mora!("じょ", "ジョ", "jo", "じゃ-row", Y, "[dʑo] / [ʑo]", "Single mora: flat-lipped voiced alveolo-palatal + [o].", "1 beat.", "Allophonic [dʑo]~[ʑo].", None),

    mora!("びゃ", "ビャ", "bya", "びゃ-row", Y, "[bʲa]", "Single mora: palatalized [bʲ] + [a].", "1 beat.", "Consistent [bʲa].", None),
    mora!("びゅ", "ビュ", "byu", "びゃ-row", Y, "[bʲɯ]", "Single mora: palatalized [bʲ] + [ɯ].", "Keep lips flat.", "Consistent [bʲɯ].", None),
    mora!("びょ", "ビョ", "byo", "びゃ-row", Y, "[bʲo]", "Single mora: palatalized [bʲ] + [o].", "1 beat.", "Consistent [bʲo].", None),

    mora!("ぴゃ", "ピャ", "pya", "ぴゃ-row", Y, "[pʲa]", "Single mora: palatalized [pʲ] + [a].", "1 beat.", "Consistent [pʲa].", None),
    mora!("ぴゅ", "ピュ", "pyu", "ぴゃ-row", Y, "[pʲɯ]", "Single mora: palatalized [pʲ] + [ɯ].", "Keep lips flat.", "Consistent [pʲɯ].", None),
    mora!("ぴょ", "ピョ", "pyo", "ぴゃ-row", Y, "[pʲo]", "Single mora: palatalized [pʲ] + [o].", "1 beat.", "Consistent [pʲo].", None),

    // --- Special Morae ---
    mora!(
        "っ",
        "ッ",
        "Q (sokuon)",
        "Special",
        S,
        "[p̚ / t̚ / k̚ / sː]",
        "One full beat of silent articulatory closure (before p/t/k) or sustained fricative hiss (before s/sh).",
        "Do NOT rush or delete the pause—clipping っ turns きって (stamp) into きて (come).",
        "Anticipates the place of articulation of the following consonant.",
        Some("long-vowels-geminates-nasal")
    ),
    mora!(
        "ん",
        "ン",
        "N (hatsuon)",
        "Special",
        S,
        "[m / n / ɲ / ŋ / ɴ / ɰ̃]",
        "One full nasal mora beat whose tongue/lip placement assimilates to whatever follows.",
        "Do not force an English 'n' before p/b/m—let your lips close into [m].",
        "[m] before p/b/m; [n] before t/d/n; [ŋ] before k/g; uvular [ɴ] utterance-finally; nasalized vowel [ɰ̃] before vowels/s/h/r/y/w.",
        Some("long-vowels-geminates-nasal")
    ),
    mora!(
        "ー",
        "ー",
        "R (chōon)",
        "Special",
        S,
        "[ː]",
        "Extends the preceding vowel by one full mora beat (>= 1.5x–2x normal mora length) with zero quality change.",
        "Do NOT glide into an English diphthong (e.g. 'oh-w') or rush the second beat.",
        "Applies to katakana ー as well as hiragana vowel extensions (ああ, いい, うう, えい/ええ, おう/おお).",
        Some("long-vowels-geminates-nasal")
    ),
];

/// Returns all entries in the Kana & Mora Pronunciation Reference Table.
pub fn all_mora_entries() -> &'static [MoraReferenceEntry] {
    MORA_CHART
}

/// Returns all mora reference entries belonging to `category`.
pub fn mora_entries_by_category(category: MoraChartCategory) -> Vec<&'static MoraReferenceEntry> {
    MORA_CHART
        .iter()
        .filter(|entry| entry.category == category)
        .collect()
}

/// Finds a mora reference entry by hiragana, katakana, or romaji.
pub fn find_mora_entry(query: &str) -> Option<&'static MoraReferenceEntry> {
    let trimmed = query.trim();
    MORA_CHART.iter().find(|entry| {
        entry.kana == trimmed || entry.katakana == trimmed || entry.romaji == trimmed
    })
}
