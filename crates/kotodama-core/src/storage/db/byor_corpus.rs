// SPDX-License-Identifier: MPL-2.0

use anyhow::{Context, Result};
use rusqlite::params;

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
            if let Some(entry) =
                ByorCorpusEntry::from_card_and_targets(card, word_utt.as_ref(), sentence_utt.as_ref())
            {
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
            tx.execute(
                "INSERT INTO byor_corpus_index (
                     deck_name, card_id, word, canonical_kana, pitch_pattern,
                     mora_count, has_particle_context, is_heavy_initial,
                     sentence_mora_count, hazards_json, last_practiced_at_ms, practice_count
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 0, 0)
                 ON CONFLICT(deck_name, card_id) DO UPDATE SET
                     word = excluded.word,
                     canonical_kana = excluded.canonical_kana,
                     pitch_pattern = excluded.pitch_pattern,
                     mora_count = excluded.mora_count,
                     has_particle_context = excluded.has_particle_context,
                     is_heavy_initial = excluded.is_heavy_initial,
                     sentence_mora_count = excluded.sentence_mora_count,
                     hazards_json = excluded.hazards_json",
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
                        sentence_mora_count, hazards_json, last_practiced_at_ms, practice_count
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
            });
        }
        Ok(entries)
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
        Ok(())
    }
}
