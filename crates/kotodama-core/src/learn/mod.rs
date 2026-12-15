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
    DEFAULT_PITCH_LISTENING_QUIZ_LEN, PITCH_TEACHING_INTRO_LEN, build_perception_question,
    build_teaching_prompt, generate_daily_lesson, generate_focused_practice_lesson,
    generate_placement_check, target_pitch_contrast_for_accuracy,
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
    fn perception_questions_always_present_all_four_patterns_and_highlight_particle_phrase() {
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
            ..ByorCorpusEntry::default()
        };
        let q_isolated = build_perception_question(
            &card_isolated,
            &entry_isolated,
            SkillKey::PerceptionFlatIsolated,
        );
        assert_eq!(q_isolated.options.len(), 4);
        assert!(q_isolated.options.iter().any(|o| o.label.contains("Heiban")));
        assert!(q_isolated.options.iter().any(|o| o.label.contains("Atamadaka")));
        assert!(q_isolated.options.iter().any(|o| o.label.contains("Nakadaka")));
        assert!(
            q_isolated
                .options
                .iter()
                .any(|o| o.label.contains("Odaka") && o.is_correct)
        );
        assert_eq!(q_isolated.options.iter().filter(|o| o.is_correct).count(), 1);

        let mut card_particle = sample_card(2, "橋", "はし", "hashi.mp3");
        card_particle.sentence = Some("橋が長い。".to_string());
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
            sentence_mora_count: Some(6),
            hazards: Vec::new(),
            particle_surface: Some("が".to_string()),
            ..ByorCorpusEntry::default()
        };
        let q_particle = build_perception_question(
            &card_particle,
            &entry_particle,
            SkillKey::PerceptionHeibanVsOdakaParticle,
        );
        assert!(q_particle.is_particle_phrase);
        assert_eq!(q_particle.options.len(), 4);
        assert_eq!(q_particle.highlighted_phrase.as_deref(), Some("橋が"));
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
    fn daily_lesson_gates_production_until_100_passed_at_85_percent_or_placement_test_out() {
        use crate::models::{
            ByorCorpusEntry, LearnerSkillProfile, LessonBlockKind, LessonGradingState,
            PitchPatternKind, SkillKey,
        };
        use chrono::NaiveDate;

        let today = NaiveDate::from_ymd_opt(2026, 12, 9).expect("valid date");
        let mut cards = Vec::new();
        let mut corpus = Vec::new();
        for id in 1..=28 {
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
                pitch_pattern: match id % 4 {
                    0 => PitchPatternKind::Heiban,
                    1 => PitchPatternKind::Atamadaka,
                    2 => PitchPatternKind::Nakadaka,
                    _ => PitchPatternKind::Odaka,
                },
                mora_count: 3,
                has_particle_context: true,
                is_heavy_initial: false,
                sentence_mora_count: Some(6),
                hazards: Vec::new(),
                particle_surface: Some("が".to_string()),
                ..ByorCorpusEntry::default()
            });
        }

        // Fresh profile is gated and gets 20-item Listening quiz named "Pitch Pattern Listening".
        let profile = LearnerSkillProfile::new();
        let gated_lesson = generate_daily_lesson(today, &profile, &corpus, &cards);
        assert!(!gated_lesson.perception_unlocked);
        assert_eq!(gated_lesson.focus_label, "Pitch Pattern Listening");
        assert_eq!(gated_lesson.blocks[0].kind, LessonBlockKind::TeachingIntro);
        assert_eq!(gated_lesson.blocks[0].items.len(), PITCH_TEACHING_INTRO_LEN);
        assert_eq!(
            gated_lesson.blocks[1].items.len(),
            DEFAULT_PITCH_LISTENING_QUIZ_LEN
        );
        assert_eq!(
            gated_lesson.blocks[1].title,
            "Pitch Pattern Listening"
        );
        assert!(
            !gated_lesson
                .blocks
                .iter()
                .any(|b| b.kind == LessonBlockKind::BlockedProduction)
        );

        // 99 passed / 99 attempts (100% accuracy, under 100 passed items) still gated.
        let mut almost_count = LearnerSkillProfile::new();
        for t in 1..=99 {
            almost_count.record_skill_attempt(SkillKey::PerceptionAtamadaka, 100.0, true, t);
        }
        assert!(!almost_count.is_production_unlocked());

        // 100 passed / 120 attempts (~83.3% accuracy) still gated.
        let mut low_acc = LearnerSkillProfile::new();
        for t in 1..=100 {
            low_acc.record_skill_attempt(SkillKey::PerceptionAtamadaka, 100.0, true, t);
        }
        for t in 101..=120 {
            low_acc.record_skill_attempt(SkillKey::PerceptionAtamadaka, 0.0, false, t);
        }
        assert!(!low_acc.is_production_unlocked());

        // 102 passed / 120 attempts (85.0% accuracy across 6 days of 20 items) unlocks!
        let mut unlocked_profile = LearnerSkillProfile::new();
        for t in 1..=102 {
            unlocked_profile.record_skill_attempt(SkillKey::PerceptionAtamadaka, 100.0, true, t);
        }
        for t in 103..=120 {
            unlocked_profile.record_skill_attempt(SkillKey::PerceptionAtamadaka, 0.0, false, t);
        }
        assert!(unlocked_profile.is_production_unlocked());

        // Also 100 passed / 100 attempts (5 days at 100%) unlocks!
        let mut five_days_perfect = LearnerSkillProfile::new();
        for t in 1..=100 {
            five_days_perfect.record_skill_attempt(SkillKey::PerceptionAtamadaka, 100.0, true, t);
        }
        assert!(five_days_perfect.is_production_unlocked());

        let unlocked_lesson = generate_daily_lesson(today, &unlocked_profile, &corpus, &cards);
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
    fn teaching_intro_loops_two_each_of_all_four_patterns_with_particle_phrases() {
        use crate::models::{
            ByorCorpusEntry, LearnerSkillProfile, LessonBlockKind, PitchPatternKind,
            PracticeTargetClip,
        };
        use chrono::NaiveDate;

        let today = NaiveDate::from_ymd_opt(2026, 12, 9).expect("valid date");
        let entries_spec = [
            (1, "橋", "はし", "橋が壊れた。", 2),
            (2, "車", "くるま", "車が速い。", 3),
            (3, "魚", "さかな", "魚が泳ぐ。", 3),
            (4, "命", "いのち", "命が大切だ。", 3),
            (5, "天気", "てんき", "天気がいい。", 3),
            (6, "心", "こころ", "心が温かい。", 3),
            (7, "卵", "たまご", "卵を買った。", 3),
            (8, "男", "おとこ", "男が走った。", 3),
            (9, "女", "おんな", "女が笑った。", 3),
        ];

        let mut cards = Vec::new();
        let mut corpus = Vec::new();
        for (id, word, kana, sentence, morae) in entries_spec {
            let mut card = sample_card(id, word, kana, &format!("{id}.mp3"));
            card.sentence = Some(sentence.to_string());
            card.sentence_audio = Some(format!("s{id}.mp3"));
            let word_utt = crate::scoring::card_targets::resolve_canonical_card_target(
                &card,
                PracticeTargetClip::Word,
            )
            .ok()
            .flatten();
            let sent_utt = crate::scoring::card_targets::resolve_canonical_card_target(
                &card,
                PracticeTargetClip::Sentence,
            )
            .ok()
            .flatten();
            let entry = ByorCorpusEntry::from_card_and_targets(
                &card,
                word_utt.as_ref(),
                sent_utt.as_ref(),
            )
            .expect("entry builds");
            assert_eq!(entry.mora_count, morae);
            cards.push(card);
            corpus.push(entry);
        }

        let profile = LearnerSkillProfile::new();
        let plan = generate_daily_lesson(today, &profile, &corpus, &cards);
        let teaching_block = plan
            .blocks
            .iter()
            .find(|b| b.kind == LessonBlockKind::TeachingIntro)
            .expect("teaching block exists");

        assert_eq!(teaching_block.items.len(), 8);
        assert_eq!(teaching_block.title, "Lesson Guide · Pitch Pattern Listening");
        // 3-mora Odaka cards (8, 9) should both beat the 2-mora card (1).
        let ids: HashSet<i64> = teaching_block.items.iter().map(|i| i.card.card_id).collect();
        assert!(!ids.contains(&1));

        // Verify exact looping order: Heiban, Atamadaka, Nakadaka, Odaka x 2.
        let patterns: Vec<PitchPatternKind> = teaching_block
            .items
            .iter()
            .map(|i| i.teaching.as_ref().expect("teaching info").pattern)
            .collect();
        assert_eq!(
            patterns,
            vec![
                PitchPatternKind::Heiban,
                PitchPatternKind::Atamadaka,
                PitchPatternKind::Nakadaka,
                PitchPatternKind::Odaka,
                PitchPatternKind::Heiban,
                PitchPatternKind::Atamadaka,
                PitchPatternKind::Nakadaka,
                PitchPatternKind::Odaka,
            ]
        );

        for item in &teaching_block.items {
            assert_eq!(item.target_clip, PracticeTargetClip::Sentence);
            let info = item
                .teaching
                .as_ref()
                .expect("teaching item must include TeachingPromptInfo");
            assert!(!info.pattern_label.is_empty());
            assert!(!info.listening_tip.is_empty());
            assert!(!info.mora_specs.is_empty());
            assert!(info.highlighted_phrase.is_some());
        }
    }

    #[test]
    fn listening_quiz_scales_20_items_with_contrast_difficulty_by_accuracy() {
        use crate::models::{
            ByorCorpusEntry, LearnerSkillProfile, LessonBlockKind, PitchPatternKind, SkillKey,
        };
        use chrono::NaiveDate;

        let today = NaiveDate::from_ymd_opt(2026, 12, 9).expect("valid date");
        let mut cards = Vec::new();
        let mut corpus = Vec::new();
        // 48 3-mora word+particle cards: ids 1..=24 have subtle contrast (2.0 st), ids 25..=48 have prominent contrast (9.5 st).
        for id in 1..=48 {
            let (word, kana, pattern) = match id % 4 {
                0 => ("車", "くるま", PitchPatternKind::Heiban),
                1 => ("命", "いのち", PitchPatternKind::Atamadaka),
                2 => ("心", "こころ", PitchPatternKind::Nakadaka),
                _ => ("男", "おとこ", PitchPatternKind::Odaka),
            };
            let mut card = sample_card(id, word, kana, &format!("w{id}.mp3"));
            card.sentence = Some(format!("{word}がある。"));
            card.sentence_audio = Some(format!("s{id}.mp3"));
            cards.push(card);
            corpus.push(ByorCorpusEntry {
                deck_name: "Core 2k".to_string(),
                card_id: id,
                word: word.to_string(),
                canonical_kana: kana.to_string(),
                pitch_pattern: pattern,
                mora_count: 3,
                has_particle_context: true,
                is_heavy_initial: false,
                sentence_mora_count: Some(6),
                hazards: Vec::new(),
                pitch_contrast_st: Some(if id <= 24 { 2.0 } else { 9.5 }),
                particle_surface: Some("が".to_string()),
                ..ByorCorpusEntry::default()
            });
        }

        // Low accuracy (< 65%): should favor prominent (high semitone contrast) items.
        let mut beginner = LearnerSkillProfile::new();
        beginner.record_skill_attempt(SkillKey::PerceptionAtamadaka, 40.0, false, 10);
        let beginner_plan = generate_daily_lesson(today, &beginner, &corpus, &cards);
        assert_eq!(beginner_plan.focus_label, "Pitch Pattern Listening");
        let beginner_quiz = beginner_plan
            .blocks
            .iter()
            .find(|b| b.kind == LessonBlockKind::PerceptionDrill)
            .expect("beginner quiz");
        assert_eq!(beginner_quiz.title, "Pitch Pattern Listening");
        assert_eq!(beginner_quiz.items.len(), 20);
        for item in &beginner_quiz.items {
            assert_eq!(item.perception.as_ref().expect("question").options.len(), 4);
        }
        let beginner_high_contrast_count = beginner_quiz
            .items
            .iter()
            .filter(|i| i.card.card_id >= 25)
            .count();
        assert!(
            beginner_high_contrast_count >= 16,
            "low-accuracy learner should receive predominantly high-contrast items, got {beginner_high_contrast_count}/20"
        );

        // High accuracy (85%+ without 100 passed items yet): favors subtler (low semitone contrast) items.
        let mut sharp_ear = LearnerSkillProfile::new();
        for t in 1..=20 {
            sharp_ear.record_skill_attempt(SkillKey::PerceptionAtamadaka, 100.0, true, t);
        }
        let sharp_plan = generate_daily_lesson(today, &sharp_ear, &corpus, &cards);
        let sharp_quiz = sharp_plan
            .blocks
            .iter()
            .find(|b| b.kind == LessonBlockKind::PerceptionDrill)
            .expect("sharp ear quiz");
        assert_eq!(sharp_quiz.items.len(), 20);
        let sharp_subtle_count = sharp_quiz
            .items
            .iter()
            .filter(|i| i.card.card_id <= 24)
            .count();
        assert!(
            sharp_subtle_count >= 16,
            "high-accuracy learner should receive predominantly subtle items, got {sharp_subtle_count}/20"
        );
    }

    #[test]
    fn focused_practice_generates_blocks_for_all_five_drill_kinds() {
        use crate::models::{
            ByorCorpusEntry, FocusedPracticeKind, LearnerSkillProfile, LessonBlockKind,
            PitchPatternKind, PronunciationHazard,
        };
        use chrono::NaiveDate;

        let today = NaiveDate::from_ymd_opt(2026, 12, 9).expect("valid date");
        let mut cards = Vec::new();
        let mut corpus = Vec::new();
        for id in 1..=24 {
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
                pitch_pattern: match id % 4 {
                    0 => PitchPatternKind::Heiban,
                    1 => PitchPatternKind::Atamadaka,
                    2 => PitchPatternKind::Nakadaka,
                    _ => PitchPatternKind::Odaka,
                },
                mora_count: 4,
                has_particle_context: true,
                is_heavy_initial: false,
                sentence_mora_count: Some(7),
                hazards: vec![PronunciationHazard::Sokuon, PronunciationHazard::LongVowel],
                particle_surface: Some("に".to_string()),
                ..ByorCorpusEntry::default()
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
                let quiz = plan
                    .blocks
                    .iter()
                    .find(|b| b.kind == LessonBlockKind::PerceptionDrill)
                    .expect("PitchListening has quiz block");
                assert_eq!(quiz.items.len(), 20);
                assert_eq!(quiz.title, "Pitch Pattern Listening");
            } else if kind == FocusedPracticeKind::PitchAccent {
                assert_eq!(plan.blocks.len(), 1);
                assert_eq!(plan.blocks[0].kind, LessonBlockKind::BlockedProduction);
                assert_eq!(plan.blocks[0].title, "Pitch Accent Speaking");
                assert_eq!(plan.blocks[0].items.len(), 20);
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

        for t in 1..=100 {
            profile.record_skill_attempt(SkillKey::PerceptionAtamadaka, 100.0, true, t);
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
