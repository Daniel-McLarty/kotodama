// SPDX-License-Identifier: MPL-2.0

//! Built-in Japanese phonetics micro-lessons, interactive kana/mora reference table,
//! and Anki deck audio example matching.

mod examples;
mod lessons;
mod mora_chart;
mod planner;

pub use examples::{find_deck_examples_for_lesson, find_deck_examples_for_mora};
pub use lessons::{MICRO_LESSONS, all_micro_lessons, find_micro_lesson};
pub use mora_chart::{
    MORA_CHART, all_mora_entries, find_mora_entry, mora_entries_by_category,
};
pub use planner::{
    build_perception_question, build_teaching_prompt, generate_daily_lesson,
    generate_focused_practice_lesson, generate_placement_check,
};

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use crate::models::{AnkiCard, AudioQualityIssue, MoraChartCategory};

    use super::*;

    fn sample_card(card_id: i64, word: &str, kana: &str, audio: &str) -> AnkiCard {
        AnkiCard {
            card_id,
            note_id: card_id,
            deck_name: "Core 2k".to_string(),
            word: word.to_string(),
            kana: kana.to_string(),
            sentence: None,
            sentence_kana: None,
            word_audio: audio.to_string(),
            word_audio_sha256: None,
            sentence_audio: None,
            sentence_audio_sha256: None,
            anki_queue: AnkiCard::LEARNED_QUEUE,
            audio_issues: Vec::new(),
            last_pitch_error_percent: None,
            phonetic_profile: None,
        }
    }

    #[test]
    fn micro_lessons_cover_all_six_curriculum_guides() {
        let lessons = all_micro_lessons();
        assert_eq!(lessons.len(), 6);
        for (idx, lesson) in lessons.iter().enumerate() {
            assert_eq!(lesson.number as usize, idx + 1);
            assert!(!lesson.title.is_empty());
            assert!(!lesson.sections.is_empty());
            assert!(!lesson.example_patterns.is_empty());
            for section in lesson.sections {
                assert!(!section.heading.is_empty());
                assert!(!section.body.is_empty());
                assert!(!section.diagrams.is_empty());
                for diagram in section.diagrams {
                    assert!(!diagram.morae.is_empty());
                }
            }
        }
        assert!(find_micro_lesson("vowel-devoicing").is_some());
    }

    #[test]
    fn mora_chart_contains_complete_gojuon_dakuten_yoon_and_special_morae() {
        assert_eq!(
            mora_entries_by_category(MoraChartCategory::Gojuon).len(),
            45
        );
        assert_eq!(
            mora_entries_by_category(MoraChartCategory::DakutenHandakuten).len(),
            25
        );
        assert_eq!(mora_entries_by_category(MoraChartCategory::Yoon).len(), 33);
        assert_eq!(
            mora_entries_by_category(MoraChartCategory::SpecialMorae).len(),
            3
        );
        assert_eq!(all_mora_entries().len(), 106);

        let unique_kana: HashSet<&str> = all_mora_entries().iter().map(|e| e.kana).collect();
        assert_eq!(unique_kana.len(), 106);

        for entry in all_mora_entries() {
            assert!(!entry.ipa.is_empty());
            assert!(!entry.articulation.is_empty());
            assert!(!entry.english_trap.is_empty());
            assert!(!entry.allophones_and_variations.is_empty());
        }

        let fu = find_mora_entry("ふ").expect("ふ entry exists");
        assert!(fu.ipa.contains("ɸɯ"));
        let ra = find_mora_entry("ら").expect("ら entry exists");
        assert!(ra.ipa.contains('ɾ'));
        let ga = find_mora_entry("が").expect("が entry exists");
        assert!(ga.ipa.contains('ŋ'));
    }

    #[test]
    fn deck_example_matcher_matches_mora_and_prioritizes_clean_audio() {
        let mut flagged = sample_card(1, "布団", "ふとん", "futon_bad.mp3");
        flagged
            .audio_issues
            .push(AudioQualityIssue::ClippedAudio { peak_ratio: 1.0 });
        let clean_short = sample_card(2, "冬", "ふゆ", "fuyu.mp3");
        let clean_kata = sample_card(3, "フルーツ", "フルーツ", "fruits.mp3");

        let cards = vec![flagged, clean_kata, clean_short];
        let matches = find_deck_examples_for_mora(&cards, "ふ", 5);
        assert_eq!(matches.len(), 3);
        assert_eq!(matches[0].card_id, 2);
        assert_eq!(matches[1].card_id, 3);
        assert_eq!(matches[2].card_id, 1);

        let long_matches = find_deck_examples_for_mora(&cards, "ー", 5);
        assert_eq!(long_matches.len(), 1);
        assert_eq!(long_matches[0].card_id, 3);
    }

    #[test]
    fn deck_example_matcher_matches_lesson_patterns() {
        let cards = vec![
            sample_card(10, "好き", "すき", "suki.mp3"),
            sample_card(11, "靴", "くつ", "kutsu.mp3"),
            sample_card(12, "桜", "さくら", "sakura.mp3"),
        ];
        let devoicing = find_micro_lesson("vowel-devoicing").expect("lesson 4 exists");
        let matches = find_deck_examples_for_lesson(&cards, devoicing, 4);
        let matched_ids: Vec<i64> = matches.iter().map(|m| m.card_id).collect();
        assert_eq!(matched_ids, vec![10, 11]);
    }

    #[test]
    fn perception_distractors_collapse_flat_on_isolated_words_and_separate_with_particles() {
        use crate::models::{ByorCorpusEntry, PitchPatternKind, SkillKey};

        let card_isolated = sample_card(1, "桜", "さくら", "sakura.mp3");
        let entry_isolated = ByorCorpusEntry {
            deck_name: "Core 2k".to_string(),
            card_id: 1,
            word: "桜".to_string(),
            canonical_kana: "さくら".to_string(),
            pitch_pattern: PitchPatternKind::Odaka,
            mora_count: 3,
            has_particle_context: false,
            is_heavy_initial: false,
            sentence_mora_count: None,
            hazards: Vec::new(),
            last_practiced_at_ms: 0,
            practice_count: 0,
        };
        let q_isolated =
            build_perception_question(&card_isolated, &entry_isolated, SkillKey::PerceptionFlatIsolated);
        assert!(!q_isolated.is_particle_phrase);
        assert_eq!(q_isolated.options.len(), 3);
        let flat_opt = q_isolated
            .options
            .iter()
            .find(|o| o.label.contains("Flat (Heiban / Odaka)"))
            .expect("isolated word collapses Heiban and Odaka into Flat");
        assert!(flat_opt.is_correct);

        let mut card_particle = sample_card(2, "橋", "はし", "hashi.mp3");
        card_particle.sentence_audio = Some("hashi_ga.mp3".to_string());
        let entry_particle = ByorCorpusEntry {
            deck_name: "Core 2k".to_string(),
            card_id: 2,
            word: "橋".to_string(),
            canonical_kana: "はし".to_string(),
            pitch_pattern: PitchPatternKind::Odaka,
            mora_count: 2,
            has_particle_context: true,
            is_heavy_initial: false,
            sentence_mora_count: Some(5),
            hazards: Vec::new(),
            last_practiced_at_ms: 0,
            practice_count: 0,
        };
        let q_particle = build_perception_question(
            &card_particle,
            &entry_particle,
            SkillKey::PerceptionHeibanVsOdakaParticle,
        );
        assert!(q_particle.is_particle_phrase);
        assert_eq!(q_particle.options.len(), 4);
        assert!(
            q_particle
                .options
                .iter()
                .any(|o| o.label.contains("Heiban") && !o.is_correct)
        );
        assert!(
            q_particle
                .options
                .iter()
                .any(|o| o.label.contains("Odaka") && o.is_correct)
        );
    }

    #[test]
    fn daily_lesson_gates_production_until_perception_threshold_or_placement_test_out() {
        use crate::models::{
            ByorCorpusEntry, LearnerSkillProfile, LessonBlockKind, LessonGradingState,
            PitchPatternKind, SkillKey,
        };
        use chrono::NaiveDate;

        let today = NaiveDate::from_ymd_opt(2026, 12, 9).expect("valid date");
        let mut cards = Vec::new();
        let mut corpus = Vec::new();
        for id in 1..=16 {
            let mut card = sample_card(id, "桜", "さくら", &format!("w{id}.mp3"));
            card.sentence = Some("桜が咲く".to_string());
            card.sentence_kana = Some("さくらがさく".to_string());
            card.sentence_audio = Some(format!("s{id}.mp3"));
            cards.push(card);
            corpus.push(ByorCorpusEntry {
                deck_name: "Core 2k".to_string(),
                card_id: id,
                word: "桜".to_string(),
                canonical_kana: "さくら".to_string(),
                pitch_pattern: if id % 2 == 0 {
                    PitchPatternKind::Atamadaka
                } else {
                    PitchPatternKind::Heiban
                },
                mora_count: 3,
                has_particle_context: true,
                is_heavy_initial: false,
                sentence_mora_count: Some(6),
                hazards: Vec::new(),
                last_practiced_at_ms: 0,
                practice_count: 0,
            });
        }

        let mut profile = LearnerSkillProfile::new();
        let gated_lesson = generate_daily_lesson(today, &profile, &corpus, &cards);
        assert!(!gated_lesson.perception_unlocked);
        assert_eq!(gated_lesson.blocks[0].kind, LessonBlockKind::TeachingIntro);
        assert_eq!(
            gated_lesson.blocks[0].grading_state,
            LessonGradingState::UngradedTeaching
        );
        assert!(
            !gated_lesson
                .blocks
                .iter()
                .any(|b| b.kind == LessonBlockKind::BlockedProduction)
        );

        // Unlock via >= 85% perception mastery.
        for skill in SkillKey::PERCEPTION_SKILLS {
            profile.record_skill_attempt(skill, 90.0, true, 100);
        }
        let unlocked_lesson = generate_daily_lesson(today, &profile, &corpus, &cards);
        assert!(unlocked_lesson.perception_unlocked);
        assert!(
            unlocked_lesson
                .blocks
                .iter()
                .any(|b| b.kind == LessonBlockKind::UngradedWarmup
                    && b.grading_state == LessonGradingState::UngradedWarmup)
        );
        assert!(
            unlocked_lesson
                .blocks
                .iter()
                .any(|b| b.kind == LessonBlockKind::BlockedProduction
                    && b.grading_state == LessonGradingState::Graded)
        );
        assert!(
            unlocked_lesson
                .blocks
                .iter()
                .any(|b| b.kind == LessonBlockKind::SentenceShadowing)
        );
    }

    #[test]
    fn sentence_length_ceiling_scales_up_and_down_with_rolling_accuracy() {
        use crate::models::LearnerSkillProfile;

        let mut profile = LearnerSkillProfile::new();
        assert_eq!(profile.sentence_length_ceiling, 8);

        for t in 1..=3 {
            profile.record_sentence_score(90.0, t);
        }
        assert_eq!(profile.sentence_length_ceiling, 10);

        for t in 4..=6 {
            profile.record_sentence_score(50.0, t);
        }
        assert_eq!(profile.sentence_length_ceiling, 8);
    }

    #[test]
    fn teaching_steps_include_pattern_pitch_shape_tip_and_prefer_3_to_4_mora_words() {
        use crate::models::{
            ByorCorpusEntry, LearnerSkillProfile, LessonBlockKind, PitchPatternKind,
        };
        use chrono::NaiveDate;

        let today = NaiveDate::from_ymd_opt(2026, 12, 9).expect("valid date");
        let cards = vec![
            sample_card(1, "橋", "はし", "hashi.mp3"),
            sample_card(2, "桜", "さくら", "sakura.mp3"),
            sample_card(3, "心", "こころ", "kokoro.mp3"),
            sample_card(4, "命", "いのち", "inochi.mp3"),
        ];
        let corpus = vec![
            ByorCorpusEntry {
                deck_name: "Core 2k".to_string(),
                card_id: 1,
                word: "橋".to_string(),
                canonical_kana: "はし".to_string(),
                pitch_pattern: PitchPatternKind::Odaka,
                mora_count: 2,
                has_particle_context: false,
                is_heavy_initial: false,
                sentence_mora_count: None,
                hazards: Vec::new(),
                last_practiced_at_ms: 0,
                practice_count: 0,
            },
            ByorCorpusEntry {
                deck_name: "Core 2k".to_string(),
                card_id: 2,
                word: "桜".to_string(),
                canonical_kana: "さくら".to_string(),
                pitch_pattern: PitchPatternKind::Heiban,
                mora_count: 3,
                has_particle_context: false,
                is_heavy_initial: false,
                sentence_mora_count: None,
                hazards: Vec::new(),
                last_practiced_at_ms: 0,
                practice_count: 0,
            },
            ByorCorpusEntry {
                deck_name: "Core 2k".to_string(),
                card_id: 3,
                word: "心".to_string(),
                canonical_kana: "こころ".to_string(),
                pitch_pattern: PitchPatternKind::Nakadaka,
                mora_count: 3,
                has_particle_context: false,
                is_heavy_initial: false,
                sentence_mora_count: None,
                hazards: Vec::new(),
                last_practiced_at_ms: 0,
                practice_count: 0,
            },
            ByorCorpusEntry {
                deck_name: "Core 2k".to_string(),
                card_id: 4,
                word: "命".to_string(),
                canonical_kana: "いのち".to_string(),
                pitch_pattern: PitchPatternKind::Atamadaka,
                mora_count: 3,
                has_particle_context: false,
                is_heavy_initial: false,
                sentence_mora_count: None,
                hazards: Vec::new(),
                last_practiced_at_ms: 0,
                practice_count: 0,
            },
        ];

        let profile = LearnerSkillProfile::new();
        let plan = generate_daily_lesson(today, &profile, &corpus, &cards);
        let teaching_block = plan
            .blocks
            .iter()
            .find(|b| b.kind == LessonBlockKind::TeachingIntro)
            .expect("teaching block exists");

        assert_eq!(teaching_block.items.len(), 3);
        // Should prefer the three 3-mora cards (2, 3, 4) over the 2-mora card (1).
        let ids: HashSet<i64> = teaching_block.items.iter().map(|i| i.card.card_id).collect();
        assert!(!ids.contains(&1));
        for item in &teaching_block.items {
            let info = item
                .teaching
                .as_ref()
                .expect("teaching item must include TeachingPromptInfo");
            assert!(!info.pattern_label.is_empty());
            assert!(!info.listening_tip.is_empty());
            assert!(!info.mora_specs.is_empty());
        }
    }

    #[test]
    fn listening_quiz_blocks_mix_contrasting_patterns_and_prefer_3_to_4_mora_words() {
        use crate::models::{
            ByorCorpusEntry, LearnerSkillProfile, LessonBlockKind, PitchPatternKind,
        };
        use chrono::NaiveDate;

        let today = NaiveDate::from_ymd_opt(2026, 12, 9).expect("valid date");
        let mut cards = Vec::new();
        let mut corpus = Vec::new();
        let patterns = [
            ("命", "いのち", PitchPatternKind::Atamadaka, 3),
            ("心", "こころ", PitchPatternKind::Nakadaka, 3),
            ("桜", "さくら", PitchPatternKind::Heiban, 3),
            ("天気", "てんき", PitchPatternKind::Atamadaka, 3),
            ("卵", "たまご", PitchPatternKind::Nakadaka, 3),
            ("友達", "ともだち", PitchPatternKind::Heiban, 4),
            ("動物", "どうぶつ", PitchPatternKind::Heiban, 4),
            ("先生", "せんせい", PitchPatternKind::Nakadaka, 4),
            ("毎日", "まいにち", PitchPatternKind::Atamadaka, 4),
            ("猫", "ねこ", PitchPatternKind::Atamadaka, 2),
            ("犬", "いぬ", PitchPatternKind::Nakadaka, 2),
        ];
        for (idx, (word, kana, pattern, morae)) in patterns.into_iter().enumerate() {
            let id = (idx + 1) as i64;
            cards.push(sample_card(id, word, kana, &format!("{id}.mp3")));
            corpus.push(ByorCorpusEntry {
                deck_name: "Core 2k".to_string(),
                card_id: id,
                word: word.to_string(),
                canonical_kana: kana.to_string(),
                pitch_pattern: pattern,
                mora_count: morae,
                has_particle_context: false,
                is_heavy_initial: false,
                sentence_mora_count: None,
                hazards: Vec::new(),
                last_practiced_at_ms: 0,
                practice_count: 0,
            });
        }

        let profile = LearnerSkillProfile::new();
        let plan = generate_daily_lesson(today, &profile, &corpus, &cards);
        let quiz_block = plan
            .blocks
            .iter()
            .find(|b| b.kind == LessonBlockKind::PerceptionDrill)
            .expect("listening quiz block exists");

        let mut seen_patterns = HashSet::new();
        for item in &quiz_block.items {
            let q = item
                .perception
                .as_ref()
                .expect("listening quiz item has PerceptionQuestion");
            seen_patterns.insert(q.correct_pattern);
            assert!(
                item.card.card_id <= 9,
                "expected 3-4 mora cards to be preferred before 2-mora cards"
            );
        }
        assert!(
            seen_patterns.len() >= 2,
            "listening quiz must contrast multiple pitch patterns, got {seen_patterns:?}"
        );
    }

    #[test]
    fn focused_practice_generates_blocks_for_all_four_drill_kinds() {
        use crate::models::{
            ByorCorpusEntry, FocusedPracticeKind, LearnerSkillProfile, LessonBlockKind,
            PitchPatternKind, PronunciationHazard,
        };
        use chrono::NaiveDate;

        let today = NaiveDate::from_ymd_opt(2026, 12, 9).expect("valid date");
        let mut cards = Vec::new();
        let mut corpus = Vec::new();
        for id in 1..=10 {
            let mut card = sample_card(id, "学校", "がっこう", &format!("w{id}.mp3"));
            card.sentence = Some("学校に行く".to_string());
            card.sentence_kana = Some("がっこうにいく".to_string());
            card.sentence_audio = Some(format!("s{id}.mp3"));
            cards.push(card);
            corpus.push(ByorCorpusEntry {
                deck_name: "Core 2k".to_string(),
                card_id: id,
                word: "学校".to_string(),
                canonical_kana: "がっこう".to_string(),
                pitch_pattern: match id % 3 {
                    0 => PitchPatternKind::Atamadaka,
                    1 => PitchPatternKind::Nakadaka,
                    _ => PitchPatternKind::Heiban,
                },
                mora_count: 4,
                has_particle_context: false,
                is_heavy_initial: false,
                sentence_mora_count: Some(7),
                hazards: vec![PronunciationHazard::Sokuon, PronunciationHazard::LongVowel],
                last_practiced_at_ms: 0,
                practice_count: 0,
            });
        }

        let profile = LearnerSkillProfile::new();
        for kind in FocusedPracticeKind::ALL {
            let plan = generate_focused_practice_lesson(
                today,
                kind,
                &profile,
                &corpus,
                &cards,
                &["つ".to_string()],
            );
            assert!(!plan.blocks.is_empty(), "focused plan {kind:?} should have blocks");
            if kind == FocusedPracticeKind::PitchListening {
                assert!(
                    plan.blocks
                        .iter()
                        .any(|b| b.kind == LessonBlockKind::PerceptionDrill)
                );
            }
        }
    }

    #[test]
    fn learning_stage_progression_and_singular_plural_labels() {
        use crate::models::{
            DailyGoal, DailyStreak, LearnerSkillProfile, LearningStage, SkillKey,
        };

        let mut profile = LearnerSkillProfile::new();
        assert_eq!(profile.current_learning_stage(), LearningStage::PitchListening);

        for skill in SkillKey::PERCEPTION_SKILLS {
            profile.record_skill_attempt(skill, 90.0, true, 100);
        }
        assert_eq!(
            profile.current_learning_stage(),
            LearningStage::WordPronunciation
        );

        for skill in SkillKey::PITCH_PRODUCTION_SKILLS {
            profile.record_skill_attempt(skill, 85.0, true, 200);
        }
        assert_eq!(
            profile.current_learning_stage(),
            LearningStage::SentenceShadowing
        );

        let one_lesson = DailyStreak {
            daily_goal: DailyGoal::Lessons(1),
            lessons_completed_today: 1,
            ..DailyStreak::default()
        };
        assert_eq!(one_lesson.goal_progress_label(), "1 / 1 lesson");
        assert_eq!(DailyGoal::Lessons(1).label(), "1 lesson / day");
        assert_eq!(DailyGoal::Lessons(2).label(), "2 lessons / day");
    }
}
