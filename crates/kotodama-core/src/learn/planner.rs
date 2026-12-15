// SPDX-License-Identifier: MPL-2.0

use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use kotodama_scoring::mora::segment_kana_into_morae;

use crate::models::{
    AnkiCard, ByorCorpusEntry, DailyLessonPlan, FocusedPracticeKind, LearnerSkillProfile,
    LessonBlock, LessonBlockKind, LessonGradingState, LessonItem, PerceptionOption,
    PerceptionQuestion, PitchLevel, PitchPatternKind, PracticeTargetClip, PronunciationHazard,
    SkillKey, TeachingPromptInfo,
};
use crate::scoring::card_targets::{
    extract_word_particle_phrase, resolve_canonical_card_target,
};

/// Default number of items in a Pitch Pattern Listening quiz block.
pub const DEFAULT_PITCH_LISTENING_QUIZ_LEN: usize = 20;
/// Number of teaching guide examples shown in Pitch Pattern Listening (2 for each of the 4 patterns).
pub const PITCH_TEACHING_INTRO_LEN: usize = 8;

/// Computes the preferred pitch-contrast magnitude (semitones) for the learner's listening accuracy.
///
/// Below `65%` prefers prominent high-contrast contours (`f32::INFINITY`); `65%..85%` linearly tapers
/// target contrast from `6.0 st` down to `2.0 st`; `>= 85%` returns `None` to prefer subtle native
/// contours (lowest positive semitone step).
pub fn target_pitch_contrast_for_accuracy(accuracy_percent: f32) -> Option<f32> {
    if accuracy_percent < 65.0 {
        Some(f32::INFINITY)
    } else if accuracy_percent < 85.0 {
        let progress = ((accuracy_percent - 65.0) / 20.0).clamp(0.0, 1.0);
        Some(6.0 - 4.0 * progress)
    } else {
        None
    }
}

/// Generates a deterministic ~5–10 minute adaptive daily lesson from the learner's
/// [`LearnerSkillProfile`] and indexed deck corpus.
pub fn generate_daily_lesson(
    date: NaiveDate,
    profile: &LearnerSkillProfile,
    corpus: &[ByorCorpusEntry],
    cards: &[AnkiCard],
) -> DailyLessonPlan {
    let card_map: HashMap<i64, &AnkiCard> = cards.iter().map(|c| (c.card_id, c)).collect();
    let entry_map: HashMap<i64, &ByorCorpusEntry> = corpus.iter().map(|e| (e.card_id, e)).collect();
    let perception_unlocked = profile.is_production_unlocked();
    let listening_accuracy = profile.perception_accuracy_percent();
    let focus_skill = if perception_unlocked {
        profile.weakest_production_skill()
    } else {
        profile.weakest_perception_skill()
    };

    let mut used_card_ids: HashSet<i64> = HashSet::new();
    let mut blocks = Vec::new();

    // 1. Lesson Guide Block (Ungraded Teaching)
    let intro_cards = if perception_unlocked {
        select_exemplars_for_skill(focus_skill, corpus, &card_map, &used_card_ids, 3, true)
    } else {
        select_contrasting_teaching_cards(
            corpus,
            &card_map,
            &used_card_ids,
            PITCH_TEACHING_INTRO_LEN,
        )
    };
    for card in &intro_cards {
        used_card_ids.insert(card.card_id);
    }
    let intro_items: Vec<LessonItem> = intro_cards
        .into_iter()
        .map(|card| {
            let entry = entry_map.get(&card.card_id).copied();
            build_teaching_lesson_item(card, entry, focus_skill)
        })
        .collect();

    let micro_lesson_id = if perception_unlocked {
        focus_skill.micro_lesson_id()
    } else {
        "four-pitch-patterns"
    };
    let guide_title = if perception_unlocked {
        format!("Lesson Guide · {}", focus_skill.label())
    } else {
        "Lesson Guide · Pitch Pattern Listening".to_string()
    };
    blocks.push(LessonBlock {
        kind: LessonBlockKind::TeachingIntro,
        title: guide_title,
        subtitle: "Listen to these recordings from your deck and notice the pitch shape before any grading."
            .to_string(),
        grading_state: LessonGradingState::UngradedTeaching,
        micro_lesson_id: Some(micro_lesson_id.to_string()),
        items: intro_items,
    });

    // 2. Contrasting Listening Practice Block
    let perception_skill = profile.weakest_perception_skill();
    let quiz_count = if perception_unlocked {
        5
    } else {
        DEFAULT_PITCH_LISTENING_QUIZ_LEN
    };
    let perception_items = build_perception_block_items(
        perception_skill,
        corpus,
        &card_map,
        &mut used_card_ids,
        listening_accuracy,
        quiz_count,
    );
    if !perception_items.is_empty() {
        let subtitle = if perception_unlocked {
            "Pick the pitch shape you hear (keys 1–4).".to_string()
        } else {
            let (passed, _) = profile.perception_totals();
            format!(
                "Listening Stage ({passed}/{} passed, {listening_accuracy:.0}% accuracy): reach 100 passed items at 85%+ accuracy to unlock speaking.",
                LearnerSkillProfile::PERCEPTION_MIN_PASSED_ITEMS,
            )
        };
        blocks.push(LessonBlock {
            kind: LessonBlockKind::PerceptionDrill,
            title: "Pitch Pattern Listening".to_string(),
            subtitle,
            grading_state: LessonGradingState::Graded,
            micro_lesson_id: None,
            items: perception_items,
        });
    }

    // 3. Speaking Warmup + Word Pronunciation + Sentence Shadowing (when unlocked)
    if perception_unlocked {
        let warmup_cards =
            select_exemplars_for_skill(focus_skill, corpus, &card_map, &used_card_ids, 1, true);
        if !warmup_cards.is_empty() {
            for card in &warmup_cards {
                used_card_ids.insert(card.card_id);
            }
            let warmup_items = warmup_cards
                .into_iter()
                .map(|card| LessonItem {
                    card: card.clone(),
                    target_clip: PracticeTargetClip::Word,
                    target_skill: focus_skill,
                    perception: None,
                    teaching: None,
                    audio_slice_ms: None,
                    phrase_slice: None,
                })
                .collect();
            blocks.push(LessonBlock {
                kind: LessonBlockKind::UngradedWarmup,
                title: "Speaking Warmup".to_string(),
                subtitle: "One ungraded take to warm up your voice and check your mic.".to_string(),
                grading_state: LessonGradingState::UngradedWarmup,
                micro_lesson_id: None,
                items: warmup_items,
            });
        }

        let blocked_cards =
            select_exemplars_for_skill(focus_skill, corpus, &card_map, &used_card_ids, 6, true);
        if !blocked_cards.is_empty() {
            for card in &blocked_cards {
                used_card_ids.insert(card.card_id);
            }
            let blocked_items = blocked_cards
                .into_iter()
                .map(|card| LessonItem {
                    card: card.clone(),
                    target_clip: PracticeTargetClip::Word,
                    target_skill: focus_skill,
                    perception: None,
                    teaching: None,
                    audio_slice_ms: None,
                    phrase_slice: None,
                })
                .collect();
            blocks.push(LessonBlock {
                kind: LessonBlockKind::BlockedProduction,
                title: format!("Word Pronunciation · {}", focus_skill.label()),
                subtitle: "Practice different words from your deck that share today's focus."
                    .to_string(),
                grading_state: LessonGradingState::Graded,
                micro_lesson_id: None,
                items: blocked_items,
            });
        }

        let sentence_cards = select_sentences_within_length(
            corpus,
            &card_map,
            &used_card_ids,
            profile.sentence_length_ceiling,
            3,
        );
        if !sentence_cards.is_empty() {
            let sentence_items = sentence_cards
                .into_iter()
                .map(|card| LessonItem {
                    card: card.clone(),
                    target_clip: PracticeTargetClip::Sentence,
                    target_skill: SkillKey::RhythmDurationAccuracy,
                    perception: None,
                    teaching: None,
                    audio_slice_ms: None,
                    phrase_slice: None,
                })
                .collect();
            blocks.push(LessonBlock {
                kind: LessonBlockKind::SentenceShadowing,
                title: format!(
                    "Sentence Shadowing (up to {} morae)",
                    profile.sentence_length_ceiling
                ),
                subtitle: "Natural sentences matched to your current Max Sentence Length."
                    .to_string(),
                grading_state: LessonGradingState::Graded,
                micro_lesson_id: None,
                items: sentence_items,
            });
        }
    }

    let focus_label = if perception_unlocked {
        focus_skill.label().to_string()
    } else {
        "Pitch Pattern Listening".to_string()
    };

    DailyLessonPlan {
        date,
        focus_skill,
        focus_label,
        perception_unlocked,
        sentence_length_ceiling: profile.sentence_length_ceiling,
        blocks,
    }
}

/// Generates an on-demand focused drill lesson for a specific [`FocusedPracticeKind`].
pub fn generate_focused_practice_lesson(
    date: NaiveDate,
    kind: FocusedPracticeKind,
    profile: &LearnerSkillProfile,
    corpus: &[ByorCorpusEntry],
    cards: &[AnkiCard],
    weakest_kana: &[String],
) -> DailyLessonPlan {
    let card_map: HashMap<i64, &AnkiCard> = cards.iter().map(|c| (c.card_id, c)).collect();
    let entry_map: HashMap<i64, &ByorCorpusEntry> = corpus.iter().map(|e| (e.card_id, e)).collect();
    let mut used_card_ids: HashSet<i64> = HashSet::new();
    let mut blocks = Vec::new();

    match kind {
        FocusedPracticeKind::PitchListening => {
            let focus_skill = profile.weakest_perception_skill();
            let listening_accuracy = profile.perception_accuracy_percent();
            let intro_cards = select_contrasting_teaching_cards(
                corpus,
                &card_map,
                &used_card_ids,
                PITCH_TEACHING_INTRO_LEN,
            );
            for c in &intro_cards {
                used_card_ids.insert(c.card_id);
            }
            if !intro_cards.is_empty() {
                blocks.push(LessonBlock {
                    kind: LessonBlockKind::TeachingIntro,
                    title: "Lesson Guide · Pitch Pattern Listening".to_string(),
                    subtitle: "Hear two examples from each pitch pattern before the quiz."
                        .to_string(),
                    grading_state: LessonGradingState::UngradedTeaching,
                    micro_lesson_id: Some("four-pitch-patterns".to_string()),
                    items: intro_cards
                        .into_iter()
                        .map(|card| {
                            let entry = entry_map.get(&card.card_id).copied();
                            build_teaching_lesson_item(card, entry, focus_skill)
                        })
                        .collect(),
                });
            }

            let quiz_items = build_perception_block_items(
                focus_skill,
                corpus,
                &card_map,
                &mut used_card_ids,
                listening_accuracy,
                DEFAULT_PITCH_LISTENING_QUIZ_LEN,
            );
            if !quiz_items.is_empty() {
                blocks.push(LessonBlock {
                    kind: LessonBlockKind::PerceptionDrill,
                    title: "Pitch Pattern Listening".to_string(),
                    subtitle: "Pick the pitch pattern you hear (keys 1–4).".to_string(),
                    grading_state: LessonGradingState::Graded,
                    micro_lesson_id: None,
                    items: quiz_items,
                });
            }

            DailyLessonPlan {
                date,
                focus_skill,
                focus_label: "Pitch Pattern Listening".to_string(),
                perception_unlocked: profile.is_production_unlocked(),
                sentence_length_ceiling: profile.sentence_length_ceiling,
                blocks,
            }
        }
        FocusedPracticeKind::PitchAccent => {
            let focus_skill = profile.weakest_production_skill();
            let mut candidates: Vec<&ByorCorpusEntry> = corpus
                .iter()
                .filter(|e| card_map.contains_key(&e.card_id) && e.mora_count >= 2)
                .collect();
            sort_corpus_preferring_3_to_4_morae(&mut candidates, &card_map);
            let chosen = interleave_four_pattern_buckets(&candidates, 20);
            let drill_items: Vec<LessonItem> = chosen
                .into_iter()
                .filter_map(|entry| {
                    let card = (*card_map.get(&entry.card_id)?).clone();
                    let target_skill = production_skill_for_entry(entry);
                    Some(LessonItem {
                        card,
                        target_clip: PracticeTargetClip::Word,
                        target_skill,
                        perception: None,
                        teaching: None,
                        audio_slice_ms: None,
                        phrase_slice: None,
                    })
                })
                .collect();
            if !drill_items.is_empty() {
                blocks.push(LessonBlock {
                    kind: LessonBlockKind::BlockedProduction,
                    title: "Pitch Accent Speaking".to_string(),
                    subtitle: "Speak words across your deck's pitch patterns and compare your live pitch curve."
                        .to_string(),
                    grading_state: LessonGradingState::Graded,
                    micro_lesson_id: None,
                    items: drill_items,
                });
            }

            DailyLessonPlan {
                date,
                focus_skill,
                focus_label: kind.label().to_string(),
                perception_unlocked: profile.is_production_unlocked(),
                sentence_length_ceiling: profile.sentence_length_ceiling,
                blocks,
            }
        }
        FocusedPracticeKind::MoraRhythm => {
            let rhythm_skill = SkillKey::RhythmDurationAccuracy;
            let rhythm_candidates = filter_and_sort_corpus(corpus, &card_map, &used_card_ids, |e| {
                e.hazards.contains(&PronunciationHazard::Sokuon)
                    || e.hazards.contains(&PronunciationHazard::LongVowel)
                    || e.hazards.contains(&PronunciationHazard::TrickyMora)
            });

            let intro_cards =
                take_cards_with_fallback(&rhythm_candidates, corpus, &card_map, &mut used_card_ids, 2);
            if !intro_cards.is_empty() {
                blocks.push(LessonBlock {
                    kind: LessonBlockKind::TeachingIntro,
                    title: "Lesson Guide · Mora Rhythm".to_string(),
                    subtitle: "Listen to steady timing on doubled consonants and long vowels."
                        .to_string(),
                    grading_state: LessonGradingState::UngradedTeaching,
                    micro_lesson_id: Some("long-vowels-geminates-nasal".to_string()),
                    items: intro_cards
                        .into_iter()
                        .map(|card| {
                            let entry = entry_map.get(&card.card_id).copied();
                            build_teaching_lesson_item(card, entry, rhythm_skill)
                        })
                        .collect(),
                });
            }

            let warmup_cards =
                take_cards_with_fallback(&rhythm_candidates, corpus, &card_map, &mut used_card_ids, 1);
            if !warmup_cards.is_empty() {
                blocks.push(LessonBlock {
                    kind: LessonBlockKind::UngradedWarmup,
                    title: "Speaking Warmup".to_string(),
                    subtitle: "One ungraded take to warm up your voice and check your mic."
                        .to_string(),
                    grading_state: LessonGradingState::UngradedWarmup,
                    micro_lesson_id: None,
                    items: warmup_cards
                        .into_iter()
                        .map(|card| LessonItem {
                            card: card.clone(),
                            target_clip: PracticeTargetClip::Word,
                            target_skill: rhythm_skill,
                            perception: None,
                            teaching: None,
                            audio_slice_ms: None,
                            phrase_slice: None,
                        })
                        .collect(),
                });
            }

            let drill_cards =
                take_cards_with_fallback(&rhythm_candidates, corpus, &card_map, &mut used_card_ids, 6);
            if !drill_cards.is_empty() {
                blocks.push(LessonBlock {
                    kind: LessonBlockKind::BlockedProduction,
                    title: "Mora Rhythm Practice".to_string(),
                    subtitle: "Hold long vowels and silent っ beats clearly.".to_string(),
                    grading_state: LessonGradingState::Graded,
                    micro_lesson_id: None,
                    items: drill_cards
                        .into_iter()
                        .map(|card| LessonItem {
                            card: card.clone(),
                            target_clip: PracticeTargetClip::Word,
                            target_skill: rhythm_skill,
                            perception: None,
                            teaching: None,
                            audio_slice_ms: None,
                            phrase_slice: None,
                        })
                        .collect(),
                });
            }

            DailyLessonPlan {
                date,
                focus_skill: rhythm_skill,
                focus_label: kind.label().to_string(),
                perception_unlocked: profile.is_production_unlocked(),
                sentence_length_ceiling: profile.sentence_length_ceiling,
                blocks,
            }
        }
        FocusedPracticeKind::SentenceShadowing => {
            let skill = SkillKey::RhythmDurationAccuracy;
            let warmup = select_sentences_within_length(
                corpus,
                &card_map,
                &used_card_ids,
                profile.sentence_length_ceiling,
                1,
            );
            for c in &warmup {
                used_card_ids.insert(c.card_id);
            }
            if !warmup.is_empty() {
                blocks.push(LessonBlock {
                    kind: LessonBlockKind::UngradedWarmup,
                    title: "Speaking Warmup".to_string(),
                    subtitle: "Shadow one short sentence to calibrate your mic and pacing."
                        .to_string(),
                    grading_state: LessonGradingState::UngradedWarmup,
                    micro_lesson_id: None,
                    items: warmup
                        .into_iter()
                        .map(|card| LessonItem {
                            card: card.clone(),
                            target_clip: PracticeTargetClip::Sentence,
                            target_skill: skill,
                            perception: None,
                            teaching: None,
                            audio_slice_ms: None,
                            phrase_slice: None,
                        })
                        .collect(),
                });
            }

            let sentences = select_sentences_within_length(
                corpus,
                &card_map,
                &used_card_ids,
                profile.sentence_length_ceiling,
                5,
            );
            if !sentences.is_empty() {
                blocks.push(LessonBlock {
                    kind: LessonBlockKind::SentenceShadowing,
                    title: format!(
                        "Sentence Shadowing (up to {} morae)",
                        profile.sentence_length_ceiling
                    ),
                    subtitle: "Natural sentences matched to your current Max Sentence Length."
                        .to_string(),
                    grading_state: LessonGradingState::Graded,
                    micro_lesson_id: None,
                    items: sentences
                        .into_iter()
                        .map(|card| LessonItem {
                            card: card.clone(),
                            target_clip: PracticeTargetClip::Sentence,
                            target_skill: skill,
                            perception: None,
                            teaching: None,
                            audio_slice_ms: None,
                            phrase_slice: None,
                        })
                        .collect(),
                });
            }

            DailyLessonPlan {
                date,
                focus_skill: skill,
                focus_label: kind.label().to_string(),
                perception_unlocked: profile.is_production_unlocked(),
                sentence_length_ceiling: profile.sentence_length_ceiling,
                blocks,
            }
        }
        FocusedPracticeKind::WeakestKana => {
            let skill = SkillKey::RhythmHazard(PronunciationHazard::TrickyMora);
            let kana_candidates = filter_and_sort_corpus(corpus, &card_map, &used_card_ids, |e| {
                !weakest_kana.is_empty()
                    && weakest_kana
                        .iter()
                        .any(|k| !k.is_empty() && e.canonical_kana.contains(k.as_str()))
            });

            let intro_cards =
                take_cards_with_fallback(&kana_candidates, corpus, &card_map, &mut used_card_ids, 2);
            if !intro_cards.is_empty() {
                blocks.push(LessonBlock {
                    kind: LessonBlockKind::TeachingIntro,
                    title: "Lesson Guide · Weakest Kana".to_string(),
                    subtitle: "Hear your target sounds in clean words before speaking.".to_string(),
                    grading_state: LessonGradingState::UngradedTeaching,
                    micro_lesson_id: Some("mora-timing-vs-stress".to_string()),
                    items: intro_cards
                        .into_iter()
                        .map(|card| {
                            let entry = entry_map.get(&card.card_id).copied();
                            build_teaching_lesson_item(card, entry, skill)
                        })
                        .collect(),
                });
            }

            let drill_cards =
                take_cards_with_fallback(&kana_candidates, corpus, &card_map, &mut used_card_ids, 6);
            if !drill_cards.is_empty() {
                blocks.push(LessonBlock {
                    kind: LessonBlockKind::BlockedProduction,
                    title: "Weakest Kana Practice".to_string(),
                    subtitle: "Speak words containing your lowest-scoring sounds.".to_string(),
                    grading_state: LessonGradingState::Graded,
                    micro_lesson_id: None,
                    items: drill_cards
                        .into_iter()
                        .map(|card| LessonItem {
                            card: card.clone(),
                            target_clip: PracticeTargetClip::Word,
                            target_skill: skill,
                            perception: None,
                            teaching: None,
                            audio_slice_ms: None,
                            phrase_slice: None,
                        })
                        .collect(),
                });
            }

            DailyLessonPlan {
                date,
                focus_skill: skill,
                focus_label: kind.label().to_string(),
                perception_unlocked: profile.is_production_unlocked(),
                sentence_length_ceiling: profile.sentence_length_ceiling,
                blocks,
            }
        }
    }
}

/// Builds a 4-question Placement Check covering all four contrasting pitch patterns so
/// experienced learners can unlock Word Pronunciation immediately.
pub fn generate_placement_check(
    corpus: &[ByorCorpusEntry],
    cards: &[AnkiCard],
) -> Vec<LessonItem> {
    let card_map: HashMap<i64, &AnkiCard> = cards.iter().map(|c| (c.card_id, c)).collect();
    let mut used = HashSet::new();
    build_perception_block_items(
        SkillKey::PerceptionHeibanVsOdakaParticle,
        corpus,
        &card_map,
        &mut used,
        75.0,
        4,
    )
}

/// Builds 4-choice pitch-pattern listening options (*Heiban*, *Atamadaka*, *Nakadaka*, *Odaka*)
/// for a deck recording, using word + particle phrase clips when available.
pub fn build_perception_question(
    card: &AnkiCard,
    entry: &ByorCorpusEntry,
    target_skill: SkillKey,
) -> PerceptionQuestion {
    let word_utt = resolve_canonical_card_target(card, PracticeTargetClip::Word)
        .ok()
        .flatten();
    let sentence_utt = resolve_canonical_card_target(card, PracticeTargetClip::Sentence)
        .ok()
        .flatten();
    let phrase = extract_word_particle_phrase(card, word_utt.as_ref(), sentence_utt.as_ref());
    let has_sentence_audio = card
        .sentence_audio
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let is_particle_phrase =
        has_sentence_audio && (phrase.is_some() || entry.has_particle_context);

    let morae = segment_kana_into_morae(&entry.canonical_kana);
    let correct = entry.pitch_pattern;
    let particle_morae: Vec<String> = phrase
        .as_ref()
        .map(|p| p.particle_morae.clone())
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| {
            entry
                .particle_surface
                .as_deref()
                .map(segment_kana_into_morae)
                .filter(|m| !m.is_empty())
                .unwrap_or_else(|| vec!["が".to_string()])
        });

    let candidate_patterns = [
        PitchPatternKind::Heiban,
        PitchPatternKind::Atamadaka,
        PitchPatternKind::Nakadaka,
        PitchPatternKind::Odaka,
    ];

    let options = candidate_patterns
        .into_iter()
        .enumerate()
        .map(|(index, pattern)| {
            let is_correct = match correct {
                PitchPatternKind::MultiPhrase => pattern == PitchPatternKind::Nakadaka,
                _ => pattern == correct,
            };
            let mora_specs =
                synthesize_pattern_mora_specs(&morae, pattern, is_particle_phrase, &particle_morae);
            PerceptionOption {
                index,
                label: pattern.perception_label(is_particle_phrase).to_string(),
                mora_specs,
                is_correct,
            }
        })
        .collect();

    let audio_filename = if is_particle_phrase {
        card.sentence_audio
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| card.word_audio.clone())
    } else {
        card.word_audio.clone()
    };

    PerceptionQuestion {
        card_id: card.card_id,
        word: card.word.clone(),
        kana: entry.canonical_kana.clone(),
        audio_filename,
        is_particle_phrase,
        correct_pattern: correct,
        options,
        target_skill,
        highlighted_phrase: phrase.as_ref().map(|p| p.target_phrase.clone()),
        sentence_context: phrase.as_ref().map(|p| p.sentence_text.clone()),
    }
}

/// Builds a rich [`TeachingPromptInfo`] with pitch-shape cells, exact pattern label,
/// and a plain-English listening tip.
pub fn build_teaching_prompt(card: &AnkiCard, entry: &ByorCorpusEntry) -> TeachingPromptInfo {
    let resolved_word = resolve_canonical_card_target(card, PracticeTargetClip::Word)
        .ok()
        .flatten()
        .filter(|utt| !utt.morae.is_empty() && utt.accent_phrase_count <= 1);
    let resolved_sentence = card
        .sentence_audio
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
        .then(|| {
            resolve_canonical_card_target(card, PracticeTargetClip::Sentence)
                .ok()
                .flatten()
        })
        .flatten();
    let phrase =
        extract_word_particle_phrase(card, resolved_word.as_ref(), resolved_sentence.as_ref());

    let (canonical_kana, pattern, mut mora_specs, drop_pos) = if let Some(utt) = resolved_word {
        let pattern = PitchPatternKind::from_canonical_utterance(&utt);
        let drop_pos = utt.morae.iter().position(|m| m.is_accent_nucleus);
        let specs = utt
            .morae
            .iter()
            .map(|m| {
                (
                    m.kana.clone(),
                    m.pitch_level == PitchLevel::High,
                    m.is_accent_nucleus,
                )
            })
            .collect();
        (utt.canonical_kana, pattern, specs, drop_pos)
    } else {
        let morae = segment_kana_into_morae(&entry.canonical_kana);
        let specs = synthesize_pattern_mora_specs(&morae, entry.pitch_pattern, false, &[]);
        let drop_pos = specs.iter().position(|(_, _, drop_after)| *drop_after);
        (
            entry.canonical_kana.clone(),
            entry.pitch_pattern,
            specs,
            drop_pos,
        )
    };

    if let Some(phrase_info) = phrase.as_ref()
        && card
            .sentence_audio
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
    {
        if pattern == PitchPatternKind::Odaka
            && let Some(last) = mora_specs.last_mut()
        {
            last.2 = true;
        }
        let particle_high = pattern == PitchPatternKind::Heiban;
        for kana in &phrase_info.particle_morae {
            mora_specs.push((kana.clone(), particle_high, false));
        }
    }

    let (pattern_label, listening_tip) = match pattern {
        PitchPatternKind::Heiban => (
            "Heiban · Rises on mora 2 and stays high".to_string(),
            "Listen for a low first beat, then a steady high tone that stays high onto the following particle."
                .to_string(),
        ),
        PitchPatternKind::Atamadaka => (
            "Atamadaka · Drops after mora 1".to_string(),
            "Listen for a bright, high first beat that drops immediately on the second beat."
                .to_string(),
        ),
        PitchPatternKind::Nakadaka => {
            let drop_mora = drop_pos.map_or(2, |idx| idx + 1);
            (
                format!("Nakadaka · Drops after mora {drop_mora}"),
                format!(
                    "Listen for the voice rising on beat 2, then stepping down right after beat {drop_mora}."
                ),
            )
        }
        PitchPatternKind::Odaka => (
            "Odaka · Drops onto the following particle".to_string(),
            "Unlike Heiban, the voice drops sharply onto the particle right after the word ends."
                .to_string(),
        ),
        PitchPatternKind::MultiPhrase => (
            "Multi-Phrase".to_string(),
            "Listen for each phrase starting fresh with its own pitch shape.".to_string(),
        ),
    };

    TeachingPromptInfo {
        pattern,
        pattern_label,
        listening_tip,
        mora_specs,
        canonical_kana,
        highlighted_phrase: phrase.as_ref().map(|p| p.target_phrase.clone()),
        sentence_context: phrase.as_ref().map(|p| p.sentence_text.clone()),
    }
}

fn build_teaching_lesson_item(
    card: &AnkiCard,
    entry: Option<&ByorCorpusEntry>,
    target_skill: SkillKey,
) -> LessonItem {
    let teaching = entry.map(|e| build_teaching_prompt(card, e));
    let word_utt = resolve_canonical_card_target(card, PracticeTargetClip::Word)
        .ok()
        .flatten();
    let sentence_utt = resolve_canonical_card_target(card, PracticeTargetClip::Sentence)
        .ok()
        .flatten();
    let phrase_slice = extract_word_particle_phrase(card, word_utt.as_ref(), sentence_utt.as_ref());
    let has_sentence_audio = card
        .sentence_audio
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let use_sentence_phrase = has_sentence_audio
        && (phrase_slice.is_some() || entry.is_some_and(|e| e.has_particle_context));
    let target_clip = if use_sentence_phrase {
        PracticeTargetClip::Sentence
    } else {
        PracticeTargetClip::Word
    };
    let audio_slice_ms = if use_sentence_phrase {
        entry.and_then(|e| e.phrase_slice_start_ms.zip(e.phrase_slice_end_ms))
    } else {
        None
    };

    LessonItem {
        card: card.clone(),
        target_clip,
        target_skill,
        perception: None,
        teaching,
        audio_slice_ms,
        phrase_slice,
    }
}

fn teaching_length_rank(mora_count: usize) -> u8 {
    match mora_count {
        3 | 4 => 0,
        5 | 6 => 1,
        7.. => 2,
        _ => 3,
    }
}

fn has_particle_phrase_clip(entry: &ByorCorpusEntry, card_map: &HashMap<i64, &AnkiCard>) -> bool {
    let has_sentence_audio = card_map
        .get(&entry.card_id)
        .and_then(|c| c.sentence_audio.as_deref())
        .is_some_and(|s| !s.trim().is_empty());
    has_sentence_audio && (entry.particle_surface.is_some() || entry.has_particle_context)
}

fn compare_pitch_contrast(
    a: Option<f32>,
    b: Option<f32>,
    accuracy_percent: f32,
) -> std::cmp::Ordering {
    match (a.filter(|v| v.is_finite()), b.filter(|v| v.is_finite())) {
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
        (Some(va), Some(vb)) => match target_pitch_contrast_for_accuracy(accuracy_percent) {
            Some(target) if target.is_infinite() => vb.total_cmp(&va),
            Some(target) => (va - target)
                .abs()
                .total_cmp(&(vb - target).abs())
                .then_with(|| vb.total_cmp(&va)),
            None => va.total_cmp(&vb),
        },
    }
}

fn sort_corpus_preferring_3_to_4_morae(
    entries: &mut [&ByorCorpusEntry],
    card_map: &HashMap<i64, &AnkiCard>,
) {
    entries.sort_by(|a, b| {
        let a_issues = card_map
            .get(&a.card_id)
            .map_or(0, |c| c.audio_issues.len());
        let b_issues = card_map
            .get(&b.card_id)
            .map_or(0, |c| c.audio_issues.len());
        teaching_length_rank(a.mora_count)
            .cmp(&teaching_length_rank(b.mora_count))
            .then_with(|| a_issues.cmp(&b_issues))
            .then_with(|| a.last_practiced_at_ms.cmp(&b.last_practiced_at_ms))
            .then_with(|| a.practice_count.cmp(&b.practice_count))
            .then_with(|| a.card_id.cmp(&b.card_id))
    });
}

fn sort_corpus_for_pitch_listening(
    entries: &mut [&ByorCorpusEntry],
    card_map: &HashMap<i64, &AnkiCard>,
    listening_accuracy_percent: f32,
) {
    entries.sort_by(|a, b| {
        let a_phrase = has_particle_phrase_clip(a, card_map);
        let b_phrase = has_particle_phrase_clip(b, card_map);
        let a_issues = card_map
            .get(&a.card_id)
            .map_or(0, |c| c.audio_issues.len());
        let b_issues = card_map
            .get(&b.card_id)
            .map_or(0, |c| c.audio_issues.len());

        b_phrase
            .cmp(&a_phrase)
            .then_with(|| teaching_length_rank(a.mora_count).cmp(&teaching_length_rank(b.mora_count)))
            .then_with(|| {
                compare_pitch_contrast(
                    a.pitch_contrast_st,
                    b.pitch_contrast_st,
                    listening_accuracy_percent,
                )
            })
            .then_with(|| a_issues.cmp(&b_issues))
            .then_with(|| a.last_practiced_at_ms.cmp(&b.last_practiced_at_ms))
            .then_with(|| a.practice_count.cmp(&b.practice_count))
            .then_with(|| a.card_id.cmp(&b.card_id))
    });
}

fn filter_and_sort_corpus<'a, F>(
    corpus: &'a [ByorCorpusEntry],
    card_map: &HashMap<i64, &AnkiCard>,
    used_card_ids: &HashSet<i64>,
    predicate: F,
) -> Vec<&'a ByorCorpusEntry>
where
    F: Fn(&ByorCorpusEntry) -> bool,
{
    let mut entries: Vec<&ByorCorpusEntry> = corpus
        .iter()
        .filter(|e| !used_card_ids.contains(&e.card_id) && card_map.contains_key(&e.card_id))
        .filter(|e| predicate(e))
        .collect();
    sort_corpus_preferring_3_to_4_morae(&mut entries, card_map);
    entries
}

fn take_cards_with_fallback<'a>(
    primary: &[&ByorCorpusEntry],
    corpus: &[ByorCorpusEntry],
    card_map: &HashMap<i64, &'a AnkiCard>,
    used_card_ids: &mut HashSet<i64>,
    limit: usize,
) -> Vec<&'a AnkiCard> {
    let mut selected = Vec::with_capacity(limit);
    for entry in primary {
        if selected.len() >= limit {
            break;
        }
        if used_card_ids.contains(&entry.card_id) {
            continue;
        }
        if let Some(&card) = card_map.get(&entry.card_id) {
            used_card_ids.insert(entry.card_id);
            selected.push(card);
        }
    }

    if selected.len() < limit {
        let fallback = filter_and_sort_corpus(corpus, card_map, used_card_ids, |e| e.mora_count >= 2);
        for entry in fallback {
            if selected.len() >= limit {
                break;
            }
            if used_card_ids.contains(&entry.card_id) {
                continue;
            }
            if let Some(&card) = card_map.get(&entry.card_id) {
                used_card_ids.insert(entry.card_id);
                selected.push(card);
            }
        }
    }

    selected
}

fn select_contrasting_teaching_cards<'a>(
    corpus: &[ByorCorpusEntry],
    card_map: &HashMap<i64, &'a AnkiCard>,
    used_card_ids: &HashSet<i64>,
    limit: usize,
) -> Vec<&'a AnkiCard> {
    let mut available: Vec<&ByorCorpusEntry> = corpus
        .iter()
        .filter(|e| {
            !used_card_ids.contains(&e.card_id)
                && card_map.contains_key(&e.card_id)
                && e.mora_count >= 2
        })
        .collect();
    // For Teaching guides, favor word+particle phrases, 3-4 morae, and clear prominent contrast (< 65% sorting).
    sort_corpus_for_pitch_listening(&mut available, card_map, 0.0);

    let ordered = interleave_four_pattern_buckets(&available, limit);
    ordered
        .into_iter()
        .filter_map(|entry| card_map.get(&entry.card_id).copied())
        .collect()
}

fn production_skill_for_entry(entry: &ByorCorpusEntry) -> SkillKey {
    match entry.pitch_pattern {
        PitchPatternKind::Heiban if entry.is_heavy_initial => {
            SkillKey::ProductionHeavyInitialHeiban
        }
        PitchPatternKind::Heiban | PitchPatternKind::MultiPhrase => SkillKey::ProductionHeiban,
        PitchPatternKind::Atamadaka => SkillKey::ProductionAtamadaka,
        PitchPatternKind::Nakadaka => SkillKey::ProductionNakadaka,
        PitchPatternKind::Odaka => SkillKey::ProductionOdaka,
    }
}

fn perception_skill_for_entry(entry: &ByorCorpusEntry, requested: SkillKey) -> SkillKey {
    if requested == SkillKey::PerceptionDurationContrast
        && (entry.hazards.contains(&PronunciationHazard::Sokuon)
            || entry.hazards.contains(&PronunciationHazard::LongVowel))
    {
        return SkillKey::PerceptionDurationContrast;
    }
    if entry.has_particle_context
        && matches!(
            entry.pitch_pattern,
            PitchPatternKind::Heiban | PitchPatternKind::Odaka
        )
    {
        return SkillKey::PerceptionHeibanVsOdakaParticle;
    }
    match entry.pitch_pattern {
        PitchPatternKind::Atamadaka => SkillKey::PerceptionAtamadaka,
        PitchPatternKind::Nakadaka => SkillKey::PerceptionNakadaka,
        PitchPatternKind::Heiban | PitchPatternKind::Odaka | PitchPatternKind::MultiPhrase => {
            SkillKey::PerceptionFlatIsolated
        }
    }
}

fn interleave_four_pattern_buckets<'a>(
    entries: &[&'a ByorCorpusEntry],
    count: usize,
) -> Vec<&'a ByorCorpusEntry> {
    if count == 0 || entries.is_empty() {
        return Vec::new();
    }
    let mut heiban = Vec::new();
    let mut atamadaka = Vec::new();
    let mut nakadaka = Vec::new();
    let mut odaka = Vec::new();
    let mut other = Vec::new();
    for &entry in entries {
        match entry.pitch_pattern {
            PitchPatternKind::Heiban => heiban.push(entry),
            PitchPatternKind::Atamadaka => atamadaka.push(entry),
            PitchPatternKind::Nakadaka => nakadaka.push(entry),
            PitchPatternKind::Odaka => odaka.push(entry),
            PitchPatternKind::MultiPhrase => other.push(entry),
        }
    }
    let buckets = [heiban, atamadaka, nakadaka, odaka];
    let mut chosen: Vec<&ByorCorpusEntry> = Vec::with_capacity(count);
    let mut chosen_ids = HashSet::new();
    let mut round = 0;
    while chosen.len() < count {
        let mut added_any = false;
        for bucket in &buckets {
            if chosen.len() >= count {
                break;
            }
            if let Some(entry) = bucket.get(round).copied()
                && chosen_ids.insert(entry.card_id)
            {
                chosen.push(entry);
                added_any = true;
            }
        }
        if !added_any {
            break;
        }
        round += 1;
    }

    if chosen.len() < count {
        for entry in other.into_iter().chain(entries.iter().copied()) {
            if chosen.len() >= count {
                break;
            }
            if chosen_ids.insert(entry.card_id) {
                chosen.push(entry);
            }
        }
    }
    chosen
}

fn build_perception_block_items(
    perception_skill: SkillKey,
    corpus: &[ByorCorpusEntry],
    card_map: &HashMap<i64, &AnkiCard>,
    used_card_ids: &mut HashSet<i64>,
    listening_accuracy_percent: f32,
    count: usize,
) -> Vec<LessonItem> {
    let mut available: Vec<&ByorCorpusEntry> = corpus
        .iter()
        .filter(|e| {
            !used_card_ids.contains(&e.card_id)
                && card_map.contains_key(&e.card_id)
                && e.mora_count >= 2
        })
        .collect();
    sort_corpus_for_pitch_listening(&mut available, card_map, listening_accuracy_percent);

    // Strictly prefer 3-4 mora words before falling back to shorter/longer words.
    let ideal_len: Vec<&ByorCorpusEntry> = available
        .iter()
        .copied()
        .filter(|e| matches!(e.mora_count, 3 | 4))
        .collect();
    let mut chosen = interleave_four_pattern_buckets(&ideal_len, count);
    if chosen.len() < count {
        let mut chosen_ids: HashSet<i64> = chosen.iter().map(|e| e.card_id).collect();
        let remaining: Vec<&ByorCorpusEntry> = available
            .iter()
            .copied()
            .filter(|e| !chosen_ids.contains(&e.card_id))
            .collect();
        let extra = interleave_four_pattern_buckets(&remaining, count - chosen.len());
        for entry in extra {
            if chosen_ids.insert(entry.card_id) {
                chosen.push(entry);
            }
        }
    }

    // If a small deck (< 28 cards) was partially used by TeachingIntro, top up uniquely from the deck
    // so a >= 20-card deck still reaches full quiz length without duplicating items within the quiz.
    if chosen.len() < count {
        let mut fallback_pool: Vec<&ByorCorpusEntry> = corpus
            .iter()
            .filter(|e| card_map.contains_key(&e.card_id) && e.mora_count >= 2)
            .collect();
        sort_corpus_for_pitch_listening(&mut fallback_pool, card_map, listening_accuracy_percent);
        let mut chosen_ids: HashSet<i64> = chosen.iter().map(|e| e.card_id).collect();
        let remaining: Vec<&ByorCorpusEntry> = fallback_pool
            .into_iter()
            .filter(|e| !chosen_ids.contains(&e.card_id))
            .collect();
        for entry in interleave_four_pattern_buckets(&remaining, count - chosen.len()) {
            if chosen_ids.insert(entry.card_id) {
                chosen.push(entry);
            }
        }
    }

    chosen
        .into_iter()
        .filter_map(|entry| {
            let card = (*card_map.get(&entry.card_id)?).clone();
            used_card_ids.insert(card.card_id);
            let item_skill = perception_skill_for_entry(entry, perception_skill);
            let question = build_perception_question(&card, entry, item_skill);
            let word_utt = resolve_canonical_card_target(&card, PracticeTargetClip::Word)
                .ok()
                .flatten();
            let sentence_utt = resolve_canonical_card_target(&card, PracticeTargetClip::Sentence)
                .ok()
                .flatten();
            let phrase_slice =
                extract_word_particle_phrase(&card, word_utt.as_ref(), sentence_utt.as_ref());
            let use_sentence = question.is_particle_phrase
                && card
                    .sentence_audio
                    .as_deref()
                    .is_some_and(|s| !s.trim().is_empty());
            let target_clip = if use_sentence {
                PracticeTargetClip::Sentence
            } else {
                PracticeTargetClip::Word
            };
            let audio_slice_ms = if use_sentence {
                entry.phrase_slice_start_ms.zip(entry.phrase_slice_end_ms)
            } else {
                None
            };
            Some(LessonItem {
                card,
                target_clip,
                target_skill: item_skill,
                perception: Some(question),
                teaching: None,
                audio_slice_ms,
                phrase_slice,
            })
        })
        .collect()
}

fn select_exemplars_for_skill<'a>(
    skill: SkillKey,
    corpus: &[ByorCorpusEntry],
    card_map: &HashMap<i64, &'a AnkiCard>,
    used_card_ids: &HashSet<i64>,
    limit: usize,
    allow_fallback: bool,
) -> Vec<&'a AnkiCard> {
    let matching = filter_and_sort_corpus(corpus, card_map, used_card_ids, |entry| {
        entry_matches_skill(entry, skill)
    });
    let mut selected = Vec::with_capacity(limit);
    let mut seen = HashSet::new();

    for entry in matching {
        if selected.len() >= limit {
            break;
        }
        if seen.insert(entry.card_id)
            && let Some(&card) = card_map.get(&entry.card_id)
        {
            selected.push(card);
        }
    }

    if allow_fallback && selected.len() < limit {
        let fallback = filter_and_sort_corpus(corpus, card_map, used_card_ids, |_| true);
        for entry in fallback {
            if selected.len() >= limit {
                break;
            }
            if seen.insert(entry.card_id)
                && let Some(&card) = card_map.get(&entry.card_id)
            {
                selected.push(card);
            }
        }
    }

    selected
}

fn select_sentences_within_length<'a>(
    corpus: &[ByorCorpusEntry],
    card_map: &HashMap<i64, &'a AnkiCard>,
    used_card_ids: &HashSet<i64>,
    ceiling: usize,
    limit: usize,
) -> Vec<&'a AnkiCard> {
    let mut candidates: Vec<(&ByorCorpusEntry, &'a AnkiCard)> = corpus
        .iter()
        .filter(|e| !used_card_ids.contains(&e.card_id))
        .filter_map(|e| {
            let len = e.sentence_mora_count?;
            let &card = card_map.get(&e.card_id)?;
            if len <= ceiling.saturating_add(2) {
                Some((e, card))
            } else {
                None
            }
        })
        .collect();

    candidates.sort_by(|(a, _), (b, _)| {
        let a_over = a.sentence_mora_count.unwrap_or(0) > ceiling;
        let b_over = b.sentence_mora_count.unwrap_or(0) > ceiling;
        a_over
            .cmp(&b_over)
            .then_with(|| a.last_practiced_at_ms.cmp(&b.last_practiced_at_ms))
            .then_with(|| a.practice_count.cmp(&b.practice_count))
            .then_with(|| a.card_id.cmp(&b.card_id))
    });

    candidates
        .into_iter()
        .take(limit)
        .map(|(_, card)| card)
        .collect()
}

fn entry_matches_skill(entry: &ByorCorpusEntry, skill: SkillKey) -> bool {
    match skill {
        SkillKey::PerceptionAtamadaka | SkillKey::ProductionAtamadaka => {
            entry.pitch_pattern == PitchPatternKind::Atamadaka
        }
        SkillKey::PerceptionNakadaka | SkillKey::ProductionNakadaka => {
            entry.pitch_pattern == PitchPatternKind::Nakadaka
        }
        SkillKey::PerceptionFlatIsolated => {
            matches!(
                entry.pitch_pattern,
                PitchPatternKind::Heiban | PitchPatternKind::Odaka
            )
        }
        SkillKey::PerceptionHeibanVsOdakaParticle => {
            entry.has_particle_context
                && matches!(
                    entry.pitch_pattern,
                    PitchPatternKind::Heiban | PitchPatternKind::Odaka
                )
        }
        SkillKey::PerceptionDurationContrast => {
            entry.hazards.contains(&PronunciationHazard::Sokuon)
                || entry.hazards.contains(&PronunciationHazard::LongVowel)
        }
        SkillKey::ProductionHeiban => entry.pitch_pattern == PitchPatternKind::Heiban,
        SkillKey::ProductionHeavyInitialHeiban => {
            entry.pitch_pattern == PitchPatternKind::Heiban && entry.is_heavy_initial
        }
        SkillKey::ProductionOdaka => entry.pitch_pattern == PitchPatternKind::Odaka,
        SkillKey::RhythmHazard(hazard) => entry.hazards.contains(&hazard),
        SkillKey::RhythmDurationAccuracy | SkillKey::RhythmLoudnessVsPitchControl => {
            entry.mora_count >= 2
        }
    }
}

fn synthesize_pattern_mora_specs(
    morae: &[String],
    pattern: PitchPatternKind,
    is_particle_phrase: bool,
    particle_morae: &[String],
) -> Vec<(String, bool, bool)> {
    let extra_len = if is_particle_phrase {
        particle_morae.len().max(1)
    } else {
        0
    };
    let mut specs = Vec::with_capacity(morae.len() + extra_len);
    let len = morae.len();
    for (idx, kana) in morae.iter().enumerate() {
        let (is_high, drop_after) = match pattern {
            PitchPatternKind::Atamadaka => (idx == 0, idx == 0 && len > 1),
            PitchPatternKind::Nakadaka => {
                let drop_idx = if len >= 3 { len - 2 } else { 0 };
                (idx >= 1 && idx <= drop_idx, idx == drop_idx)
            }
            PitchPatternKind::Heiban | PitchPatternKind::MultiPhrase => (idx >= 1, false),
            PitchPatternKind::Odaka => (idx >= 1, is_particle_phrase && idx + 1 == len),
        };
        specs.push((kana.clone(), is_high, drop_after));
    }
    if is_particle_phrase {
        let particle_high = pattern == PitchPatternKind::Heiban;
        if particle_morae.is_empty() {
            specs.push(("が".to_string(), particle_high, false));
        } else {
            for p_kana in particle_morae {
                specs.push((p_kana.clone(), particle_high, false));
            }
        }
    }
    specs
}
