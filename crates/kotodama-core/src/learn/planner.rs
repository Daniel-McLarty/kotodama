// SPDX-License-Identifier: MPL-2.0

use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use kotodama_scoring::mora::segment_kana_into_morae;

use crate::models::{
    AnkiCard, ByorCorpusEntry, DailyLessonPlan, LearnerSkillProfile, LessonBlock,
    LessonBlockKind, LessonGradingState, LessonItem, PerceptionOption, PerceptionQuestion,
    PitchPatternKind, PracticeTargetClip, PronunciationHazard, SkillKey,
};

/// Generates a deterministic ~5–10 minute adaptive daily lesson from the learner's
/// [`LearnerSkillProfile`] and indexed BYOR [`ByorCorpusEntry`] corpus.
pub fn generate_daily_lesson(
    date: NaiveDate,
    profile: &LearnerSkillProfile,
    corpus: &[ByorCorpusEntry],
    cards: &[AnkiCard],
) -> DailyLessonPlan {
    let card_map: HashMap<i64, &AnkiCard> = cards.iter().map(|c| (c.card_id, c)).collect();
    let perception_unlocked = profile.is_production_unlocked();
    let focus_skill = if perception_unlocked {
        profile.weakest_production_skill()
    } else {
        profile.weakest_perception_skill()
    };

    let mut used_card_ids: HashSet<i64> = HashSet::new();
    let mut blocks = Vec::new();

    // 1. Teaching Intro Block (Ungraded)
    let intro_cards = select_exemplars_for_skill(
        focus_skill,
        corpus,
        &card_map,
        &used_card_ids,
        3,
        true,
    );
    for item in &intro_cards {
        used_card_ids.insert(item.card_id);
    }
    let intro_items: Vec<LessonItem> = intro_cards
        .into_iter()
        .map(|card| LessonItem {
            card: card.clone(),
            target_clip: PracticeTargetClip::Word,
            target_skill: focus_skill,
            perception: None,
        })
        .collect();

    let micro_lesson_id = focus_skill.micro_lesson_id();
    blocks.push(LessonBlock {
        kind: LessonBlockKind::TeachingIntro,
        title: format!("1. Teaching Intro · {}", focus_skill.label()),
        subtitle: "Listen to 2–3 native BYOR recordings and review the pattern guide before any grading."
            .to_string(),
        grading_state: LessonGradingState::UngradedTeaching,
        micro_lesson_id: Some(micro_lesson_id.to_string()),
        items: intro_items,
    });

    // 2. Gated Ear-First Perception Block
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
            "Ear check: identify the pitch shape (keys 1–4) from native audio.".to_string()
        } else {
            format!(
                "Ear-first gate: reach {:.0}% perception mastery (or take the Placement Check) to unlock Production.",
                LearnerSkillProfile::PERCEPTION_UNLOCK_THRESHOLD
            )
        };
        blocks.push(LessonBlock {
            kind: LessonBlockKind::PerceptionDrill,
            title: "2. Ear-First Perception Drill".to_string(),
            subtitle,
            grading_state: LessonGradingState::Graded,
            micro_lesson_id: None,
            items: perception_items,
        });
    }

    // 3. Ungraded Warmup + Blocked Production Drills (when unlocked)
    if perception_unlocked {
        let warmup_cards = select_exemplars_for_skill(
            focus_skill,
            corpus,
            &card_map,
            &used_card_ids,
            1,
            true,
        );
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
                })
                .collect();
            blocks.push(LessonBlock {
                kind: LessonBlockKind::UngradedWarmup,
                title: "3. Calibration Warmup".to_string(),
                subtitle: "Ungraded take to dial in your mic level and pitch range before scoring."
                    .to_string(),
                grading_state: LessonGradingState::UngradedWarmup,
                micro_lesson_id: None,
                items: warmup_items,
            });
        }

        let blocked_cards = select_exemplars_for_skill(
            focus_skill,
            corpus,
            &card_map,
            &used_card_ids,
            6,
            true,
        );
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
                })
                .collect();
            blocks.push(LessonBlock {
                kind: LessonBlockKind::BlockedProduction,
                title: format!("4. Blocked Production · {}", focus_skill.label()),
                subtitle: "Varied BYOR words sharing today's target pattern or rhythm hazard."
                    .to_string(),
                grading_state: LessonGradingState::Graded,
                micro_lesson_id: None,
                items: blocked_items,
            });
        }

        // 4. Ceiling-Bounded Sentence Shadowing
        let sentence_cards = select_ceiling_bounded_sentences(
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
                })
                .collect();
            blocks.push(LessonBlock {
                kind: LessonBlockKind::SentenceShadowing,
                title: format!(
                    "5. Sentence Shadowing (<= {} morae)",
                    profile.sentence_length_ceiling
                ),
                subtitle: "Sentences bounded by your current Sentence Length Ceiling."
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

/// Builds a 4-question Placement / Test-Out perception check covering isolated words
/// and particle phrases so experienced learners can unlock Production immediately.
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

/// Builds Kotu-style multiple-choice pitch-shape options for a BYOR item.
///
/// Isolated citation words collapse *Heiban* and *Odaka* into a single `"Flat (Heiban / Odaka)"`
/// choice, whereas particle phrases separate *Heiban* (`L→H→H`) from *Odaka* (`L→H→L`).
pub fn build_perception_question(
    card: &AnkiCard,
    entry: &ByorCorpusEntry,
    target_skill: SkillKey,
) -> PerceptionQuestion {
    let is_particle_phrase =
        entry.has_particle_context && matches!(entry.pitch_pattern, PitchPatternKind::Heiban | PitchPatternKind::Odaka);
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

fn build_perception_block_items(
    perception_skill: SkillKey,
    corpus: &[ByorCorpusEntry],
    card_map: &HashMap<i64, &AnkiCard>,
    used_card_ids: &mut HashSet<i64>,
    count: usize,
) -> Vec<LessonItem> {
    let matching_entries: Vec<&ByorCorpusEntry> = corpus
        .iter()
        .filter(|e| !used_card_ids.contains(&e.card_id) && card_map.contains_key(&e.card_id))
        .filter(|e| e.mora_count >= 2)
        .filter(|e| match perception_skill {
            SkillKey::PerceptionAtamadaka => e.pitch_pattern == PitchPatternKind::Atamadaka,
            SkillKey::PerceptionNakadaka => e.pitch_pattern == PitchPatternKind::Nakadaka,
            SkillKey::PerceptionFlatIsolated => {
                matches!(e.pitch_pattern, PitchPatternKind::Heiban | PitchPatternKind::Odaka)
            }
            SkillKey::PerceptionHeibanVsOdakaParticle => {
                e.has_particle_context
                    && matches!(e.pitch_pattern, PitchPatternKind::Heiban | PitchPatternKind::Odaka)
            }
            SkillKey::PerceptionDurationContrast => {
                e.hazards.contains(&PronunciationHazard::Sokuon)
                    || e.hazards.contains(&PronunciationHazard::LongVowel)
            }
            _ => true,
        })
        .collect();

    let mut chosen: Vec<&ByorCorpusEntry> = matching_entries.into_iter().take(count).collect();
    if chosen.len() < count {
        for entry in corpus {
            if chosen.len() >= count {
                break;
            }
            if !used_card_ids.contains(&entry.card_id)
                && card_map.contains_key(&entry.card_id)
                && entry.mora_count >= 2
                && !chosen.iter().any(|c| c.card_id == entry.card_id)
            {
                chosen.push(entry);
            }
        }
    }

    chosen
        .into_iter()
        .filter_map(|entry| {
            let card = (*card_map.get(&entry.card_id)?).clone();
            used_card_ids.insert(card.card_id);
            let question = build_perception_question(&card, entry, perception_skill);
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
                target_skill: perception_skill,
                perception: Some(question),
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
    let mut selected = Vec::with_capacity(limit);
    let mut seen = HashSet::new();

    for entry in corpus {
        if selected.len() >= limit {
            break;
        }
        if used_card_ids.contains(&entry.card_id) || seen.contains(&entry.card_id) {
            continue;
        }
        let Some(&card) = card_map.get(&entry.card_id) else {
            continue;
        };
        if entry_matches_skill(entry, skill) {
            seen.insert(entry.card_id);
            selected.push(card);
        }
    }

    if allow_fallback && selected.len() < limit {
        for entry in corpus {
            if selected.len() >= limit {
                break;
            }
            if used_card_ids.contains(&entry.card_id) || seen.contains(&entry.card_id) {
                continue;
            }
            if let Some(&card) = card_map.get(&entry.card_id) {
                seen.insert(entry.card_id);
                selected.push(card);
            }
        }
    }

    selected
}

fn select_ceiling_bounded_sentences<'a>(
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

    // Prefer sentences at or just below the ceiling while preserving HVPT variety ordering.
    candidates.sort_by(|(a, _), (b, _)| {
        let a_over = a.sentence_mora_count.unwrap_or(0) > ceiling;
        let b_over = b.sentence_mora_count.unwrap_or(0) > ceiling;
        a_over
            .cmp(&b_over)
            .then_with(|| a.last_practiced_at_ms.cmp(&b.last_practiced_at_ms))
            .then_with(|| a.practice_count.cmp(&b.practice_count))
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
            matches!(entry.pitch_pattern, PitchPatternKind::Heiban | PitchPatternKind::Odaka)
        }
        SkillKey::PerceptionHeibanVsOdakaParticle => {
            entry.has_particle_context
                && matches!(entry.pitch_pattern, PitchPatternKind::Heiban | PitchPatternKind::Odaka)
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
