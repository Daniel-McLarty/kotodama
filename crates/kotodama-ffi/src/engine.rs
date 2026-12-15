// SPDX-License-Identifier: MPL-2.0

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::Utc;
use kotodama_core::audio::decode::{
    WORD_PARTICLE_POST_PAD_MS, WORD_PARTICLE_PRE_PAD_MS, build_ab_playback_pcm,
    compute_mora_slice_window_ms, decode_cached_audio, prepare_playback_pcm,
    slice_decoded_audio_ms,
};
use kotodama_core::audio::dsp;
use kotodama_core::learn::{
    all_micro_lessons, all_mora_entries, find_deck_examples_for_lesson,
    find_deck_examples_for_mora, find_micro_lesson, generate_daily_lesson,
    generate_focused_practice_lesson, generate_placement_check, mora_entries_by_category,
};
use kotodama_core::models::{
    AnkiCard, AppSettings, ByorCorpusEntry, DailyGoal, DailyLessonPlan, DecodedAudio,
    FocusedPracticeKind, LessonBlock, LessonBlockKind, LessonGradingState, LessonItem,
    MoraAttempt, MoraTargetResolution, PitchExtractionConfig, PracticeMode, PracticeTargetClip,
    ReviewLogEntry, SkillKey,
};
use kotodama_core::scoring::card_targets::{
    extract_word_particle_phrase, resolve_canonical_card_target, resolve_card_mora_target,
};
use kotodama_core::scoring::model_manager::{
    OrtPhonemeCtcBackend, delete_cached_model, inspect_cached_model,
};
use kotodama_core::scoring::mora::{MoraScorer, PhonemeCtcMoraScorer};
use kotodama_core::scoring::pitch;
use kotodama_core::scoring::practice::{combine_practice_score, weakest_kana_from_stats};
use kotodama_scoring::ScorerAssets;
use kotodama_scoring::coaching::{
    detect_rms_loudness_spikes, evaluate_mora_rhythm, generate_pattern_coaching_cues,
};
use kotodama_core::storage::db::KotodamaDb;
use kotodama_core::storage::export::{export_db_to_csv_directory, export_db_to_json};
use kotodama_core::storage::{
    FactoryResetPaths, execute_factory_reset, load_settings, save_settings,
};
use serde::{Deserialize, Serialize};

use crate::error::FfiError;
use crate::mapping::{
    daily_lesson_to_ffi, dashboard_snapshot_to_ffi, deck_example_to_ffi, focused_from_ffi,
    micro_lesson_to_ffi, model_status_to_ffi, mora_category_from_ffi, mora_entry_to_ffi,
    sanitize_mobile_copy, speaking_eval_to_ffi, theme_from_ffi, theme_to_ffi, today_local,
};
use crate::sync::{
    format_base_url, load_pairing_state, pair_with_desktop, parse_qr_payload, run_full_sync,
};
use crate::types::{
    FfiActiveDeckSummary, FfiAppSettings, FfiDailyLessonPlan, FfiDashboardSnapshot,
    FfiDeckAudioExample, FfiDecodedAudioChunk, FfiFocusedPracticeKind, FfiMicroLesson,
    FfiModelStatus, FfiMoraChartCategory, FfiMoraChartEntry, FfiPairedHostInfo,
    FfiSpeakingEvaluation, FfiSyncSummary, ModelDownloadCallback,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MobilePrefs {
    #[serde(default = "default_true")]
    auto_play_ab_on_miss: bool,
    #[serde(default)]
    playback_slow_default: bool,
}

fn default_true() -> bool {
    true
}

impl Default for MobilePrefs {
    fn default() -> Self {
        Self {
            auto_play_ab_on_miss: true,
            playback_slow_default: false,
        }
    }
}

struct EngineInner {
    db_path: PathBuf,
    settings_path: PathBuf,
    mobile_prefs_path: PathBuf,
    pairing_path: PathBuf,
    audio_cache_dir: PathBuf,
    models_dir: PathBuf,
    db: Option<KotodamaDb>,
    settings: AppSettings,
    mobile_prefs: MobilePrefs,
    scorer: Option<Arc<PhonemeCtcMoraScorer<OrtPhonemeCtcBackend>>>,
}

impl EngineInner {
    fn db(&self) -> Result<&KotodamaDb, FfiError> {
        self.db
            .as_ref()
            .ok_or_else(|| FfiError::storage("Local database is not open."))
    }

    fn db_mut(&mut self) -> Result<&mut KotodamaDb, FfiError> {
        self.db
            .as_mut()
            .ok_or_else(|| FfiError::storage("Local database is not open."))
    }

    fn ensure_scorer_loaded(&mut self) -> Option<Arc<PhonemeCtcMoraScorer<OrtPhonemeCtcBackend>>> {
        if let Some(scorer) = &self.scorer {
            return Some(Arc::clone(scorer));
        }
        if !inspect_cached_model(&self.models_dir).is_ready() {
            return None;
        }
        if let Ok(backend) = OrtPhonemeCtcBackend::load_from_dir(&self.models_dir) {
            let scorer = Arc::new(PhonemeCtcMoraScorer::new(backend));
            self.scorer = Some(Arc::clone(&scorer));
            return Some(scorer);
        }
        None
    }

    fn load_active_deck_cards(&self) -> Result<(Option<String>, Vec<AnkiCard>), FfiError> {
        let workspace = self
            .db()?
            .load_deck_workspace_metadata()
            .map_err(FfiError::storage)?;
        let Some(active) = workspace.active_deck else {
            return Ok((None, Vec::new()));
        };
        let excluded = workspace.excluded_card_ids.get(&active.deck_name);
        let cards = self
            .db()?
            .load_imported_cards(&active.deck_name)
            .map_err(FfiError::storage)?
            .into_iter()
            .filter(|c| !excluded.is_some_and(|set| set.contains(&c.card_id)))
            .collect();
        Ok((Some(active.deck_name), cards))
    }

    fn load_or_build_corpus(
        &mut self,
        deck_name: &str,
        cards: &[AnkiCard],
    ) -> Result<Vec<ByorCorpusEntry>, FfiError> {
        let mut corpus = self
            .db()?
            .load_byor_corpus(deck_name)
            .map_err(FfiError::storage)?;
        if corpus.is_empty() && !cards.is_empty() {
            let _ = self
                .db_mut()?
                .index_byor_corpus_for_deck(deck_name, cards)
                .map_err(FfiError::storage)?;
            corpus = self
                .db()?
                .load_byor_corpus(deck_name)
                .map_err(FfiError::storage)?;
        }
        let active_ids: HashSet<i64> = cards.iter().map(|c| c.card_id).collect();
        corpus.retain(|e| active_ids.contains(&e.card_id));
        Ok(corpus)
    }

    fn find_card_by_id(&self, card_id: i64) -> Result<AnkiCard, FfiError> {
        let workspace = self
            .db()?
            .load_deck_workspace_metadata()
            .map_err(FfiError::storage)?;
        if let Some(active) = &workspace.active_deck {
            let cards = self
                .db()?
                .load_imported_cards(&active.deck_name)
                .map_err(FfiError::storage)?;
            if let Some(card) = cards.into_iter().find(|c| c.card_id == card_id) {
                return Ok(card);
            }
        }
        for deck_name in workspace.saved_mappings.keys() {
            let cards = self
                .db()?
                .load_imported_cards(deck_name)
                .map_err(FfiError::storage)?;
            if let Some(card) = cards.into_iter().find(|c| c.card_id == card_id) {
                return Ok(card);
            }
        }
        Err(FfiError::not_found(format!(
            "Card #{card_id} was not found in your synced deck."
        )))
    }

    fn load_card_audio(
        &mut self,
        card: &AnkiCard,
        is_sentence: bool,
        slice_start_ms: Option<f32>,
        slice_end_ms: Option<f32>,
    ) -> Result<DecodedAudio, FfiError> {
        let (filename, sha) = if is_sentence
            && card
                .sentence_audio
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
        {
            (
                card.sentence_audio.as_deref().unwrap_or(&card.word_audio),
                card.sentence_audio_sha256.as_deref(),
            )
        } else {
            (card.word_audio.as_str(), card.word_audio_sha256.as_deref())
        };

        let full = decode_cached_audio(&self.audio_cache_dir, sha, filename)
            .map_err(FfiError::audio)?;
        if !is_sentence {
            return Ok(full);
        }

        let mut bounds = slice_start_ms.zip(slice_end_ms);
        if bounds.is_none() {
            bounds = self.try_compute_word_particle_slice(card, &full);
        }

        Ok(match bounds {
            Some((start, end)) => slice_decoded_audio_ms(&full, start, end),
            None => full,
        })
    }

    fn try_compute_word_particle_slice(
        &mut self,
        card: &AnkiCard,
        full_sentence: &DecodedAudio,
    ) -> Option<(f32, f32)> {
        if let Some(db) = self.db.as_ref()
            && let Ok(corpus) = db.load_byor_corpus(&card.deck_name)
            && let Some(entry) = corpus.iter().find(|e| e.card_id == card.card_id)
            && let (Some(start), Some(end)) =
                (entry.phrase_slice_start_ms, entry.phrase_slice_end_ms)
        {
            return Some((start, end));
        }

        let scorer = self.ensure_scorer_loaded()?;
        let word_utt = resolve_canonical_card_target(card, PracticeTargetClip::Word)
            .ok()
            .flatten();
        let sentence_utt = resolve_canonical_card_target(card, PracticeTargetClip::Sentence)
            .ok()
            .flatten()?;
        let phrase =
            extract_word_particle_phrase(card, word_utt.as_ref(), Some(&sentence_utt))?;
        let mora_range = phrase.sentence_mora_range?;
        let spans = scorer
            .align_canonical_morae(&sentence_utt, full_sentence, true)
            .ok()
            .flatten()?;
        if spans.len() != sentence_utt.morae.len() {
            return None;
        }
        let window = compute_mora_slice_window_ms(
            &spans,
            mora_range,
            full_sentence.duration_ms() as f32,
            WORD_PARTICLE_PRE_PAD_MS,
            WORD_PARTICLE_POST_PAD_MS,
        )?;
        if let Some(db) = self.db.as_mut() {
            let _ = db.update_byor_corpus_acoustics(
                &card.deck_name,
                card.card_id,
                None,
                Some(window),
            );
        }
        Some(window)
    }
}

/// Platform-agnostic stateful engine exposed across UniFFI for mobile clients.
#[derive(uniffi::Object)]
pub struct KotodamaEngine {
    inner: Mutex<EngineInner>,
}

#[uniffi::export]
impl KotodamaEngine {
    /// Opens or initializes Kotodama storage, settings, and model caches inside `data_dir` and `cache_dir`.
    #[uniffi::constructor]
    pub fn new(data_dir: String, cache_dir: String) -> Result<Arc<Self>, FfiError> {
        let data_root = PathBuf::from(data_dir.trim());
        let cache_root = PathBuf::from(cache_dir.trim());
        if data_root.as_os_str().is_empty() || cache_root.as_os_str().is_empty() {
            return Err(FfiError::invalid("Data and cache directories cannot be empty."));
        }

        let audio_cache_dir = data_root.join("audio_cache");
        let models_dir = cache_root.join("models").join("japanese-hubert-base-phoneme-ctc-v4");
        fs::create_dir_all(&data_root).map_err(FfiError::storage)?;
        fs::create_dir_all(&audio_cache_dir).map_err(FfiError::storage)?;
        fs::create_dir_all(&models_dir).map_err(FfiError::storage)?;

        let db_path = data_root.join("kotodama.db");
        let settings_path = data_root.join("settings.json");
        let mobile_prefs_path = data_root.join("mobile_prefs.json");
        let pairing_path = data_root.join("lan_sync_client.json");

        let db = KotodamaDb::open(&db_path).map_err(FfiError::storage)?;
        let settings = load_settings(&settings_path).map_err(FfiError::storage)?;
        let mobile_prefs = load_mobile_prefs(&mobile_prefs_path)?;

        Ok(Arc::new(Self {
            inner: Mutex::new(EngineInner {
                db_path,
                settings_path,
                mobile_prefs_path,
                pairing_path,
                audio_cache_dir,
                models_dir,
                db: Some(db),
                settings,
                mobile_prefs,
                scorer: None,
            }),
        }))
    }

    /// Returns the current cache status of the on-device HuBERT phoneme CTC model.
    pub fn model_status(&self) -> Result<FfiModelStatus, FfiError> {
        let guard = self.lock_inner()?;
        let status = inspect_cached_model(&guard.models_dir);
        Ok(model_status_to_ffi(status))
    }

    /// Preloads the cached ONNX phoneme scorer into memory when already downloaded.
    pub fn preload_phoneme_model(&self) -> Result<bool, FfiError> {
        let mut guard = self.lock_inner()?;
        Ok(guard.ensure_scorer_loaded().is_some())
    }

    /// Downloads the quantized HuBERT phoneme model if missing and initializes the local scorer.
    pub fn ensure_phoneme_model(
        &self,
        callback: Box<dyn ModelDownloadCallback>,
    ) -> Result<FfiModelStatus, FfiError> {
        let models_dir = {
            let guard = self.lock_inner()?;
            guard.models_dir.clone()
        };

        if !inspect_cached_model(&models_dir).is_ready() {
            ScorerAssets::download_default(&models_dir, |progress| {
                callback.on_progress(
                    progress.current_file,
                    progress.bytes_downloaded,
                    progress.total_bytes.unwrap_or(0),
                );
            })
            .map_err(|err| FfiError::SyncFailed {
                detail: sanitize_mobile_copy(&err.to_string()),
            })?;
        }

        let backend = OrtPhonemeCtcBackend::load_from_dir(&models_dir).map_err(|err| {
            FfiError::ModelNotReady {
                detail: sanitize_mobile_copy(&err.to_string()),
            }
        })?;
        let mut guard = self.lock_inner()?;
        guard.scorer = Some(Arc::new(PhonemeCtcMoraScorer::new(backend)));
        Ok(model_status_to_ffi(inspect_cached_model(&guard.models_dir)))
    }

    /// Returns `true` when the on-device speech scoring model is loaded and ready.
    pub fn is_scorer_loaded(&self) -> Result<bool, FfiError> {
        let mut guard = self.lock_inner()?;
        Ok(guard.ensure_scorer_loaded().is_some())
    }

    /// Returns the full Dashboard progress snapshot (streaks, stages, skills, trends, kana).
    pub fn get_dashboard_snapshot(&self) -> Result<FfiDashboardSnapshot, FfiError> {
        let guard = self.lock_inner()?;
        let snapshot = guard
            .db()?
            .load_dashboard_snapshot_for_date(today_local())
            .map_err(FfiError::storage)?;
        Ok(dashboard_snapshot_to_ffi(&snapshot))
    }

    /// Returns a summary of the currently active synced Anki deck, or `None` before pairing/syncing.
    pub fn get_active_deck_summary(&self) -> Result<Option<FfiActiveDeckSummary>, FfiError> {
        let guard = self.lock_inner()?;
        let workspace = guard
            .db()?
            .load_deck_workspace_metadata()
            .map_err(FfiError::storage)?;
        let Some(active) = workspace.active_deck else {
            return Ok(None);
        };
        let all_cards = guard
            .db()?
            .load_imported_cards(&active.deck_name)
            .map_err(FfiError::storage)?;
        let excluded = workspace.excluded_card_ids.get(&active.deck_name);
        let active_cards = all_cards
            .iter()
            .filter(|c| !excluded.is_some_and(|set| set.contains(&c.card_id)))
            .count();

        Ok(Some(FfiActiveDeckSummary {
            deck_name: active.deck_name,
            total_cards: u32::try_from(all_cards.len()).unwrap_or(u32::MAX),
            active_cards: u32::try_from(active_cards).unwrap_or(u32::MAX),
            last_synced_iso: active.last_synced_at.map(|ts| ts.to_rfc3339()),
        }))
    }

    /// Generates Today's Adaptive Lesson from the learner's skill profile and synced deck.
    pub fn generate_today_lesson(&self) -> Result<Option<FfiDailyLessonPlan>, FfiError> {
        let mut guard = self.lock_inner()?;
        let (deck_opt, cards) = guard.load_active_deck_cards()?;
        let Some(deck_name) = deck_opt else {
            return Ok(None);
        };
        if cards.is_empty() {
            return Ok(None);
        }
        let corpus = guard.load_or_build_corpus(&deck_name, &cards)?;
        let profile = guard.db()?.load_skill_profile().map_err(FfiError::storage)?;
        let plan = generate_daily_lesson(today_local(), &profile, &corpus, &cards);
        if plan.blocks.is_empty() {
            return Ok(None);
        }
        Ok(Some(daily_lesson_to_ffi(&plan)))
    }

    /// Generates an on-demand Focused Practice lesson for `kind`.
    pub fn generate_focused_lesson(
        &self,
        kind: FfiFocusedPracticeKind,
    ) -> Result<Option<FfiDailyLessonPlan>, FfiError> {
        let mut guard = self.lock_inner()?;
        let (deck_opt, cards) = guard.load_active_deck_cards()?;
        let Some(deck_name) = deck_opt else {
            return Ok(None);
        };
        if cards.is_empty() {
            return Ok(None);
        }
        let corpus = guard.load_or_build_corpus(&deck_name, &cards)?;
        let profile = guard.db()?.load_skill_profile().map_err(FfiError::storage)?;
        let core_kind = focused_from_ffi(kind);
        let weakest = if core_kind == FocusedPracticeKind::WeakestKana {
            let stats = guard.db()?.list_all_kana_stats().map_err(FfiError::storage)?;
            weakest_kana_from_stats(&stats, 5)
        } else {
            Vec::new()
        };
        let plan = generate_focused_practice_lesson(
            today_local(),
            core_kind,
            &profile,
            &corpus,
            &cards,
            &weakest,
        );
        if plan.blocks.is_empty() {
            return Ok(None);
        }
        Ok(Some(daily_lesson_to_ffi(&plan)))
    }

    /// Generates the optional 4-item Stage 1 Placement Check to unlock speaking early.
    pub fn generate_placement_check(&self) -> Result<Option<FfiDailyLessonPlan>, FfiError> {
        let mut guard = self.lock_inner()?;
        let (deck_opt, cards) = guard.load_active_deck_cards()?;
        let Some(deck_name) = deck_opt else {
            return Ok(None);
        };
        if cards.is_empty() {
            return Ok(None);
        }
        let corpus = guard.load_or_build_corpus(&deck_name, &cards)?;
        let items: Vec<LessonItem> = generate_placement_check(&corpus, &cards);
        if items.is_empty() {
            return Ok(None);
        }
        let profile = guard.db()?.load_skill_profile().map_err(FfiError::storage)?;
        let plan = DailyLessonPlan {
            date: today_local(),
            focus_skill: SkillKey::PerceptionAtamadaka,
            focus_label: "Placement Check".to_string(),
            perception_unlocked: profile.is_production_unlocked(),
            sentence_length_ceiling: profile.sentence_length_ceiling,
            blocks: vec![LessonBlock {
                kind: LessonBlockKind::PerceptionDrill,
                title: "Placement Check".to_string(),
                subtitle: "Get at least 3 of 4 right to jump straight to speaking practice."
                    .to_string(),
                grading_state: LessonGradingState::Graded,
                micro_lesson_id: None,
                items,
            }],
        };
        Ok(Some(daily_lesson_to_ffi(&plan)))
    }

    /// Decodes, optionally slices, and prepares mono PCM for a lesson item's native reference audio.
    pub fn load_item_reference_audio(
        &self,
        card_id: i64,
        is_sentence: bool,
        slice_start_ms: Option<f32>,
        slice_end_ms: Option<f32>,
        slow_075x: bool,
    ) -> Result<FfiDecodedAudioChunk, FfiError> {
        let mut guard = self.lock_inner()?;
        let card = guard.find_card_by_id(card_id)?;
        let decoded = guard.load_card_audio(&card, is_sentence, slice_start_ms, slice_end_ms)?;
        let (samples, sample_rate) =
            prepare_playback_pcm(&decoded, slow_075x).map_err(FfiError::audio)?;
        let duration_ms = ((samples.len() as u64).saturating_mul(1000)
            / u64::from(sample_rate.max(1))) as u32;
        Ok(FfiDecodedAudioChunk {
            samples,
            sample_rate,
            duration_ms,
        })
    }

    /// Decodes and prepares mono PCM for a Learn tab deck audio example.
    pub fn load_example_audio(
        &self,
        card_id: i64,
        use_sentence: bool,
        slow_075x: bool,
    ) -> Result<FfiDecodedAudioChunk, FfiError> {
        self.load_item_reference_audio(card_id, use_sentence, None, None, slow_075x)
    }

    /// Records a graded Pitch Listening answer and returns the refreshed Dashboard snapshot.
    pub fn record_listening_answer(
        &self,
        card_id: i64,
        skill_key: String,
        correct: bool,
        is_placement: bool,
    ) -> Result<FfiDashboardSnapshot, FfiError> {
        let mut guard = self.lock_inner()?;
        if !is_placement {
            let skill = SkillKey::from_db_key(&skill_key)
                .unwrap_or(SkillKey::PerceptionAtamadaka);
            let score = if correct { 100.0 } else { 0.0 };
            let _ = guard
                .db_mut()?
                .record_skill_attempt(skill, score, correct)
                .map_err(FfiError::storage)?;
            if let Some(deck_name) = guard
                .db()?
                .load_deck_workspace_metadata()
                .map_err(FfiError::storage)?
                .active_deck
                .map(|d| d.deck_name)
            {
                let _ = guard
                    .db_mut()?
                    .mark_byor_exemplars_practiced(&deck_name, &[card_id]);
            }
        }
        let snapshot = guard
            .db()?
            .load_dashboard_snapshot_for_date(today_local())
            .map_err(FfiError::storage)?;
        Ok(dashboard_snapshot_to_ffi(&snapshot))
    }

    /// Evaluates a recorded 16 kHz mono speaking take against canonical G2P and native reference audio.
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_speaking_take(
        &self,
        card_id: i64,
        is_sentence: bool,
        slice_start_ms: Option<f32>,
        slice_end_ms: Option<f32>,
        user_pcm_16khz: Vec<f32>,
        is_warmup: bool,
        skill_key: String,
        include_ab_replay: bool,
    ) -> Result<FfiSpeakingEvaluation, FfiError> {
        if user_pcm_16khz.is_empty() {
            return Err(FfiError::audio(
                "Couldn't hear speech — try speaking a little louder.",
            ));
        }

        let mut guard = self.lock_inner()?;
        let card = guard.find_card_by_id(card_id)?;
        let clip = if is_sentence {
            PracticeTargetClip::Sentence
        } else {
            PracticeTargetClip::Word
        };
        let reference = guard
            .load_card_audio(&card, is_sentence, slice_start_ms, slice_end_ms)
            .ok();
        let scorer = guard.ensure_scorer_loaded();
        let scored_audio = DecodedAudio {
            samples: user_pcm_16khz.clone(),
            sample_rate: 16_000,
            channels: 1,
        };
        let duration_ms = scored_audio.duration_ms().max(1);
        let mode = if scorer.is_some() {
            PracticeMode::CombinedShadowing
        } else {
            PracticeMode::PitchAccent
        };

        let resolution = resolve_card_mora_target(&card, clip);
        let mut ref_alignment = match (&resolution, scorer.as_deref(), reference.as_ref()) {
            (
                MoraTargetResolution::Ready {
                    kana,
                    is_sentence,
                    canonical,
                },
                Some(active_scorer),
                Some(ref_buf),
            ) => {
                let spans = if let Some(c) = canonical.as_ref() {
                    active_scorer.align_canonical_morae(c, ref_buf, *is_sentence)
                } else {
                    active_scorer.align_morae(kana, ref_buf, *is_sentence)
                };
                spans
                    .ok()
                    .flatten()
                    .map(|mora_spans| kotodama_core::models::ReferenceMoraAlignment {
                        mora_spans,
                        derived_mora_units: None,
                    })
            }
            _ => None,
        };

        if matches!(
            resolution,
            MoraTargetResolution::DeriveFromReferenceAudio { .. }
        ) && let (Some(active_scorer), Some(ref_buf)) = (scorer.as_deref(), reference.as_ref())
        {
            ref_alignment = active_scorer
                .derive_reference_mora_target(ref_buf)
                .ok()
                .flatten();
        }

        let reference_units = ref_alignment
            .as_ref()
            .and_then(|a| a.derived_mora_units.clone())
            .filter(|u| !u.is_empty());

        let mora_evaluation = match mode {
            PracticeMode::MoraPurity | PracticeMode::CombinedShadowing => {
                let active_scorer = scorer.as_deref().ok_or_else(|| FfiError::ModelNotReady {
                    detail: "Japanese speech model is not downloaded yet.".to_string(),
                })?;
                match &resolution {
                    MoraTargetResolution::Ready {
                        kana,
                        is_sentence,
                        canonical,
                    } => {
                        let req = kotodama_core::models::MoraScoreRequest {
                            target_kana_sequence: kana.clone(),
                            is_sentence: *is_sentence,
                            target_mora_units: None,
                            canonical_utterance: canonical.clone(),
                            user_audio: scored_audio.clone(),
                        };
                        Some(
                            active_scorer
                                .score_morae_dual_target(&req, reference_units.as_deref())
                                .map_err(FfiError::audio)?,
                        )
                    }
                    MoraTargetResolution::DeriveFromReferenceAudio { .. } => {
                        let units = reference_units.as_ref().ok_or_else(|| {
                            FfiError::audio("Could not derive target morae from reference audio.")
                        })?;
                        let kana_seq: String = units.iter().map(|u| u.label.as_str()).collect();
                        Some(
                            active_scorer
                                .score_morae(&kotodama_core::models::MoraScoreRequest {
                                    target_kana_sequence: kana_seq,
                                    is_sentence: true,
                                    target_mora_units: Some(units.clone()),
                                    canonical_utterance: None,
                                    user_audio: scored_audio.clone(),
                                })
                                .map_err(FfiError::audio)?,
                        )
                    }
                }
            }
            PracticeMode::PitchAccent => None,
        };

        let pitch_analysis = match reference.as_ref() {
            Some(ref_buf) => {
                let cfg = PitchExtractionConfig::default();
                if let (Some(active_scorer), Some(ref_align)) =
                    (scorer.as_deref(), ref_alignment.as_ref())
                {
                    let user_spans = mora_evaluation
                        .as_ref()
                        .map(|m| m.mora_spans.clone())
                        .filter(|s| !s.is_empty())
                        .or_else(|| {
                            ref_align
                                .derived_mora_units
                                .as_deref()
                                .and_then(|units| {
                                    active_scorer
                                        .align_derived_morae(units, &scored_audio, true)
                                        .ok()
                                        .flatten()
                                })
                        });
                    let canonical_ref = match &resolution {
                        MoraTargetResolution::Ready { canonical, .. } => canonical.as_ref(),
                        MoraTargetResolution::DeriveFromReferenceAudio { .. } => None,
                    };
                    Some(
                        pitch::score_pitch_with_canonical_mora_alignment(
                            ref_buf,
                            &scored_audio,
                            &cfg,
                            Some(&ref_align.mora_spans),
                            user_spans.as_deref(),
                            canonical_ref,
                        )
                        .map_err(FfiError::audio)?,
                    )
                } else {
                    Some(pitch::score_pitch(ref_buf, &scored_audio, &cfg).map_err(FfiError::audio)?)
                }
            }
            None => None,
        };

        let effective_mode = match (&mora_evaluation, &pitch_analysis) {
            (Some(_), Some(_)) => PracticeMode::CombinedShadowing,
            (Some(_), None) => PracticeMode::MoraPurity,
            (None, Some(_)) => PracticeMode::PitchAccent,
            (None, None) => {
                return Err(FfiError::audio(
                    "Reference audio is missing for this item; sync audio from Desktop first.",
                ));
            }
        };

        let breakdown = combine_practice_score(
            effective_mode,
            mora_evaluation
                .as_ref()
                .map(|m| m.mora_accuracy_percent),
            pitch_analysis.as_ref().map(|p| p.pitch_error_percent),
            &guard.settings.score_thresholds,
        )
        .map_err(FfiError::audio)?;

        let canonical_for_cues = match &resolution {
            MoraTargetResolution::Ready { canonical, .. } => canonical.as_ref(),
            MoraTargetResolution::DeriveFromReferenceAudio { .. } => None,
        };
        let spans = mora_evaluation
            .as_ref()
            .map(|m| m.mora_spans.as_slice())
            .unwrap_or(&[]);
        let rhythm = (!spans.is_empty()).then(|| evaluate_mora_rhythm(spans, canonical_for_cues));
        let loudness = canonical_for_cues.and_then(|canon| {
            pitch_analysis
                .as_ref()
                .and_then(|p| p.mora_pitch.as_ref())
                .filter(|_| spans.len() == canon.morae.len())
                .map(|mp| detect_rms_loudness_spikes(&scored_audio, spans, &mp.morae))
        });
        let coaching_cues = if let Some(canon) = canonical_for_cues {
            generate_pattern_coaching_cues(
                canon,
                pitch_analysis.as_ref().and_then(|p| p.mora_pitch.as_ref()),
                rhythm.as_ref(),
                loudness.as_ref(),
            )
        } else {
            Vec::new()
        };

        let now = Utc::now();
        let eval_result = kotodama_core::models::PracticeEvaluationResult {
            card_id,
            mode: effective_mode,
            mora_evaluation,
            pitch_analysis,
            breakdown,
            duration_ms,
            evaluated_at: now,
            coaching_cues,
        };

        let score_pct = eval_result.breakdown.combined_score_percent;
        let passed = score_pct >= 70.0;

        if !is_warmup {
            let skill = SkillKey::from_db_key(&skill_key).unwrap_or(SkillKey::ProductionHeiban);
            let _ = guard
                .db_mut()?
                .record_skill_attempt(skill, score_pct, passed)
                .map_err(FfiError::storage)?;
            if is_sentence {
                let _ = guard
                    .db_mut()?
                    .record_sentence_ceiling_score(score_pct)
                    .map_err(FfiError::storage)?;
            }
            let _ = guard
                .db_mut()?
                .mark_byor_exemplars_practiced(&card.deck_name, &[card_id]);

            let mora_attempts: Vec<MoraAttempt> = eval_result
                .mora_evaluation
                .as_ref()
                .map(|m| {
                    m.attempts
                        .iter()
                        .map(|j| MoraAttempt::from_judgement(j, card_id, now))
                        .collect()
                })
                .unwrap_or_default();

            let review_entry = ReviewLogEntry {
                id: None,
                event_id: None,
                device_id: None,
                card_id,
                deck_name: card.deck_name.clone(),
                word: card.word.clone(),
                kana: card.kana.clone(),
                practice_mode: eval_result.mode,
                mora_accuracy_percent: eval_result.breakdown.mora_accuracy_percent,
                pitch_error_percent: eval_result.breakdown.pitch_error_percent,
                dtw_distance: eval_result
                    .pitch_analysis
                    .as_ref()
                    .map(|p| p.dtw_distance),
                combined_score_percent: score_pct,
                recommended_rating: eval_result.breakdown.recommended_rating,
                applied_rating: eval_result.breakdown.recommended_rating,
                was_manual_override: false,
                duration_ms,
                reviewed_at: now,
            };
            let _ = guard
                .db_mut()?
                .record_speaking_drill_analytics(&review_entry, &mora_attempts)
                .map_err(FfiError::storage)?;
        }

        let want_ab = include_ab_replay || (!passed && guard.mobile_prefs.auto_play_ab_on_miss);
        let ab_replay_audio = if want_ab && let Some(ref_buf) = reference.as_ref() {
            let native_mono = ref_buf.to_mono();
            if let Ok(native_16k) = dsp::resample_mono(&native_mono, ref_buf.sample_rate, 16_000) {
                let samples = build_ab_playback_pcm(&native_16k, &user_pcm_16khz, 300);
                let ab_ms = ((samples.len() as u64).saturating_mul(1000) / 16_000) as u32;
                Some(FfiDecodedAudioChunk {
                    samples,
                    sample_rate: 16_000,
                    duration_ms: ab_ms,
                })
            } else {
                None
            }
        } else {
            None
        };

        let rhythm_issues = rhythm.as_ref().map(|r| r.issues.as_slice()).unwrap_or(&[]);
        let rhythm_ratios = rhythm
            .as_ref()
            .map(|r| r.per_mora_ratios.as_slice())
            .unwrap_or(&[]);
        let loudness_warning = loudness
            .as_ref()
            .filter(|l| l.loudness_spike_detected)
            .and_then(|l| l.coaching_cue.clone());

        Ok(speaking_eval_to_ffi(
            &eval_result,
            ab_replay_audio,
            rhythm_issues,
            rhythm_ratios,
            loudness_warning,
        ))
    }

    /// Records completion of an adaptive lesson (or Placement Check pass) and returns the Dashboard snapshot.
    pub fn complete_daily_lesson(
        &self,
        minutes_spent: u32,
        is_placement_check: bool,
        placement_passed: bool,
    ) -> Result<FfiDashboardSnapshot, FfiError> {
        let mut guard = self.lock_inner()?;
        if is_placement_check {
            if placement_passed {
                let _ = guard
                    .db_mut()?
                    .set_placement_tested_out(true)
                    .map_err(FfiError::storage)?;
            }
        } else {
            let _ = guard
                .db_mut()?
                .record_completed_daily_lesson(today_local(), minutes_spent)
                .map_err(FfiError::storage)?;
        }
        let snapshot = guard
            .db()?
            .load_dashboard_snapshot_for_date(today_local())
            .map_err(FfiError::storage)?;
        Ok(dashboard_snapshot_to_ffi(&snapshot))
    }

    /// Returns all 6 built-in Japanese phonetics micro-lessons with pitch-shape diagrams.
    pub fn list_micro_lessons(&self) -> Vec<FfiMicroLesson> {
        all_micro_lessons()
            .iter()
            .map(micro_lesson_to_ffi)
            .collect()
    }

    /// Returns the 106-entry Mora Pronunciation Chart (filtered by `category` when provided).
    pub fn list_mora_chart(&self, category: Option<FfiMoraChartCategory>) -> Vec<FfiMoraChartEntry> {
        match category {
            Some(cat) => mora_entries_by_category(mora_category_from_ffi(cat))
                .into_iter()
                .map(mora_entry_to_ffi)
                .collect(),
            None => all_mora_entries()
                .iter()
                .map(mora_entry_to_ffi)
                .collect(),
        }
    }

    /// Finds playable deck examples matching `lesson_id`.
    pub fn find_deck_examples_for_lesson(
        &self,
        lesson_id: String,
        limit: u32,
    ) -> Result<Vec<FfiDeckAudioExample>, FfiError> {
        let Some(lesson) = find_micro_lesson(&lesson_id) else {
            return Ok(Vec::new());
        };
        let guard = self.lock_inner()?;
        let (_, cards) = guard.load_active_deck_cards()?;
        Ok(find_deck_examples_for_lesson(&cards, lesson, limit as usize)
            .iter()
            .map(deck_example_to_ffi)
            .collect())
    }

    /// Finds playable deck examples matching `kana`.
    pub fn find_deck_examples_for_mora(
        &self,
        kana: String,
        limit: u32,
    ) -> Result<Vec<FfiDeckAudioExample>, FfiError> {
        let guard = self.lock_inner()?;
        let (_, cards) = guard.load_active_deck_cards()?;
        Ok(find_deck_examples_for_mora(&cards, &kana, limit as usize)
            .iter()
            .map(deck_example_to_ffi)
            .collect())
    }

    /// Returns the current persisted application and microphone settings.
    pub fn get_settings(&self) -> Result<FfiAppSettings, FfiError> {
        let guard = self.lock_inner()?;
        let daily_goal_lessons = match guard.settings.daily_goal {
            DailyGoal::Lessons(n) => n.max(1),
            _ => 1,
        };
        Ok(FfiAppSettings {
            theme_mode: theme_to_ffi(guard.settings.theme_preference),
            mic_input_gain: guard.settings.mic_input_gain,
            vad_rms_threshold: guard.settings.vad_rms_threshold,
            vad_silence_ms: guard.settings.vad_silence_ms,
            auto_play_ab_on_miss: guard.mobile_prefs.auto_play_ab_on_miss,
            daily_goal_lessons,
            playback_slow_default: guard.mobile_prefs.playback_slow_default,
            blind_mode: guard.settings.blind_mode,
        })
    }

    /// Persists updated application and microphone settings locally.
    pub fn update_settings(&self, updated: FfiAppSettings) -> Result<FfiAppSettings, FfiError> {
        let mut guard = self.lock_inner()?;
        guard.settings.theme_preference = theme_from_ffi(updated.theme_mode);
        guard.settings.mic_input_gain = if updated.mic_input_gain.is_finite() {
            updated.mic_input_gain.clamp(0.25, 3.0)
        } else {
            1.0
        };
        guard.settings.vad_rms_threshold = if updated.vad_rms_threshold.is_finite() {
            updated.vad_rms_threshold.clamp(0.005, 0.15)
        } else {
            0.025
        };
        guard.settings.vad_silence_ms = updated.vad_silence_ms.clamp(300, 3000);
        guard.settings.daily_goal = DailyGoal::Lessons(updated.daily_goal_lessons.clamp(1, 10));
        guard.settings.blind_mode = updated.blind_mode;
        guard.mobile_prefs.auto_play_ab_on_miss = updated.auto_play_ab_on_miss;
        guard.mobile_prefs.playback_slow_default = updated.playback_slow_default;

        save_settings(&guard.settings_path, &guard.settings).map_err(FfiError::storage)?;
        save_mobile_prefs(&guard.mobile_prefs_path, &guard.mobile_prefs)?;
        drop(guard);
        self.get_settings()
    }

    /// Resets streaks, skill profile, and practice history while keeping the synced deck.
    pub fn reset_progress(&self) -> Result<FfiDashboardSnapshot, FfiError> {
        let mut guard = self.lock_inner()?;
        let goal = guard.settings.daily_goal;
        let _ = guard
            .db_mut()?
            .reset_all_progress(goal)
            .map_err(FfiError::storage)?;
        let snapshot = guard
            .db()?
            .load_dashboard_snapshot_for_date(today_local())
            .map_err(FfiError::storage)?;
        Ok(dashboard_snapshot_to_ffi(&snapshot))
    }

    /// Deletes all local databases, settings, pairing info, and cached deck audio (and optionally models).
    pub fn factory_reset(&self, delete_models: bool) -> Result<(), FfiError> {
        let mut guard = self.lock_inner()?;
        if delete_models {
            guard.scorer = None;
            let _ = delete_cached_model(&guard.models_dir);
        }
        let reset_paths = FactoryResetPaths {
            db_path: Some(guard.db_path.clone()),
            settings_path: Some(guard.settings_path.clone()),
            deck_config_path: None,
            models_dir: delete_models.then(|| guard.models_dir.clone()),
        };
        if guard.pairing_path.is_file() {
            let _ = fs::remove_file(&guard.pairing_path);
        }
        if guard.mobile_prefs_path.is_file() {
            let _ = fs::remove_file(&guard.mobile_prefs_path);
        }
        if guard.audio_cache_dir.is_dir() {
            let _ = fs::remove_dir_all(&guard.audio_cache_dir);
        }

        // Drop the SQLite handle before unlinking kotodama.db (required on Windows).
        guard.db = None;
        let reset_result =
            execute_factory_reset(&reset_paths, delete_models).map_err(FfiError::storage);

        if let Err(err) = fs::create_dir_all(&guard.audio_cache_dir).map_err(FfiError::storage) {
            reset_result?;
            return Err(err);
        }
        if !delete_models
            && let Err(err) = fs::create_dir_all(&guard.models_dir).map_err(FfiError::storage)
        {
            reset_result?;
            return Err(err);
        }
        match KotodamaDb::open(&guard.db_path).map_err(FfiError::storage) {
            Ok(db) => {
                guard.db = Some(db);
                reset_result?;
            }
            Err(open_err) => {
                reset_result?;
                return Err(open_err);
            }
        }
        guard.settings = AppSettings::default();
        guard.mobile_prefs = MobilePrefs::default();
        Ok(())
    }

    /// Exports all practice logs and kana stats as a JSON file at `output_path`.
    pub fn export_progress_json(&self, output_path: String) -> Result<String, FfiError> {
        let guard = self.lock_inner()?;
        let path = PathBuf::from(output_path.trim());
        let _ = export_db_to_json(guard.db()?, &path).map_err(FfiError::storage)?;
        Ok(path.display().to_string())
    }

    /// Exports CSV reports into `output_dir` and returns the written file paths.
    pub fn export_progress_csv(&self, output_dir: String) -> Result<Vec<String>, FfiError> {
        let guard = self.lock_inner()?;
        let dir = PathBuf::from(output_dir.trim());
        let report = export_db_to_csv_directory(guard.db()?, &dir).map_err(FfiError::storage)?;
        Ok(vec![
            report.reviews_path.display().to_string(),
            report.kana_confusion_path.display().to_string(),
            report.pitch_errors_path.display().to_string(),
        ])
    }

    /// Returns the currently paired Kotodama Desktop host, if any.
    pub fn get_paired_host(&self) -> Result<Option<FfiPairedHostInfo>, FfiError> {
        let guard = self.lock_inner()?;
        Ok(load_pairing_state(&guard.pairing_path)?.map(|s| s.to_ffi()))
    }

    /// Pairs this mobile device using scanned QR JSON text from Kotodama Desktop.
    pub fn pair_with_qr_json(
        &self,
        qr_json: String,
        device_name: String,
    ) -> Result<FfiPairedHostInfo, FfiError> {
        let info = parse_qr_payload(&qr_json)?;
        let base_url = format_base_url(&info.host, info.port)?;
        let guard = self.lock_inner()?;
        pair_with_desktop(
            guard.db()?,
            &guard.pairing_path,
            &base_url,
            &info.token,
            &device_name,
        )
    }

    /// Pairs this mobile device using manually entered Desktop host, port, and one-time token.
    pub fn pair_manual(
        &self,
        host: String,
        port: u16,
        token: String,
        device_name: String,
    ) -> Result<FfiPairedHostInfo, FfiError> {
        let base_url = format_base_url(&host, port)?;
        let guard = self.lock_inner()?;
        pair_with_desktop(
            guard.db()?,
            &guard.pairing_path,
            &base_url,
            &token,
            &device_name,
        )
    }

    /// Clears the saved Kotodama Desktop pairing credentials on this device.
    pub fn unpair_host(&self) -> Result<(), FfiError> {
        let guard = self.lock_inner()?;
        if guard.pairing_path.is_file() {
            fs::remove_file(&guard.pairing_path).map_err(FfiError::storage)?;
        }
        Ok(())
    }

    /// Performs a full bidirectional WiFi sync with the paired Kotodama Desktop host.
    pub fn sync_with_host(&self) -> Result<FfiSyncSummary, FfiError> {
        let mut guard = self.lock_inner()?;
        let pairing_path = guard.pairing_path.clone();
        let audio_cache_dir = guard.audio_cache_dir.clone();
        run_full_sync(guard.db_mut()?, &pairing_path, &audio_cache_dir)
    }
}

impl KotodamaEngine {
    fn lock_inner(&self) -> Result<std::sync::MutexGuard<'_, EngineInner>, FfiError> {
        self.inner.lock().map_err(|_| FfiError::Internal {
            detail: "Kotodama engine lock was poisoned.".to_string(),
        })
    }
}

fn load_mobile_prefs(path: &Path) -> Result<MobilePrefs, FfiError> {
    if !path.is_file() {
        return Ok(MobilePrefs::default());
    }
    let raw = fs::read_to_string(path).map_err(FfiError::storage)?;
    serde_json::from_str(&raw).map_err(FfiError::storage)
}

fn save_mobile_prefs(path: &Path, prefs: &MobilePrefs) -> Result<(), FfiError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(FfiError::storage)?;
    }
    let json = serde_json::to_string_pretty(prefs).map_err(FfiError::storage)?;
    fs::write(path, json).map_err(FfiError::storage)
}
