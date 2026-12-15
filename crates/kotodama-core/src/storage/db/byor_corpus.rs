// SPDX-License-Identifier: MPL-2.0

use anyhow::{Context, Result};
use rusqlite::{OptionalExtension, params};

use crate::models::{
    AnkiCard, ByorCorpusEntry, PitchPatternKind, PracticeTargetClip, PronunciationHazard,
};
use crate::scoring::card_targets::resolve_canonical_card_target;

use super::{KotodamaDb, now_millis};

impl KotodamaDb {
    /// Indexes `cards` for `deck_name` into `byor_corpus_index` by pitch pattern, mora count,
    /// phonetic hazards, particle context, and sentence length.
    ///
    /// Preserves existing `last_practiced_at_ms` and `practice_count` values so HVPT exemplar
    /// variety persists across Anki syncs.
    pub fn index_byor_corpus_for_deck(
        &mut self,
        _deck_name: &str,
        cards: &[AnkiCard],
    ) -> Result<usize> {
        let mut entries = Vec::with_capacity(cards.len());
        for card in cards {
            let word_utt = resolve_canonical_card_target(card, PracticeTargetClip::Word)
                .ok()
                .flatten();
            let sentence_utt = card
                .sentence_audio
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .and_then(|_| {
                    resolve_canonical_card_target(card, PracticeTargetClip::Sentence)
                        .ok()
                        .flatten()
                });
            if let Some(mut entry) =
                ByorCorpusEntry::from_card_and_targets(card, word_utt.as_ref(), sentence_utt.as_ref())
            {
                let sha_candidates = [
                    card.word_audio_sha256.as_deref(),
                    card.sentence_audio_sha256.as_deref(),
                ];
                for sha in sha_candidates.into_iter().flatten().filter(|s| !s.is_empty()) {
                    if let Ok(Some(contrast)) = self
                        .conn
                        .query_row(
                            "SELECT pitch_contrast_st
                             FROM reference_audio_verifications
                             WHERE audio_sha256 = ?1 AND passed = 1 AND pitch_contrast_st IS NOT NULL
                             LIMIT 1",
                            params![sha],
                            |r| r.get::<_, Option<f64>>(0),
                        )
                        .optional()
                        && let Some(val) = contrast
                    {
                        entry.pitch_contrast_st = Some(val as f32);
                        break;
                    }
                }
                entries.push(entry);
            }
        }

        let tx = self
            .conn
            .transaction()
            .context("Failed to start BYOR corpus index transaction")?;

        let mut indexed = 0usize;
        for entry in &entries {
            let hazards_json = serde_json::to_string(&entry.hazards)
                .context("Failed to serialize BYOR hazards")?;
            let contrast_f64: Option<f64> = entry.pitch_contrast_st.map(f64::from);
            let start_f64: Option<f64> = entry.phrase_slice_start_ms.map(f64::from);
            let end_f64: Option<f64> = entry.phrase_slice_end_ms.map(f64::from);
            tx.execute(
                "INSERT INTO byor_corpus_index (
                     deck_name, card_id, word, canonical_kana, pitch_pattern,
                     mora_count, has_particle_context, is_heavy_initial,
                     sentence_mora_count, hazards_json, last_practiced_at_ms, practice_count,
                     pitch_contrast_st, particle_surface, phrase_slice_start_ms, phrase_slice_end_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 0, 0, ?11, ?12, ?13, ?14)
                 ON CONFLICT(deck_name, card_id) DO UPDATE SET
                     word = excluded.word,
                     canonical_kana = excluded.canonical_kana,
                     pitch_pattern = excluded.pitch_pattern,
                     mora_count = excluded.mora_count,
                     has_particle_context = excluded.has_particle_context,
                     is_heavy_initial = excluded.is_heavy_initial,
                     sentence_mora_count = excluded.sentence_mora_count,
                     hazards_json = excluded.hazards_json,
                     pitch_contrast_st = COALESCE(excluded.pitch_contrast_st, byor_corpus_index.pitch_contrast_st),
                     particle_surface = excluded.particle_surface,
                     phrase_slice_start_ms = COALESCE(excluded.phrase_slice_start_ms, byor_corpus_index.phrase_slice_start_ms),
                     phrase_slice_end_ms = COALESCE(excluded.phrase_slice_end_ms, byor_corpus_index.phrase_slice_end_ms)",
                params![
                    entry.deck_name,
                    entry.card_id,
                    entry.word,
                    entry.canonical_kana,
                    entry.pitch_pattern.as_db_str(),
                    i64::try_from(entry.mora_count).unwrap_or(0),
                    i64::from(entry.has_particle_context),
                    i64::from(entry.is_heavy_initial),
                    entry.sentence_mora_count.and_then(|v| i64::try_from(v).ok()),
                    hazards_json,
                    contrast_f64,
                    entry.particle_surface.as_deref(),
                    start_f64,
                    end_f64,
                ],
            )
            .with_context(|| format!("Failed to upsert BYOR corpus entry {}", entry.card_id))?;
            indexed += 1;
        }

        tx.commit()
            .context("Failed to commit BYOR corpus index transaction")?;
        Ok(indexed)
    }

    /// Loads all indexed BYOR corpus entries for `deck_name`, ordered for HVPT variety
    /// (least recently practiced first, then lowest practice count).
    pub fn load_byor_corpus(&self, deck_name: &str) -> Result<Vec<ByorCorpusEntry>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT deck_name, card_id, word, canonical_kana, pitch_pattern,
                        mora_count, has_particle_context, is_heavy_initial,
                        sentence_mora_count, hazards_json, last_practiced_at_ms, practice_count,
                        pitch_contrast_st, particle_surface, phrase_slice_start_ms, phrase_slice_end_ms
                 FROM byor_corpus_index
                 WHERE deck_name = ?1
                 ORDER BY last_practiced_at_ms ASC, practice_count ASC, card_id ASC",
            )
            .context("Failed to prepare byor_corpus_index query")?;

        let rows = stmt
            .query_map(params![deck_name], |row| {
                let deck_name: String = row.get(0)?;
                let card_id: i64 = row.get(1)?;
                let word: String = row.get(2)?;
                let canonical_kana: String = row.get(3)?;
                let pattern_str: String = row.get(4)?;
                let mora_count = usize::try_from(row.get::<_, i64>(5)?).unwrap_or(0);
                let has_particle_context = row.get::<_, i64>(6)? != 0;
                let is_heavy_initial = row.get::<_, i64>(7)? != 0;
                let sentence_mora_count = row
                    .get::<_, Option<i64>>(8)?
                    .and_then(|v| usize::try_from(v).ok());
                let hazards_json: String = row.get(9)?;
                let last_practiced_at_ms: i64 = row.get(10)?;
                let practice_count = u32::try_from(row.get::<_, i64>(11)?).unwrap_or(0);
                let pitch_contrast_st = row.get::<_, Option<f64>>(12)?.map(|v| v as f32);
                let particle_surface: Option<String> = row.get(13)?;
                let phrase_slice_start_ms = row.get::<_, Option<f64>>(14)?.map(|v| v as f32);
                let phrase_slice_end_ms = row.get::<_, Option<f64>>(15)?.map(|v| v as f32);

                Ok((
                    deck_name,
                    card_id,
                    word,
                    canonical_kana,
                    pattern_str,
                    mora_count,
                    has_particle_context,
                    is_heavy_initial,
                    sentence_mora_count,
                    hazards_json,
                    last_practiced_at_ms,
                    practice_count,
                    pitch_contrast_st,
                    particle_surface,
                    phrase_slice_start_ms,
                    phrase_slice_end_ms,
                ))
            })
            .context("Failed to query byor_corpus_index")?;

        let mut entries = Vec::new();
        for row in rows {
            let (
                deck_name,
                card_id,
                word,
                canonical_kana,
                pattern_str,
                mora_count,
                has_particle_context,
                is_heavy_initial,
                sentence_mora_count,
                hazards_json,
                last_practiced_at_ms,
                practice_count,
                pitch_contrast_st,
                particle_surface,
                phrase_slice_start_ms,
                phrase_slice_end_ms,
            ) = row.context("Failed to decode byor_corpus_index row")?;

            let pitch_pattern =
                PitchPatternKind::from_db_str(&pattern_str).unwrap_or(PitchPatternKind::Heiban);
            let hazards: Vec<PronunciationHazard> =
                serde_json::from_str(&hazards_json).unwrap_or_default();

            entries.push(ByorCorpusEntry {
                deck_name,
                card_id,
                word,
                canonical_kana,
                pitch_pattern,
                mora_count,
                has_particle_context,
                is_heavy_initial,
                sentence_mora_count,
                hazards,
                last_practiced_at_ms,
                practice_count,
                pitch_contrast_st,
                particle_surface,
                phrase_slice_start_ms,
                phrase_slice_end_ms,
            });
        }
        Ok(entries)
    }

    /// Updates measured acoustic metadata (`pitch_contrast_st` and/or sentence phrase slice window)
    /// for an existing entry in `byor_corpus_index`.
    pub fn update_byor_corpus_acoustics(
        &self,
        deck_name: &str,
        card_id: i64,
        pitch_contrast_st: Option<f32>,
        phrase_slice_ms: Option<(f32, f32)>,
    ) -> Result<()> {
        if pitch_contrast_st.is_none() && phrase_slice_ms.is_none() {
            return Ok(());
        }
        let contrast_f64: Option<f64> = pitch_contrast_st.map(f64::from);
        let start_f64: Option<f64> = phrase_slice_ms.map(|(s, _)| f64::from(s));
        let end_f64: Option<f64> = phrase_slice_ms.map(|(_, e)| f64::from(e));
        self.conn
            .execute(
                "UPDATE byor_corpus_index
                 SET pitch_contrast_st = COALESCE(?1, pitch_contrast_st),
                     phrase_slice_start_ms = COALESCE(?2, phrase_slice_start_ms),
                     phrase_slice_end_ms = COALESCE(?3, phrase_slice_end_ms)
                 WHERE deck_name = ?4 AND card_id = ?5",
                params![contrast_f64, start_f64, end_f64, deck_name, card_id],
            )
            .with_context(|| format!("Failed to update BYOR acoustic metadata for card {card_id}"))?;
        Ok(())
    }

    /// Marks `card_ids` in `deck_name` as practiced now so subsequent lessons select fresh exemplars.
    pub fn mark_byor_exemplars_practiced(
        &mut self,
        deck_name: &str,
        card_ids: &[i64],
    ) -> Result<()> {
        if card_ids.is_empty() {
            return Ok(());
        }
        let now_ms = now_millis();
        let tx = self
            .conn
            .transaction()
            .context("Failed to start BYOR exemplar mark transaction")?;
        for &card_id in card_ids {
            tx.execute(
                "UPDATE byor_corpus_index
                 SET last_practiced_at_ms = ?1,
                     practice_count = practice_count + 1
                 WHERE deck_name = ?2 AND card_id = ?3",
                params![now_ms, deck_name, card_id],
            )
            .with_context(|| format!("Failed to update BYOR practice count for card {card_id}"))?;
        }
        tx.commit()
            .context("Failed to commit BYOR exemplar mark transaction")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::models::AnkiCard;

    use super::*;

    fn test_card(card_id: i64, word: &str, kana: &str) -> AnkiCard {
        AnkiCard {
            card_id,
            note_id: card_id,
            deck_name: "Core 2k".to_string(),
            word: word.to_string(),
            kana: kana.to_string(),
            sentence: None,
            sentence_kana: None,
            word_audio: format!("{card_id}.mp3"),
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
    fn byor_corpus_indexes_cards_and_rotates_practiced_exemplars_for_hvpt_variety() -> Result<()> {
        let mut db = KotodamaDb::open_in_memory()?;
        let cards = vec![
            test_card(1, "桜", "さくら"),
            test_card(2, "雨", "あめ"),
            test_card(3, "橋", "はし"),
        ];

        let indexed = db.index_byor_corpus_for_deck("Core 2k", &cards)?;
        assert_eq!(indexed, 3);

        let first_load = db.load_byor_corpus("Core 2k")?;
        assert_eq!(first_load.len(), 3);
        assert_eq!(first_load[0].card_id, 1);

        db.mark_byor_exemplars_practiced("Core 2k", &[1])?;
        let second_load = db.load_byor_corpus("Core 2k")?;
        assert_ne!(second_load[0].card_id, 1);
        assert_eq!(second_load.last().map(|e| e.card_id), Some(1));
        assert_eq!(second_load.last().map(|e| e.practice_count), Some(1));

        db.update_byor_corpus_acoustics("Core 2k", 2, Some(7.5), Some((120.0, 680.0)))?;
        let updated = db.load_byor_corpus("Core 2k")?;
        let card2 = updated
            .iter()
            .find(|e| e.card_id == 2)
            .expect("card 2 in corpus");
        assert_eq!(card2.pitch_contrast_st, Some(7.5));
        assert_eq!(card2.phrase_slice_start_ms, Some(120.0));
        assert_eq!(card2.phrase_slice_end_ms, Some(680.0));
        Ok(())
    }
}
