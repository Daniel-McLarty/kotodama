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
use crate::scoring::card_targets::resolve_canonical_card_target;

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
        select_contrasting_teaching_cards(focus_skill, corpus, &card_map, &used_card_ids, 3)
    };
    for card in &intro_cards {
        used_card_ids.insert(card.card_id);
    }
    let intro_items: Vec<LessonItem> = intro_cards
        .into_iter()
        .map(|card| {
            let teaching = entry_map
                .get(&card.card_id)
                .map(|entry| build_teaching_prompt(card, entry));
            LessonItem {
                card: card.clone(),
                target_clip: PracticeTargetClip::Word,
                target_skill: focus_skill,
                perception: None,
                teaching,
            }
        })
        .collect();

    let micro_lesson_id = focus_skill.micro_lesson_id();
    blocks.push(LessonBlock {
        kind: LessonBlockKind::TeachingIntro,
        title: format!("Lesson Guide · {}", focus_skill.label()),
        subtitle: "Listen to these recordings from your deck and notice the pitch shape before any grading."
            .to_string(),
        grading_state: LessonGradingState::UngradedTeaching,
        micro_lesson_id: Some(micro_lesson_id.to_string()),
        items: intro_items,
    });

    // 2. Contrasting Listening Practice Block
    let perception_skill = profile.weakest_perception_skill();
    let perception_items = build_perception_block_items(
        perception_skill,
        corpus,
        &card_map,
        &mut used_card_ids,
        5,
    );
    if !perception_items.is_empty() {
        let subtitle = if perception_unlocked {
            "Pick the pitch shape you hear (keys 1–4).".to_string()
        } else {
            format!(
                "Listening Stage: reach {:.0}% accuracy (or pass the Placement Check) to unlock speaking drills.",
                LearnerSkillProfile::PERCEPTION_UNLOCK_THRESHOLD
            )
        };
        blocks.push(LessonBlock {
            kind: LessonBlockKind::PerceptionDrill,
            title: "Listening Practice".to_string(),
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

    DailyLessonPlan {
        date,
        focus_skill,
        focus_label: focus_skill.label().to_string(),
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
            let intro_cards = select_contrasting_teaching_cards(
                focus_skill,
                corpus,
                &card_map,
                &used_card_ids,
                3,
            );
            for c in &intro_cards {
                used_card_ids.insert(c.card_id);
            }
            if !intro_cards.is_empty() {
                blocks.push(LessonBlock {
                    kind: LessonBlockKind::TeachingIntro,
                    title: "Lesson Guide · Pitch Listening".to_string(),
                    subtitle: "Hear each pitch shape before testing your ear.".to_string(),
                    grading_state: LessonGradingState::UngradedTeaching,
                    micro_lesson_id: Some("four-pitch-patterns".to_string()),
                    items: intro_cards
                        .into_iter()
                        .map(|card| LessonItem {
                            teaching: entry_map
                                .get(&card.card_id)
                                .map(|entry| build_teaching_prompt(card, entry)),
                            card: card.clone(),
                            target_clip: PracticeTargetClip::Word,
                            target_skill: focus_skill,
                            perception: None,
                        })
                        .collect(),
                });
            }

            let quiz_items = build_perception_block_items(
                focus_skill,
                corpus,
                &card_map,
                &mut used_card_ids,
                6,
            );
            if !quiz_items.is_empty() {
                blocks.push(LessonBlock {
                    kind: LessonBlockKind::PerceptionDrill,
                    title: "Listening Practice · Contrasting Patterns".to_string(),
                    subtitle: "Pick the pitch shape you hear (keys 1–4).".to_string(),
                    grading_state: LessonGradingState::Graded,
                    micro_lesson_id: None,
                    items: quiz_items,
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
                        .map(|card| LessonItem {
                            teaching: entry_map
                                .get(&card.card_id)
                                .map(|entry| build_teaching_prompt(card, entry)),
                            card: card.clone(),
                            target_clip: PracticeTargetClip::Word,
                            target_skill: rhythm_skill,
                            perception: None,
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
                        .map(|card| LessonItem {
                            teaching: entry_map
                                .get(&card.card_id)
                                .map(|entry| build_teaching_prompt(card, entry)),
                            card: card.clone(),
                            target_clip: PracticeTargetClip::Word,
                            target_skill: skill,
                            perception: None,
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

/// Builds a 4-question Placement Check covering contrasting pitch patterns and particle phrases
/// so experienced learners can unlock Word Pronunciation immediately.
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
        4,
    )
}

/// Builds Kotu-style multiple-choice pitch-shape options for a deck recording.
///
/// Isolated citation words collapse *Heiban* and *Odaka* into a single `"Flat (Heiban / Odaka)"`
/// choice, whereas particle phrases separate *Heiban* (`L→H→H`) from *Odaka* (`L→H→L`).
pub fn build_perception_question(
    card: &AnkiCard,
    entry: &ByorCorpusEntry,
    target_skill: SkillKey,
) -> PerceptionQuestion {
    let is_particle_phrase = entry.has_particle_context
        && matches!(
            entry.pitch_pattern,
            PitchPatternKind::Heiban | PitchPatternKind::Odaka
        );
    let morae = segment_kana_into_morae(&entry.canonical_kana);
    let correct = entry.pitch_pattern;

    let candidate_patterns: Vec<PitchPatternKind> = if is_particle_phrase {
        vec![
            PitchPatternKind::Atamadaka,
            PitchPatternKind::Nakadaka,
            PitchPatternKind::Heiban,
            PitchPatternKind::Odaka,
        ]
    } else {
        vec![
            PitchPatternKind::Atamadaka,
            PitchPatternKind::Nakadaka,
            PitchPatternKind::Heiban,
        ]
    };

    let options = candidate_patterns
        .into_iter()
        .enumerate()
        .map(|(index, pattern)| {
            let is_correct = if !is_particle_phrase
                && matches!(correct, PitchPatternKind::Heiban | PitchPatternKind::Odaka)
            {
                pattern == PitchPatternKind::Heiban
            } else {
                pattern == correct
            };
            let mora_specs = synthesize_pattern_mora_specs(&morae, pattern, is_particle_phrase);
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
    }
}

/// Builds a rich [`TeachingPromptInfo`] with pitch-shape cells, exact pattern label,
/// and a plain-English listening tip.
pub fn build_teaching_prompt(card: &AnkiCard, entry: &ByorCorpusEntry) -> TeachingPromptInfo {
    let resolved = resolve_canonical_card_target(card, PracticeTargetClip::Word)
        .ok()
        .flatten()
        .filter(|utt| !utt.morae.is_empty() && utt.accent_phrase_count <= 1);

    let (canonical_kana, pattern, mora_specs, drop_pos) = if let Some(utt) = resolved {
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
        let specs = synthesize_pattern_mora_specs(&morae, entry.pitch_pattern, false);
        let drop_pos = specs.iter().position(|(_, _, drop_after)| *drop_after);
        (
            entry.canonical_kana.clone(),
            entry.pitch_pattern,
            specs,
            drop_pos,
        )
    };

    let (pattern_label, listening_tip) = match pattern {
        PitchPatternKind::Heiban => (
            "Heiban · Rises on mora 2 and stays high".to_string(),
            "Listen for a low first beat, then a steady high tone all the way to the end."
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
            "Odaka · Drops onto a following particle".to_string(),
            "On its own it sounds flat like Heiban, but notice how the pitch drops onto the next particle."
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
    focus_skill: SkillKey,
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
    sort_corpus_preferring_3_to_4_morae(&mut available, card_map);

    let mut atamadaka = Vec::new();
    let mut nakadaka = Vec::new();
    let mut flat = Vec::new();
    for entry in &available {
        match entry.pitch_pattern {
            PitchPatternKind::Atamadaka => atamadaka.push(*entry),
            PitchPatternKind::Nakadaka => nakadaka.push(*entry),
            PitchPatternKind::Heiban | PitchPatternKind::Odaka | PitchPatternKind::MultiPhrase => {
                flat.push(*entry);
            }
        }
    }

    let mut buckets = match focus_skill {
        SkillKey::PerceptionNakadaka => vec![nakadaka, flat, atamadaka],
        SkillKey::PerceptionFlatIsolated | SkillKey::PerceptionHeibanVsOdakaParticle => {
            vec![flat, atamadaka, nakadaka]
        }
        _ => vec![atamadaka, nakadaka, flat],
    };

    let mut chosen = Vec::with_capacity(limit);
    let mut seen = HashSet::new();
    let mut round = 0;
    while chosen.len() < limit {
        let mut added_any = false;
        for bucket in &mut buckets {
            if chosen.len() >= limit {
                break;
            }
            if let Some(entry) = bucket.get(round).copied()
                && seen.insert(entry.card_id)
                && let Some(&card) = card_map.get(&entry.card_id)
            {
                chosen.push(card);
                added_any = true;
            }
        }
        if !added_any {
            break;
        }
        round += 1;
    }

    if chosen.len() < limit {
        for entry in available {
            if chosen.len() >= limit {
                break;
            }
            if seen.insert(entry.card_id)
                && let Some(&card) = card_map.get(&entry.card_id)
            {
                chosen.push(card);
            }
        }
    }

    chosen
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

fn interleave_contrasting_buckets<'a>(
    entries: &[&'a ByorCorpusEntry],
    perception_skill: SkillKey,
    count: usize,
) -> Vec<&'a ByorCorpusEntry> {
    if count == 0 || entries.is_empty() {
        return Vec::new();
    }
    let mut buckets: Vec<Vec<&ByorCorpusEntry>> =
        if perception_skill == SkillKey::PerceptionHeibanVsOdakaParticle {
            let mut heiban_particle = Vec::new();
            let mut odaka_particle = Vec::new();
            let mut atamadaka = Vec::new();
            let mut nakadaka = Vec::new();
            let mut flat_other = Vec::new();
            for &entry in entries {
                match entry.pitch_pattern {
                    PitchPatternKind::Heiban if entry.has_particle_context => {
                        heiban_particle.push(entry);
                    }
                    PitchPatternKind::Odaka if entry.has_particle_context => {
                        odaka_particle.push(entry);
                    }
                    PitchPatternKind::Atamadaka => atamadaka.push(entry),
                    PitchPatternKind::Nakadaka => nakadaka.push(entry),
                    PitchPatternKind::Heiban
                    | PitchPatternKind::Odaka
                    | PitchPatternKind::MultiPhrase => flat_other.push(entry),
                }
            }
            vec![
                heiban_particle,
                odaka_particle,
                atamadaka,
                nakadaka,
                flat_other,
            ]
        } else {
            let mut atamadaka = Vec::new();
            let mut nakadaka = Vec::new();
            let mut flat = Vec::new();
            for &entry in entries {
                match entry.pitch_pattern {
                    PitchPatternKind::Atamadaka => atamadaka.push(entry),
                    PitchPatternKind::Nakadaka => nakadaka.push(entry),
                    PitchPatternKind::Heiban
                    | PitchPatternKind::Odaka
                    | PitchPatternKind::MultiPhrase => flat.push(entry),
                }
            }
            match perception_skill {
                SkillKey::PerceptionNakadaka => vec![nakadaka, atamadaka, flat],
                SkillKey::PerceptionFlatIsolated => vec![flat, atamadaka, nakadaka],
                _ => vec![atamadaka, nakadaka, flat],
            }
        };

    let mut chosen: Vec<&ByorCorpusEntry> = Vec::with_capacity(count);
    let mut chosen_ids = HashSet::new();
    let mut round = 0;
    while chosen.len() < count {
        let mut added_any = false;
        for bucket in &mut buckets {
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
    chosen
}

fn build_perception_block_items(
    perception_skill: SkillKey,
    corpus: &[ByorCorpusEntry],
    card_map: &HashMap<i64, &AnkiCard>,
    used_card_ids: &mut HashSet<i64>,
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
    sort_corpus_preferring_3_to_4_morae(&mut available, card_map);

    // Strictly prefer 3-4 mora words before falling back to shorter/longer words.
    let ideal_len: Vec<&ByorCorpusEntry> = available
        .iter()
        .copied()
        .filter(|e| matches!(e.mora_count, 3 | 4))
        .collect();
    let mut chosen = interleave_contrasting_buckets(&ideal_len, perception_skill, count);
    if chosen.len() < count {
        let chosen_ids: HashSet<i64> = chosen.iter().map(|e| e.card_id).collect();
        let remaining: Vec<&ByorCorpusEntry> = available
            .iter()
            .copied()
            .filter(|e| !chosen_ids.contains(&e.card_id))
            .collect();
        let extra = interleave_contrasting_buckets(&remaining, perception_skill, count - chosen.len());
        chosen.extend(extra);
    }

    chosen
        .into_iter()
        .filter_map(|entry| {
            let card = (*card_map.get(&entry.card_id)?).clone();
            used_card_ids.insert(card.card_id);
            let item_skill = perception_skill_for_entry(entry, perception_skill);
            let question = build_perception_question(&card, entry, item_skill);
            let target_clip = if question.is_particle_phrase
                && card
                    .sentence_audio
                    .as_deref()
                    .is_some_and(|s| !s.trim().is_empty())
            {
                PracticeTargetClip::Sentence
            } else {
                PracticeTargetClip::Word
            };
            Some(LessonItem {
                card,
                target_clip,
                target_skill: item_skill,
                perception: Some(question),
                teaching: None,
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
) -> Vec<(String, bool, bool)> {
    let mut specs = Vec::with_capacity(morae.len() + usize::from(is_particle_phrase));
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
        specs.push(("が".to_string(), particle_high, false));
    }
    specs
}
