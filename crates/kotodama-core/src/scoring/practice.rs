// SPDX-License-Identifier: MPL-2.0

//! Practice score combination and review analytics helpers.

use anyhow::{Result, bail};

use crate::models::{
    AnkiCard, CombinedScoreBreakdown, PhoneticProfile, PracticeMode, ScoreThresholds,
};

/// Combines mora clarity and pitch contour metrics into a weighted score and FSRS rating.
pub fn combine_practice_score(
    mode: PracticeMode,
    mora_accuracy_percent: Option<f32>,
    pitch_error_percent: Option<f32>,
    thresholds: &ScoreThresholds,
) -> Result<CombinedScoreBreakdown> {
    thresholds.validate()?;

    if let Some(mora) = mora_accuracy_percent
        && (!mora.is_finite() || !(0.0..=100.0).contains(&mora))
    {
        bail!("Mora accuracy percentage must be within 0.0..=100.0");
    }
    if let Some(pitch_err) = pitch_error_percent
        && (!pitch_err.is_finite() || !(0.0..=100.0).contains(&pitch_err))
    {
        bail!("Pitch error percentage must be within 0.0..=100.0");
    }

    let pitch_accuracy_percent = pitch_error_percent.map(|err| (100.0 - err).clamp(0.0, 100.0));

    let combined_score_percent = match mode {
        PracticeMode::MoraPurity => mora_accuracy_percent
            .ok_or_else(|| anyhow::anyhow!("Mora accuracy is required for Mora Purity mode"))?,
        PracticeMode::PitchAccent => pitch_accuracy_percent
            .ok_or_else(|| anyhow::anyhow!("Pitch error is required for Pitch Accent mode"))?,
        PracticeMode::CombinedShadowing => {
            let mora = mora_accuracy_percent.ok_or_else(|| {
                anyhow::anyhow!("Mora accuracy is required for Combined Shadowing mode")
            })?;
            let pitch_acc = pitch_accuracy_percent.ok_or_else(|| {
                anyhow::anyhow!("Pitch error is required for Combined Shadowing mode")
            })?;
            (0.5 * mora + 0.5 * pitch_acc).clamp(0.0, 100.0)
        }
    };

    let recommended_rating = thresholds.rate_score(combined_score_percent);
    Ok(CombinedScoreBreakdown {
        mode,
        mora_accuracy_percent,
        pitch_accuracy_percent,
        pitch_error_percent,
        combined_score_percent,
        recommended_rating,
    })
}

/// Returns `true` when `card` has a `<= 2`-mora base word and available `sentence_audio`,
/// so it should default to Sentence Shadowing instead of an isolated 1-2 mora clip.
pub fn should_auto_promote_to_sentence(card: &AnkiCard) -> bool {
    let has_sentence_audio = card
        .sentence_audio
        .as_deref()
        .is_some_and(|name| !name.trim().is_empty());
    if !has_sentence_audio {
        return false;
    }
    let mora_count = card
        .phonetic_profile
        .as_ref()
        .map(|p| p.base_mora_count)
        .unwrap_or_else(|| kotodama_scoring::mora::segment_kana_into_morae(&card.kana).len());
    (1..=2).contains(&mora_count)
}

/// Returns `true` when `card` is a `<= 2`-mora baseline word with no sentence audio and no
/// phonetic hazards, making it low-priority for the default practice queue.
pub fn is_basic_short_word_card(card: &AnkiCard) -> bool {
    let has_sentence_audio = card
        .sentence_audio
        .as_deref()
        .is_some_and(|name| !name.trim().is_empty());
    if has_sentence_audio {
        return false;
    }
    card.phonetic_profile
        .as_ref()
        .is_some_and(PhoneticProfile::is_basic_short_word)
}

/// Computes the mean pitch accent error percentage across `logs`, or `None` when empty.
#[cfg(test)]
fn average_pitch_error_percent(logs: &[crate::models::PitchErrorLogEntry]) -> Option<f32> {
    if logs.is_empty() {
        return None;
    }
    let sum: f64 = logs
        .iter()
        .map(|entry| f64::from(entry.pitch_error_percent))
        .sum();
    Some((sum / logs.len() as f64) as f32)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use chrono::Utc;

    use super::*;
    use crate::models::{FsrsRating, KanaStats, MoraAttempt, MoraJudgement, PitchErrorLogEntry};

    #[test]
    fn combine_practice_score_handles_all_three_modes_and_validates_inputs() -> Result<()> {
        let thresholds = ScoreThresholds::default();
        let mora_only =
            combine_practice_score(PracticeMode::MoraPurity, Some(82.0), None, &thresholds)?;
        assert_eq!(mora_only.recommended_rating, FsrsRating::Good);
        let pitch_only =
            combine_practice_score(PracticeMode::PitchAccent, None, Some(8.0), &thresholds)?;
        assert_eq!(pitch_only.recommended_rating, FsrsRating::Easy);
        let shadowing = combine_practice_score(
            PracticeMode::CombinedShadowing,
            Some(60.0),
            Some(40.0),
            &thresholds,
        )?;
        assert_eq!(shadowing.recommended_rating, FsrsRating::Hard);
        assert!(
            combine_practice_score(PracticeMode::MoraPurity, None, Some(10.0), &thresholds)
                .is_err()
        );
        assert!(
            combine_practice_score(PracticeMode::PitchAccent, Some(90.0), None, &thresholds)
                .is_err()
        );
        assert!(
            combine_practice_score(PracticeMode::MoraPurity, Some(105.0), None, &thresholds)
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn average_pitch_error_percent_computes_mean_or_none() {
        assert_eq!(average_pitch_error_percent(&[]), None);
        let mk = |review_id, pitch_error_percent, dtw_distance| PitchErrorLogEntry {
            review_id,
            event_id: None,
            device_id: None,
            card_id: 10,
            deck_name: "Core 2k".to_string(),
            word: "橋".to_string(),
            kana: "はし".to_string(),
            pitch_error_percent,
            dtw_distance,
            reviewed_at: Utc::now(),
        };
        assert_eq!(
            average_pitch_error_percent(&[mk(1, 12.0, 0.72), mk(2, 18.0, 1.08)]),
            Some(15.0)
        );
    }

    #[test]
    fn kana_stats_aggregates_mora_judgements_via_mora_attempt() {
        let now = Utc::now();
        let judgements = [
            MoraJudgement {
                expected_kana: "く".to_string(),
                heard_kana: Some("く".to_string()),
                confidence: 0.92,
            },
            MoraJudgement {
                expected_kana: "つ".to_string(),
                heard_kana: Some("す".to_string()),
                confidence: 0.41,
            },
        ];
        let mut map: BTreeMap<String, KanaStats> = BTreeMap::new();
        for judgement in &judgements {
            let attempt = MoraAttempt::from_judgement(judgement, 9, now);
            map.entry(attempt.expected_kana.clone())
                .or_insert_with(|| KanaStats::new(&attempt.expected_kana))
                .record_attempt(&attempt);
        }
        assert_eq!(map["つ"].format_breakdown(), "つ: 0% correct — 100% す");
        assert_eq!(map["つ"].top_mistakes(5).len(), 1);
    }

    #[test]
    fn short_word_auto_promotion_and_basic_filtering_work() {
        let mut short_with_sentence = AnkiCard {
            card_id: 1,
            note_id: 10,
            deck_name: "Core 2k".to_string(),
            word: "はい".to_string(),
            kana: "はい".to_string(),
            sentence: Some("はい、そうです。".to_string()),
            sentence_kana: None,
            word_audio: "hai.mp3".to_string(),
            word_audio_sha256: None,
            sentence_audio: Some("hai_sent.mp3".to_string()),
            sentence_audio_sha256: None,
            anki_queue: AnkiCard::LEARNED_QUEUE,
            audio_issues: Vec::new(),
            last_pitch_error_percent: None,
            phonetic_profile: None,
        };
        crate::scoring::card_targets::annotate_deck_phonetic_profiles(std::slice::from_mut(
            &mut short_with_sentence,
        ));
        assert!(should_auto_promote_to_sentence(&short_with_sentence));
        assert!(!is_basic_short_word_card(&short_with_sentence));

        let mut basic_short_no_sentence = AnkiCard {
            sentence: None,
            sentence_audio: None,
            ..short_with_sentence.clone()
        };
        crate::scoring::card_targets::annotate_deck_phonetic_profiles(std::slice::from_mut(
            &mut basic_short_no_sentence,
        ));
        assert!(!should_auto_promote_to_sentence(&basic_short_no_sentence));
        assert!(is_basic_short_word_card(&basic_short_no_sentence));

        let mut short_with_hazard = AnkiCard {
            word: "好き".to_string(),
            kana: "すき".to_string(),
            sentence: None,
            sentence_audio: None,
            ..short_with_sentence
        };
        crate::scoring::card_targets::annotate_deck_phonetic_profiles(std::slice::from_mut(
            &mut short_with_hazard,
        ));
        assert!(!is_basic_short_word_card(&short_with_hazard));
    }
}
