// SPDX-License-Identifier: MPL-2.0

use crate::models::{LessonRule, LessonSection, MicroLesson, PitchDiagramSpec, PitchMoraSpec};

const fn m(kana: &'static str, is_high: bool, drop_after: bool) -> PitchMoraSpec {
    PitchMoraSpec {
        kana,
        is_high,
        drop_after,
    }
}

/// All 6 built-in phonetics micro-lessons in curriculum order.
pub const MICRO_LESSONS: &[MicroLesson] = &[
    LESSON_1_MORA_TIMING,
    LESSON_2_FOUR_PITCH_PATTERNS,
    LESSON_3_PARTICLE_ATTACHMENT,
    LESSON_4_VOWEL_DEVOICING,
    LESSON_5_LONG_VOWELS_GEMINATES_NASAL,
    LESSON_6_CONJUGATION_PITCH_SHIFTS,
];

/// Returns all built-in phonetics micro-lessons.
pub fn all_micro_lessons() -> &'static [MicroLesson] {
    MICRO_LESSONS
}

/// Looks up a micro-lesson by its slug ID.
pub fn find_micro_lesson(id: &str) -> Option<&'static MicroLesson> {
    MICRO_LESSONS.iter().find(|lesson| lesson.id == id)
}

const LESSON_1_MORA_TIMING: MicroLesson = MicroLesson {
    id: "mora-timing-vs-stress",
    number: 1,
    title: "Mora Timing & Pitch vs. English Stress",
    subtitle: "Equal-beat rhythm and pitch height without loudness spikes",
    summary: "Japanese words are timed in equal-length morae (beats) and shaped by pitch height (H/L), not English-style loudness or vowel reduction.",
    example_patterns: &["とうきょう", "おおきい", "きって", "しんぶん"],
    sections: &[
        LessonSection {
            heading: "1. Equal-Beat Mora Timing (Isochrony)",
            body: "English is stress-timed: stressed syllables stretch out while unstressed syllables shrink into schwa (\"uh\"). Japanese is mora-timed: every kana beat (mora) occupies roughly the same duration—including the silent pause of っ, the nasal beat of ん, and the second half of a long vowel.",
            rules: &[
                LessonRule {
                    title: "Every kana = 1 beat (except yōon glides)",
                    detail: "Combination glides like きゃ, しゅ, or りょ are a single beat (1 mora), whereas ん, っ, and long-vowel extensions each take a full independent beat.",
                },
                LessonRule {
                    title: "Never reduce unstressed vowels",
                    detail: "Even low-pitch morae keep their crisp vowel quality (a, i, u, e, o). Avoid turning low morae into an English schwa.",
                },
            ],
            diagrams: &[
                PitchDiagramSpec {
                    word: "東京",
                    kana: "とうきょう",
                    morae: &[
                        m("と", false, false),
                        m("う", true, false),
                        m("きょ", true, false),
                        m("う", true, false),
                    ],
                    pattern_label: "Heiban [0] · 4 morae",
                    gloss: "Tokyo (4 equal beats: to-u-kyo-u)",
                },
                PitchDiagramSpec {
                    word: "新聞",
                    kana: "しんぶん",
                    morae: &[
                        m("し", false, false),
                        m("ん", true, false),
                        m("ぶ", true, false),
                        m("ん", true, false),
                    ],
                    pattern_label: "Heiban [0] · 4 morae",
                    gloss: "newspaper (each ん holds 1 full beat)",
                },
            ],
        },
        LessonSection {
            heading: "2. Pitch Accent ≠ Loudness Stress",
            body: "In English, an accented syllable is louder, longer, and higher. In Tokyo Japanese, high (H) morae differ only in fundamental frequency (F0)—not volume or length. Spiking your volume on a high mora makes Japanese sound emphatic or unnatural.",
            rules: &[
                LessonRule {
                    title: "Keep volume steady across H and L",
                    detail: "Think of singing two clean notes on a steady breath rather than punching a stressed syllable.",
                },
                LessonRule {
                    title: "Mora 1 and Mora 2 must differ",
                    detail: "In standard Tokyo Japanese, the first two morae of a phrase always have opposite pitch: either L→H or H→L (never L→L or H→H at the start).",
                },
            ],
            diagrams: &[
                PitchDiagramSpec {
                    word: "雨",
                    kana: "あめ",
                    morae: &[m("あ", true, true), m("め", false, false)],
                    pattern_label: "Atamadaka [1]",
                    gloss: "rain (H→L drop, steady volume)",
                },
                PitchDiagramSpec {
                    word: "飴",
                    kana: "あめ",
                    morae: &[m("あ", false, false), m("め", true, false)],
                    pattern_label: "Heiban [0]",
                    gloss: "candy (L→H rise, no drop)",
                },
            ],
        },
    ],
};

const LESSON_2_FOUR_PITCH_PATTERNS: MicroLesson = MicroLesson {
    id: "four-pitch-patterns",
    number: 2,
    title: "The Four Pitch Patterns",
    subtitle: "Heiban [0], Atamadaka [1], Nakadaka [2..n-1], and Odaka [n]",
    summary: "Every Tokyo Japanese word belongs to one of four pitch-accent shapes determined by where—or whether—the pitch drops.",
    example_patterns: &["さくら", "いのち", "こころ", "おとこ"],
    sections: &[
        LessonSection {
            heading: "1. Heiban [0] — Flat (No Drop)",
            body: "Starts Low on mora 1, rises to High on mora 2, and stays High through the end of the word AND onto any attached particle (が, を, に). There is no pitch drop anywhere.",
            rules: &[
                LessonRule {
                    title: "L-H-H-(H) with no drop",
                    detail: "Over half of Japanese nouns are Heiban. Keep the voice level on a plateau—do not drop at the end of the word.",
                },
            ],
            diagrams: &[PitchDiagramSpec {
                word: "桜が",
                kana: "さくらが",
                morae: &[
                    m("さ", false, false),
                    m("く", true, false),
                    m("ら", true, false),
                    m("が", true, false),
                ],
                pattern_label: "Heiban [0]",
                gloss: "cherry blossom (+ が stays High)",
            }],
        },
        LessonSection {
            heading: "2. Atamadaka [1] — Head-High Drop",
            body: "Starts High on mora 1 and drops immediately after mora 1 (H→L). All remaining morae and attached particles stay Low.",
            rules: &[
                LessonRule {
                    title: "Drop right after mora 1",
                    detail: "Hit mora 1 cleanly at your high pitch, then step down for mora 2 and stay low.",
                },
            ],
            diagrams: &[PitchDiagramSpec {
                word: "命が",
                kana: "いのちが",
                morae: &[
                    m("い", true, true),
                    m("の", false, false),
                    m("ち", false, false),
                    m("が", false, false),
                ],
                pattern_label: "Atamadaka [1]",
                gloss: "life (+ が stays Low)",
            }],
        },
        LessonSection {
            heading: "3. Nakadaka [2..n-1] — Middle Drop",
            body: "Starts Low on mora 1, rises to High on mora 2, and drops after an interior mora (not the first, not the last). Remaining morae and particles stay Low.",
            rules: &[
                LessonRule {
                    title: "The accent number marks the last High mora",
                    detail: "In Nakadaka [2], mora 2 is High and mora 3 drops to Low. In [3], morae 2–3 are High and mora 4 drops.",
                },
            ],
            diagrams: &[PitchDiagramSpec {
                word: "心が",
                kana: "こころが",
                morae: &[
                    m("こ", false, false),
                    m("こ", true, true),
                    m("ろ", false, false),
                    m("が", false, false),
                ],
                pattern_label: "Nakadaka [2]",
                gloss: "heart / mind (drops after 2nd mora)",
            }],
        },
        LessonSection {
            heading: "4. Odaka [n] — Tail Drop (Visible on Particles)",
            body: "Starts Low on mora 1, rises on mora 2, and stays High through the final mora n—then drops immediately after the word onto the following particle. Spoken in isolation without a particle, Odaka sounds identical to Heiban.",
            rules: &[
                LessonRule {
                    title: "Always test nouns with が",
                    detail: "Attaching が reveals whether a word is Heiban (が stays High) or Odaka (が drops Low).",
                },
            ],
            diagrams: &[PitchDiagramSpec {
                word: "男が",
                kana: "おとこが",
                morae: &[
                    m("お", false, false),
                    m("と", true, false),
                    m("こ", true, true),
                    m("が", false, false),
                ],
                pattern_label: "Odaka [3]",
                gloss: "man (drops right onto が)",
            }],
        },
    ],
};

const LESSON_3_PARTICLE_ATTACHMENT: MicroLesson = MicroLesson {
    id: "particle-attachment",
    number: 3,
    title: "Particle Attachment Rules",
    subtitle: "How が/を/に, の flattening, and accented particles behave",
    summary: "Particles do not carry fixed standalone pitch—they inherit the drop (or flatness) of the noun they attach to, with key exceptions like の and から.",
    example_patterns: &["はし", "やま", "にほん", "から", "まで"],
    sections: &[
        LessonSection {
            heading: "1. Standard Case Particles (が, を, に, は, で, へ)",
            body: "Single-mora case particles follow the host noun's accent: they stay High after Heiban [0] nouns, and drop to Low after Odaka [n], Nakadaka, or Atamadaka nouns.",
            rules: &[
                LessonRule {
                    title: "Heiban [0] + が/を/に → Particle stays High",
                    detail: "端 (はし [0], edge) + が → は(L)-し(H)-が(H).",
                },
                LessonRule {
                    title: "Odaka [n] + が/を/に → Particle drops Low",
                    detail: "橋 (はし [2], bridge) + が → は(L)-し(H)-が(L).",
                },
            ],
            diagrams: &[
                PitchDiagramSpec {
                    word: "端が",
                    kana: "はしが",
                    morae: &[
                        m("は", false, false),
                        m("し", true, false),
                        m("が", true, false),
                    ],
                    pattern_label: "Heiban [0] + が",
                    gloss: "edge (stays High on が)",
                },
                PitchDiagramSpec {
                    word: "橋が",
                    kana: "はしが",
                    morae: &[
                        m("は", false, false),
                        m("し", true, true),
                        m("が", false, false),
                    ],
                    pattern_label: "Odaka [2] + が",
                    gloss: "bridge (drops onto が)",
                },
            ],
        },
        LessonSection {
            heading: "2. The Flattening Effect of の",
            body: "Unlike が or を, the possessive particle の often cancels the drop of an Odaka [n] noun, turning the noun + の into a flat Heiban-like contour. (Atamadaka [1] and Nakadaka nouns usually keep their drop.)",
            rules: &[
                LessonRule {
                    title: "Odaka + の often flattens",
                    detail: "山 (やま [2]) + が drops (や-ま-が[L]), but 山の (やまの) commonly stays flat (や-ま-の[H]).",
                },
                LessonRule {
                    title: "Atamadaka [1] keeps its drop before の",
                    detail: "箸 (はし [1], chopsticks) + の → は(H)-し(L)-の(L).",
                },
            ],
            diagrams: &[PitchDiagramSpec {
                word: "山の",
                kana: "やまの",
                morae: &[
                    m("や", false, false),
                    m("ま", true, false),
                    m("の", true, false),
                ],
                pattern_label: "Odaka + の → Flattened",
                gloss: "of the mountain (stays High on の)",
            }],
        },
        LessonSection {
            heading: "3. Accented Particles (から, まで, だけ, ほど)",
            body: "Multi-mora particles can carry their own pitch drop when attached to a Heiban (unaccented) noun. When attached to an accented noun, the noun's earlier drop wins and suppresses the particle's drop.",
            rules: &[
                LessonRule {
                    title: "First drop in a phrase wins",
                    detail: "In Japanese, once a pitch drop occurs in an accentual phrase, no second rise/drop happens until the next phrase.",
                },
                LessonRule {
                    title: "から [1] and まで [1] drop after Heiban nouns",
                    detail: "東京 (とうきょう [0]) + から → と-う-きょ-う-か(H)-ら(L).",
                },
            ],
            diagrams: &[PitchDiagramSpec {
                word: "東京から",
                kana: "とうきょうから",
                morae: &[
                    m("と", false, false),
                    m("う", true, false),
                    m("きょ", true, false),
                    m("う", true, false),
                    m("か", true, true),
                    m("ら", false, false),
                ],
                pattern_label: "Heiban + から [1]",
                gloss: "from Tokyo (drops after か)",
            }],
        },
    ],
};

const LESSON_4_VOWEL_DEVOICING: MicroLesson = MicroLesson {
    id: "vowel-devoicing",
    number: 4,
    title: "Vowel Devoicing (Museika)",
    subtitle: "Whispered い and う in です/ます and voiceless pairs",
    summary: "High vowels i and u naturally lose vocal-fold vibration between voiceless consonants or at the end of です/ます—while still keeping their full mora beat.",
    example_patterns: &["です", "ます", "すき", "きた", "くつ", "ひと"],
    sections: &[
        LessonSection {
            heading: "1. When High Vowels Devoice",
            body: "The high vowels い (/i/) and う (/u/) become voiceless (whispered, like a soft puff of air) when sandwiched between two voiceless consonants (k, s, sh, t, ch, ts, h, f, p) or in sentence-final です and ます.",
            rules: &[
                LessonRule {
                    title: "Classic devoicing pairs",
                    detail: "すき (s[u̥]ki), きた (k[i̥]ta), くつ (k[u̥]tsu), ひと (h[i̥]to), がくせい (gak[u̥]sei).",
                },
                LessonRule {
                    title: "Sentence-final です and ます",
                    detail: "In polite speech, the す in です (des[u̥]) and ます (mas[u̥]) is normally devoiced—avoid saying a heavy \"des-oo\".",
                },
            ],
            diagrams: &[
                PitchDiagramSpec {
                    word: "好き",
                    kana: "すき",
                    morae: &[m("す", false, false), m("き", true, true)],
                    pattern_label: "Devoiced す · [2]",
                    gloss: "liked (す is whispered, still 1 beat)",
                },
                PitchDiagramSpec {
                    word: "靴",
                    kana: "くつ",
                    morae: &[m("く", false, false), m("つ", true, true)],
                    pattern_label: "Devoiced く · [2]",
                    gloss: "shoes (く is whispered between k and ts)",
                },
            ],
        },
        LessonSection {
            heading: "2. Keep the Mora Beat & Pitch Exceptions",
            body: "Devoicing does NOT delete the mora. The mouth still forms the vowel shape and holds its timing beat. Also, consecutive devoicing is usually avoided (only one of two adjacent high vowels devoices), and accented morae resist devoicing in careful speech.",
            rules: &[
                LessonRule {
                    title: "Do not collapse すき into \"ski\"",
                    detail: "Hold the whispered [sɯ̥] beat cleanly before releasing き so the two-mora rhythm stays intact.",
                },
            ],
            diagrams: &[PitchDiagramSpec {
                word: "学生",
                kana: "がくせい",
                morae: &[
                    m("が", false, false),
                    m("く", true, false),
                    m("せ", true, false),
                    m("い", true, false),
                ],
                pattern_label: "Heiban [0] · Devoiced く",
                gloss: "student (く is whispered between k and s)",
            }],
        },
    ],
};

const LESSON_5_LONG_VOWELS_GEMINATES_NASAL: MicroLesson = MicroLesson {
    id: "long-vowels-geminates-nasal",
    number: 5,
    title: "Long Vowels (Chōon), Geminates (っ), & Assimilated ん",
    subtitle: "Duration contrasts that change word meanings",
    summary: "Short vs. long vowels, single vs. doubled consonants (っ), and the chameleon nasal ん are timing-critical contrasts that distinguish everyday words.",
    example_patterns: &["おばさん", "おばあさん", "きって", "しんぶん", "せんせい"],
    sections: &[
        LessonSection {
            heading: "1. Long Vowels (Chōon) — Hold >= 1.5×–2× Mora Length",
            body: "A long vowel is two full morae with the same vowel quality—never an English diphthong glide. Rushing a long vowel below ~1.5× an average mora turns おばあさん (grandmother) into おばさん (aunt), or ビル (building) into ビール (beer).",
            rules: &[
                LessonRule {
                    title: "Keep the vowel pure without gliding",
                    detail: "Hold おう / おお as a steady [oː] and えい / ええ as a steady [eː] in natural speech—do not round off into \"oh-w\" or \"eh-y\".",
                },
                LessonRule {
                    title: "Hold the second beat cleanly",
                    detail: "Give the extended vowel a full second beat (at least 1.5× a normal mora duration).",
                },
            ],
            diagrams: &[
                PitchDiagramSpec {
                    word: "おばさん",
                    kana: "おばさん",
                    morae: &[
                        m("お", false, false),
                        m("ば", true, false),
                        m("さ", true, false),
                        m("ん", true, false),
                    ],
                    pattern_label: "Heiban [0] · 4 morae",
                    gloss: "aunt (short ば)",
                },
                PitchDiagramSpec {
                    word: "おばあさん",
                    kana: "おばあさん",
                    morae: &[
                        m("お", false, false),
                        m("ば", true, true),
                        m("あ", false, false),
                        m("さ", false, false),
                        m("ん", false, false),
                    ],
                    pattern_label: "Nakadaka [2] · 5 morae",
                    gloss: "grandmother (long ばあ)",
                },
            ],
        },
        LessonSection {
            heading: "2. Geminates (っ / Sokuon) — Silent Closure Beat",
            body: "Small っ represents a full mora of silent articulatory closure (for p, t, k) or sustained fricative hiss (for s/sh) before releasing the next consonant. Clipping っ turns きって (stamp) into きて (come).",
            rules: &[
                LessonRule {
                    title: "Freeze the mouth for 1 full beat",
                    detail: "Close your tongue/lips for the upcoming consonant (t, k, p) and hold the silence for one complete beat before releasing.",
                },
            ],
            diagrams: &[PitchDiagramSpec {
                word: "切手",
                kana: "きって",
                morae: &[
                    m("き", false, false),
                    m("っ", true, true),
                    m("て", false, false),
                ],
                pattern_label: "Odaka/Nakadaka · 3 morae",
                gloss: "postage stamp (っ holds 1 silent beat)",
            }],
        },
        LessonSection {
            heading: "3. Assimilated Moraic Nasal (ん)",
            body: "Moraic ん takes a full beat and changes shape depending on what follows it: [m] before p/b/m (しんぶん → shimbun), [n] before t/d/n (おんな), [ŋ] before k/g (てんき), and a uvular nasal [ɴ] at the end of a word (にほん).",
            rules: &[
                LessonRule {
                    title: "Let ん match the next consonant",
                    detail: "Do not force an English \"n\" before b/p/m—close your lips into [m] while holding the full mora beat.",
                },
            ],
            diagrams: &[PitchDiagramSpec {
                word: "天気",
                kana: "てんき",
                morae: &[
                    m("て", true, true),
                    m("ん", false, false),
                    m("き", false, false),
                ],
                pattern_label: "Atamadaka [1] · 3 morae",
                gloss: "weather (ん assimilates to [ŋ] before k)",
            }],
        },
    ],
};

const LESSON_6_CONJUGATION_PITCH_SHIFTS: MicroLesson = MicroLesson {
    id: "conjugation-pitch-shifts",
    number: 6,
    title: "Verb & i-Adjective Conjugation Pitch Shifts",
    subtitle: "Predictable accent movement across ～ます, ～ない, and ～て",
    summary: "Japanese verbs and i-adjectives are either Heiban (flat) or Kifuku (accented). Their pitch drops shift in predictable patterns when conjugated.",
    example_patterns: &["たべる", "たべない", "たべます", "あたらしい", "いく"],
    sections: &[
        LessonSection {
            heading: "1. Two Verb Classes: Flat (Heiban) vs. Accented (Kifuku)",
            body: "Every Japanese verb dictionary form is either Heiban [0] (no drop, e.g., いく, する, あそぶ) or Accented [-2] (drops on the second-to-last mora, e.g., たべる [2], のむ [1], かく [1]).",
            rules: &[
                LessonRule {
                    title: "～ます always drops on ま",
                    detail: "Regardless of whether the verb is Heiban or Accented, the polite ～ます ending places the drop on ま (e.g., いきま↓す, たべま↓す).",
                },
                LessonRule {
                    title: "～ない keeps flat verbs flat, shifts accented verbs back",
                    detail: "Heiban verbs stay flat in ～ない (いか↓ない stays flat: い-か-な-い[H]), while accented verbs drop right before な (たべ↓ない).",
                },
            ],
            diagrams: &[
                PitchDiagramSpec {
                    word: "食べます",
                    kana: "たべます",
                    morae: &[
                        m("た", false, false),
                        m("べ", true, false),
                        m("ま", true, true),
                        m("す", false, false),
                    ],
                    pattern_label: "～ます [3]",
                    gloss: "eat (polite; drop after ま)",
                },
                PitchDiagramSpec {
                    word: "食べない",
                    kana: "たべない",
                    morae: &[
                        m("た", false, false),
                        m("べ", true, true),
                        m("な", false, false),
                        m("い", false, false),
                    ],
                    pattern_label: "Accented ～ない [2]",
                    gloss: "do not eat (drops before ない)",
                },
            ],
        },
        LessonSection {
            heading: "2. i-Adjective Conjugation Shifts",
            body: "Accented i-adjectives (like あたらし↓い) drop on the mora before い. When conjugated to ～くない or ～かった, the accent shifts one mora earlier onto the stem's penultimate mora.",
            rules: &[
                LessonRule {
                    title: "Heiban i-adjectives stay flat in dictionary form",
                    detail: "Words like あかい [0] or つめたい [0] stay High through い, but ～くない places a drop before く (あか↓くない).",
                },
            ],
            diagrams: &[PitchDiagramSpec {
                word: "新しい",
                kana: "あたらしい",
                morae: &[
                    m("あ", false, false),
                    m("た", true, false),
                    m("ら", true, false),
                    m("し", true, true),
                    m("い", false, false),
                ],
                pattern_label: "Nakadaka [4]",
                gloss: "new (drops after し)",
            }],
        },
    ],
};
