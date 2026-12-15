// SPDX-License-Identifier: MPL-2.0

use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use super::anki::AnkiCard;
use super::scoring::{CanonicalUtterance, PronunciationHazard};
use super::PracticeTargetClip;

/// Canonical Tokyo Japanese pitch-accent pattern classification for BYOR indexing and drills.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PitchPatternKind {
    /// Flat `[0]` pattern (`L-H-H...`, no drop, stays High onto particles).
    Heiban,
    /// Head-high `[1]` pattern (`H-L-L...`, drops immediately after mora 1).
    Atamadaka,
    /// Mid-word `[2..n-1]` pattern (`L-H...-L...`, drops inside the word).
    Nakadaka,
    /// Tail-high `[n]` pattern (`L-H...H`, drops onto an attached particle).
    Odaka,
    /// Compound or multi-phrase utterance with more than one accent phrase.
    MultiPhrase,
}

impl PitchPatternKind {
    /// Classifies a canonical `jpreprocess` utterance into a [`PitchPatternKind`].
    pub fn from_canonical_utterance(utterance: &CanonicalUtterance) -> Self {
        if utterance.accent_phrase_count > 1 {
            return Self::MultiPhrase;
        }
        let mora_count = utterance.morae.len();
        if mora_count == 0 {
            return Self::Heiban;
        }
        match utterance.morae.iter().position(|m| m.is_accent_nucleus) {
            None => Self::Heiban,
            Some(0) => Self::Atamadaka,
            Some(idx) if idx + 1 >= mora_count => Self::Odaka,
            Some(_) => Self::Nakadaka,
        }
    }

    /// Returns the canonical database string representation.
    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::Heiban => "Heiban",
            Self::Atamadaka => "Atamadaka",
            Self::Nakadaka => "Nakadaka",
            Self::Odaka => "Odaka",
            Self::MultiPhrase => "MultiPhrase",
        }
    }

    /// Parses a [`PitchPatternKind`] from its database string representation.
    pub fn from_db_str(raw: &str) -> Option<Self> {
        match raw.trim() {
            "Heiban" => Some(Self::Heiban),
            "Atamadaka" => Some(Self::Atamadaka),
            "Nakadaka" => Some(Self::Nakadaka),
            "Odaka" => Some(Self::Odaka),
            "MultiPhrase" => Some(Self::MultiPhrase),
            _ => None,
        }
    }

    /// Human-readable label for UI badges and lesson headers.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Heiban => "Heiban (Flat)",
            Self::Atamadaka => "Atamadaka (Head-High)",
            Self::Nakadaka => "Nakadaka (Mid-Drop)",
            Self::Odaka => "Odaka (Tail-High)",
            Self::MultiPhrase => "Multi-Phrase",
        }
    }

    /// Listening quiz choice label across all four Tokyo pitch patterns.
    pub const fn perception_label(self, is_particle_phrase: bool) -> &'static str {
        match self {
            Self::Heiban if is_particle_phrase => "Heiban · Stays high on particle (L→H→H)",
            Self::Heiban => "Heiban · Rises and stays high (L→H)",
            Self::Atamadaka => "Atamadaka · Drops after mora 1 (H→L)",
            Self::Nakadaka => "Nakadaka · Drops mid-word (L→H→L)",
            Self::Odaka if is_particle_phrase => "Odaka · Drops onto particle (L→H→L)",
            Self::Odaka => "Odaka · Tail-high before particle drop",
            Self::MultiPhrase => "Multi-Phrase",
        }
    }
}

/// Three progressive stages on Kotodama's learner path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LearningStage {
    /// Stage 1: learn to hear Tokyo pitch shapes before speaking drills.
    PitchListening,
    /// Stage 2: practice word pitch patterns and mora rhythm hazards.
    WordPronunciation,
    /// Stage 3: shadow natural sentences scaled to comfortable length.
    SentenceShadowing,
}

impl LearningStage {
    /// Ordered list of all three stages on the Learning Path.
    pub const ALL: [Self; 3] = [
        Self::PitchListening,
        Self::WordPronunciation,
        Self::SentenceShadowing,
    ];

    /// One-based stage number (`1`, `2`, or `3`).
    pub const fn number(self) -> u8 {
        match self {
            Self::PitchListening => 1,
            Self::WordPronunciation => 2,
            Self::SentenceShadowing => 3,
        }
    }

    /// Plain-English stage title for the Learning Path bar.
    pub const fn title(self) -> &'static str {
        match self {
            Self::PitchListening => "Pitch Listening",
            Self::WordPronunciation => "Word Pronunciation",
            Self::SentenceShadowing => "Sentence Shadowing",
        }
    }

    /// Short plain-English description of what this stage focuses on.
    pub const fn description(self) -> &'static str {
        match self {
            Self::PitchListening => "Train your ear to tell pitch patterns apart",
            Self::WordPronunciation => "Speak blocked words by pattern and rhythm",
            Self::SentenceShadowing => "Shadow natural sentences at your pace",
        }
    }
}

/// On-demand focused drill categories outside the main daily lesson.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FocusedPracticeKind {
    /// Contrasting pitch-shape listening practice with recordings from your deck.
    PitchListening,
    /// Continuous word speaking drill cycling across deck pitch patterns.
    PitchAccent,
    /// Rhythm drills targeting doubled consonants (`っ`), long vowels, and tricky morae.
    MoraRhythm,
    /// Sentence shadowing matched to your comfortable sentence length.
    SentenceShadowing,
    /// Targeted speaking drills on the kana you miss most often.
    WeakestKana,
}

impl FocusedPracticeKind {
    /// Ordered list of all on-demand focused practice drills.
    pub const ALL: [Self; 5] = [
        Self::PitchListening,
        Self::PitchAccent,
        Self::MoraRhythm,
        Self::SentenceShadowing,
        Self::WeakestKana,
    ];

    /// Plain-English button label for the Practice Lobby.
    pub const fn label(self) -> &'static str {
        match self {
            Self::PitchListening => "Pitch Listening",
            Self::PitchAccent => "Pitch Accent",
            Self::MoraRhythm => "Mora Rhythm",
            Self::SentenceShadowing => "Sentence Shadowing",
            Self::WeakestKana => "Weakest Kana",
        }
    }

    /// Short plain-English description for the Focused Practice card.
    pub const fn description(self) -> &'static str {
        match self {
            Self::PitchListening => "Contrast pitch patterns by ear",
            Self::PitchAccent => "Speak words across all pitch patterns",
            Self::MoraRhythm => "Drill っ, long vowels, and tricky beats",
            Self::SentenceShadowing => "Shadow sentences at your length",
            Self::WeakestKana => "Target your lowest-scoring sounds",
        }
    }
}

/// High-level skill category displayed on the Dashboard skill mastery bars.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SkillCategory {
    /// Ear-first pitch-shape and durational contrast perception.
    Perception,
    /// Pitch pattern production (`Atamadaka`, `Nakadaka`, `Heiban`, `Odaka`, heavy-initial).
    PitchProduction,
    /// Mora clarity, phonetic hazards (`っ`, long vowels, tricky morae), duration & loudness control.
    MoraRhythm,
}

impl SkillCategory {
    /// Human-readable category label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Perception => "Pitch Listening",
            Self::PitchProduction => "Pitch Patterns",
            Self::MoraRhythm => "Mora Rhythm",
        }
    }
}

/// Individual tracked skill in the Learner Skill Profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum SkillKey {
    /// Isolated-word *Atamadaka* `[1]` perception.
    PerceptionAtamadaka,
    /// Isolated-word *Nakadaka* `[2..n-1]` perception.
    PerceptionNakadaka,
    /// Isolated-word collapsed *Heiban / Odaka* perception.
    PerceptionFlatIsolated,
    /// Particle-phrase *Heiban* vs. *Odaka* perception.
    PerceptionHeibanVsOdakaParticle,
    /// Geminate (`っ`) and long-vowel (`ー`) durational contrast perception.
    PerceptionDurationContrast,
    /// Production of *Heiban* `[0]` words.
    ProductionHeiban,
    /// Production of heavy-initial *Heiban* words (e.g., `とうきょう`, `しんぶん`).
    ProductionHeavyInitialHeiban,
    /// Production of *Atamadaka* `[1]` words.
    ProductionAtamadaka,
    /// Production of *Nakadaka* `[2..n-1]` words.
    ProductionNakadaka,
    /// Production of *Odaka* `[n]` words/phrases.
    ProductionOdaka,
    /// Production accuracy on a specific [`PronunciationHazard`].
    RhythmHazard(PronunciationHazard),
    /// Mora duration isochrony accuracy (`っ` / long-vowel ratio).
    RhythmDurationAccuracy,
    /// Pitch-without-loudness control (avoiding English-style stress spikes).
    RhythmLoudnessVsPitchControl,
}

impl SkillKey {
    /// Ordered list of all perception skills.
    pub const PERCEPTION_SKILLS: [Self; 5] = [
        Self::PerceptionAtamadaka,
        Self::PerceptionNakadaka,
        Self::PerceptionFlatIsolated,
        Self::PerceptionHeibanVsOdakaParticle,
        Self::PerceptionDurationContrast,
    ];

    /// Ordered list of all pitch production skills.
    pub const PITCH_PRODUCTION_SKILLS: [Self; 5] = [
        Self::ProductionHeiban,
        Self::ProductionHeavyInitialHeiban,
        Self::ProductionAtamadaka,
        Self::ProductionNakadaka,
        Self::ProductionOdaka,
    ];

    /// Ordered list of all mora rhythm and hazard skills.
    pub const MORA_RHYTHM_SKILLS: [Self; 7] = [
        Self::RhythmHazard(PronunciationHazard::Sokuon),
        Self::RhythmHazard(PronunciationHazard::LongVowel),
        Self::RhythmHazard(PronunciationHazard::TrickyMora),
        Self::RhythmHazard(PronunciationHazard::MultiMoraPitch),
        Self::RhythmHazard(PronunciationHazard::MinimalPair),
        Self::RhythmDurationAccuracy,
        Self::RhythmLoudnessVsPitchControl,
    ];

    /// Returns all 17 tracked skills in canonical curriculum order.
    pub fn all_tracked() -> Vec<Self> {
        let mut all = Vec::with_capacity(17);
        all.extend_from_slice(&Self::PERCEPTION_SKILLS);
        all.extend_from_slice(&Self::PITCH_PRODUCTION_SKILLS);
        all.extend_from_slice(&Self::MORA_RHYTHM_SKILLS);
        all
    }

    /// Returns the skill category for Dashboard grouping.
    pub const fn category(self) -> SkillCategory {
        match self {
            Self::PerceptionAtamadaka
            | Self::PerceptionNakadaka
            | Self::PerceptionFlatIsolated
            | Self::PerceptionHeibanVsOdakaParticle
            | Self::PerceptionDurationContrast => SkillCategory::Perception,
            Self::ProductionHeiban
            | Self::ProductionHeavyInitialHeiban
            | Self::ProductionAtamadaka
            | Self::ProductionNakadaka
            | Self::ProductionOdaka => SkillCategory::PitchProduction,
            Self::RhythmHazard(_)
            | Self::RhythmDurationAccuracy
            | Self::RhythmLoudnessVsPitchControl => SkillCategory::MoraRhythm,
        }
    }

    /// Returns the stable database key string for this skill.
    pub const fn as_db_key(self) -> &'static str {
        match self {
            Self::PerceptionAtamadaka => "perception.atamadaka",
            Self::PerceptionNakadaka => "perception.nakadaka",
            Self::PerceptionFlatIsolated => "perception.flat_isolated",
            Self::PerceptionHeibanVsOdakaParticle => "perception.heiban_vs_odaka_particle",
            Self::PerceptionDurationContrast => "perception.duration_contrast",
            Self::ProductionHeiban => "production.heiban",
            Self::ProductionHeavyInitialHeiban => "production.heavy_initial_heiban",
            Self::ProductionAtamadaka => "production.atamadaka",
            Self::ProductionNakadaka => "production.nakadaka",
            Self::ProductionOdaka => "production.odaka",
            Self::RhythmHazard(PronunciationHazard::Sokuon) => "rhythm.hazard.sokuon",
            Self::RhythmHazard(PronunciationHazard::LongVowel) => "rhythm.hazard.long_vowel",
            Self::RhythmHazard(PronunciationHazard::MultiMoraPitch) => {
                "rhythm.hazard.multi_mora_pitch"
            }
            Self::RhythmHazard(PronunciationHazard::TrickyMora) => "rhythm.hazard.tricky_mora",
            Self::RhythmHazard(PronunciationHazard::MinimalPair) => "rhythm.hazard.minimal_pair",
            Self::RhythmDurationAccuracy => "rhythm.duration_accuracy",
            Self::RhythmLoudnessVsPitchControl => "rhythm.loudness_vs_pitch",
        }
    }

    /// Parses a [`SkillKey`] from its stable database key string.
    pub fn from_db_key(key: &str) -> Option<Self> {
        match key.trim() {
            "perception.atamadaka" => Some(Self::PerceptionAtamadaka),
            "perception.nakadaka" => Some(Self::PerceptionNakadaka),
            "perception.flat_isolated" => Some(Self::PerceptionFlatIsolated),
            "perception.heiban_vs_odaka_particle" => Some(Self::PerceptionHeibanVsOdakaParticle),
            "perception.duration_contrast" => Some(Self::PerceptionDurationContrast),
            "production.heiban" => Some(Self::ProductionHeiban),
            "production.heavy_initial_heiban" => Some(Self::ProductionHeavyInitialHeiban),
            "production.atamadaka" => Some(Self::ProductionAtamadaka),
            "production.nakadaka" => Some(Self::ProductionNakadaka),
            "production.odaka" => Some(Self::ProductionOdaka),
            "rhythm.hazard.sokuon" => Some(Self::RhythmHazard(PronunciationHazard::Sokuon)),
            "rhythm.hazard.long_vowel" => Some(Self::RhythmHazard(PronunciationHazard::LongVowel)),
            "rhythm.hazard.multi_mora_pitch" => {
                Some(Self::RhythmHazard(PronunciationHazard::MultiMoraPitch))
            }
            "rhythm.hazard.tricky_mora" => {
                Some(Self::RhythmHazard(PronunciationHazard::TrickyMora))
            }
            "rhythm.hazard.minimal_pair" => {
                Some(Self::RhythmHazard(PronunciationHazard::MinimalPair))
            }
            "rhythm.duration_accuracy" => Some(Self::RhythmDurationAccuracy),
            "rhythm.loudness_vs_pitch" => Some(Self::RhythmLoudnessVsPitchControl),
            _ => None,
        }
    }

    /// Human-readable label for UI display and lesson headers.
    pub const fn label(self) -> &'static str {
        match self {
            Self::PerceptionAtamadaka => "Atamadaka Listening",
            Self::PerceptionNakadaka => "Nakadaka Listening",
            Self::PerceptionFlatIsolated => "Flat Pattern Listening",
            Self::PerceptionHeibanVsOdakaParticle => "Heiban vs. Odaka with Particles",
            Self::PerceptionDurationContrast => "Doubled Consonants & Long Vowels",
            Self::ProductionHeiban => "Heiban (Flat) Speaking",
            Self::ProductionHeavyInitialHeiban => "Heavy-Start Heiban Speaking",
            Self::ProductionAtamadaka => "Atamadaka Speaking",
            Self::ProductionNakadaka => "Nakadaka Speaking",
            Self::ProductionOdaka => "Odaka Speaking",
            Self::RhythmHazard(PronunciationHazard::Sokuon) => "Doubled Consonants (っ)",
            Self::RhythmHazard(PronunciationHazard::LongVowel) => "Long Vowels",
            Self::RhythmHazard(PronunciationHazard::MultiMoraPitch) => "Multi-Mora Pitch",
            Self::RhythmHazard(PronunciationHazard::TrickyMora) => "Tricky Morae",
            Self::RhythmHazard(PronunciationHazard::MinimalPair) => "Minimal Pairs",
            Self::RhythmDurationAccuracy => "Mora Timing",
            Self::RhythmLoudnessVsPitchControl => "Steady Volume on High Pitch",
        }
    }

    /// Returns the Phase 17 micro-lesson slug ID best suited to teach this skill.
    pub const fn micro_lesson_id(self) -> &'static str {
        match self {
            Self::PerceptionAtamadaka
            | Self::PerceptionNakadaka
            | Self::PerceptionFlatIsolated
            | Self::ProductionAtamadaka
            | Self::ProductionNakadaka => "four-pitch-patterns",
            Self::PerceptionHeibanVsOdakaParticle | Self::ProductionOdaka => {
                "particle-attachment"
            }
            Self::PerceptionDurationContrast
            | Self::RhythmHazard(PronunciationHazard::Sokuon)
            | Self::RhythmHazard(PronunciationHazard::LongVowel)
            | Self::RhythmDurationAccuracy => "long-vowels-geminates-nasal",
            Self::RhythmHazard(PronunciationHazard::TrickyMora) => "vowel-devoicing",
            Self::ProductionHeiban
            | Self::ProductionHeavyInitialHeiban
            | Self::RhythmHazard(PronunciationHazard::MultiMoraPitch)
            | Self::RhythmHazard(PronunciationHazard::MinimalPair)
            | Self::RhythmLoudnessVsPitchControl => "mora-timing-vs-stress",
        }
    }
}

/// Rolling mastery record for a single [`SkillKey`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkillMasteryEntry {
    /// Tracked skill identifier.
    pub skill: SkillKey,
    /// Rolling mastery percentage (`0.0..=100.0`).
    pub mastery_percent: f32,
    /// Total graded attempts recorded for this skill.
    pub attempts: u32,
    /// Total passing attempts recorded for this skill.
    pub correct_count: u32,
    /// Last modification timestamp in Unix milliseconds.
    pub updated_at_ms: i64,
}

impl SkillMasteryEntry {
    /// Creates a new unpracticed skill mastery entry.
    pub fn new(skill: SkillKey) -> Self {
        Self {
            skill,
            mastery_percent: 0.0,
            attempts: 0,
            correct_count: 0,
            updated_at_ms: 0,
        }
    }

    /// Updates rolling mastery using an exponential moving average (`0.70 * old + 0.30 * new`).
    pub fn record_attempt(&mut self, score_percent: f32, passed: bool, now_ms: i64) {
        let clamped = score_percent.clamp(0.0, 100.0);
        if self.attempts == 0 {
            self.mastery_percent = clamped;
        } else {
            self.mastery_percent = (0.70 * self.mastery_percent + 0.30 * clamped).clamp(0.0, 100.0);
        }
        self.attempts = self.attempts.saturating_add(1);
        if passed {
            self.correct_count = self.correct_count.saturating_add(1);
        }
        self.updated_at_ms = now_ms;
    }
}

/// Sync-safe Learner Skill Profile replacing per-card SRS scheduling.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LearnerSkillProfile {
    /// Mastery entries keyed by `SkillKey::as_db_key()`.
    pub skills: BTreeMap<String, SkillMasteryEntry>,
    /// Current comfortable sentence length ceiling in morae (starts at `8`, scaled dynamically).
    pub sentence_length_ceiling: usize,
    /// Rolling window of recent graded sentence accuracy scores used to scale the ceiling.
    pub recent_sentence_scores: Vec<f32>,
    /// Whether the learner has passed the optional Placement / Test-Out Check to unlock Production early.
    pub placement_tested_out: bool,
    /// Last profile-level update timestamp in Unix milliseconds.
    pub updated_at_ms: i64,
}

impl Default for LearnerSkillProfile {
    fn default() -> Self {
        Self::new()
    }
}

impl LearnerSkillProfile {
    /// Default initial sentence length ceiling in morae (`<= 8` morae first).
    pub const INITIAL_SENTENCE_CEILING: usize = 8;
    /// Minimum sentence length ceiling in morae.
    pub const MIN_SENTENCE_CEILING: usize = 6;
    /// Maximum sentence length ceiling in morae.
    pub const MAX_SENTENCE_CEILING: usize = 24;
    /// Perception mastery threshold (`>= 85%`) required to unlock Production drills.
    pub const PERCEPTION_UNLOCK_THRESHOLD: f32 = 85.0;
    /// Minimum total passed listening quiz items required to unlock Production drills (5 days * 20 items).
    pub const PERCEPTION_MIN_PASSED_ITEMS: u32 = 100;

    /// Creates a fresh [`LearnerSkillProfile`] with default ceiling (`8` morae) and 0% mastery.
    pub fn new() -> Self {
        let mut skills = BTreeMap::new();
        for skill in SkillKey::all_tracked() {
            skills.insert(skill.as_db_key().to_string(), SkillMasteryEntry::new(skill));
        }
        Self {
            skills,
            sentence_length_ceiling: Self::INITIAL_SENTENCE_CEILING,
            recent_sentence_scores: Vec::new(),
            placement_tested_out: false,
            updated_at_ms: 0,
        }
    }

    /// Returns the rolling mastery percentage (`0.0..=100.0`) for `skill`.
    pub fn mastery_of(&self, skill: SkillKey) -> f32 {
        self.skills
            .get(skill.as_db_key())
            .map(|entry| entry.mastery_percent)
            .unwrap_or(0.0)
    }

    /// Returns the mean rolling mastery across all skills in `category`.
    pub fn category_mastery(&self, category: SkillCategory) -> f32 {
        let keys: &[SkillKey] = match category {
            SkillCategory::Perception => &SkillKey::PERCEPTION_SKILLS,
            SkillCategory::PitchProduction => &SkillKey::PITCH_PRODUCTION_SKILLS,
            SkillCategory::MoraRhythm => &SkillKey::MORA_RHYTHM_SKILLS,
        };
        let sum: f32 = keys.iter().map(|k| self.mastery_of(*k)).sum();
        (sum / keys.len() as f32).clamp(0.0, 100.0)
    }

    /// Returns cumulative `(passed_items, total_attempts)` across all Pitch Listening skills.
    pub fn perception_totals(&self) -> (u32, u32) {
        SkillKey::PERCEPTION_SKILLS.iter().fold((0, 0), |(ok, tot), &skill| {
            if let Some(entry) = self.skills.get(skill.as_db_key()) {
                (
                    ok.saturating_add(entry.correct_count),
                    tot.saturating_add(entry.attempts),
                )
            } else {
                (ok, tot)
            }
        })
    }

    /// Returns cumulative overall Pitch Listening accuracy percentage (`0.0..=100.0`).
    pub fn perception_accuracy_percent(&self) -> f32 {
        let (passed, attempts) = self.perception_totals();
        if attempts == 0 {
            0.0
        } else {
            ((passed as f64 / attempts as f64) * 100.0).clamp(0.0, 100.0) as f32
        }
    }

    /// Returns `true` when Speaking drills are unlocked (`placement_tested_out`, or >= 100 passed listening items at > 85% accuracy).
    pub fn is_production_unlocked(&self) -> bool {
        if self.placement_tested_out {
            return true;
        }
        let (passed, attempts) = self.perception_totals();
        passed >= Self::PERCEPTION_MIN_PASSED_ITEMS
            && attempts > 0
            && u64::from(passed) * 100 >= u64::from(attempts) * 85
    }

    /// Returns the learner's current stage on the 3-stage Learning Path.
    pub fn current_learning_stage(&self) -> LearningStage {
        if !self.is_production_unlocked() {
            LearningStage::PitchListening
        } else if self.category_mastery(SkillCategory::PitchProduction) < 75.0
            && self.category_mastery(SkillCategory::MoraRhythm) < 75.0
        {
            LearningStage::WordPronunciation
        } else {
            LearningStage::SentenceShadowing
        }
    }

    /// Plain-English guidance describing what unlocks the next stage on the Learning Path.
    pub fn next_stage_unlock_hint(&self) -> String {
        let (passed, attempts) = self.perception_totals();
        let accuracy = self.perception_accuracy_percent();
        match self.current_learning_stage() {
            LearningStage::PitchListening => format!(
                "Listening progress: {passed}/{} passed ({accuracy:.0}% across {attempts} items). Pass {} items at 85%+ accuracy (or pass the Placement Check) to unlock Word Pronunciation.",
                Self::PERCEPTION_MIN_PASSED_ITEMS,
                Self::PERCEPTION_MIN_PASSED_ITEMS
            ),
            LearningStage::WordPronunciation => {
                "Word Pronunciation is unlocked. Keep building word accuracy toward 75% to make Sentence Shadowing your main focus.".to_string()
            }
            LearningStage::SentenceShadowing => format!(
                "All stages unlocked! Sentences adapt automatically up to {} morae.",
                self.sentence_length_ceiling
            ),
        }
    }

    /// Records a graded attempt for `skill` and updates its rolling mastery.
    pub fn record_skill_attempt(
        &mut self,
        skill: SkillKey,
        score_percent: f32,
        passed: bool,
        now_ms: i64,
    ) {
        let entry = self
            .skills
            .entry(skill.as_db_key().to_string())
            .or_insert_with(|| SkillMasteryEntry::new(skill));
        entry.record_attempt(score_percent, passed, now_ms);
        self.updated_at_ms = self.updated_at_ms.max(now_ms);
    }

    /// Records a graded sentence shadowing score and dynamically scales `sentence_length_ceiling`.
    pub fn record_sentence_score(&mut self, score_percent: f32, now_ms: i64) {
        self.recent_sentence_scores
            .push(score_percent.clamp(0.0, 100.0));
        if self.recent_sentence_scores.len() > 8 {
            let overflow = self.recent_sentence_scores.len() - 8;
            self.recent_sentence_scores.drain(0..overflow);
        }

        if self.recent_sentence_scores.len() >= 3 {
            let avg = self.recent_sentence_scores.iter().sum::<f32>()
                / self.recent_sentence_scores.len() as f32;
            if avg >= 85.0 && self.sentence_length_ceiling < Self::MAX_SENTENCE_CEILING {
                self.sentence_length_ceiling =
                    (self.sentence_length_ceiling + 2).min(Self::MAX_SENTENCE_CEILING);
                self.recent_sentence_scores.clear();
            } else if avg < 65.0 && self.sentence_length_ceiling > Self::MIN_SENTENCE_CEILING {
                self.sentence_length_ceiling =
                    self.sentence_length_ceiling.saturating_sub(2).max(Self::MIN_SENTENCE_CEILING);
                self.recent_sentence_scores.clear();
            }
        }
        self.updated_at_ms = self.updated_at_ms.max(now_ms);
    }

    /// Selects the weakest perception skill to prioritize in ear-first drills.
    pub fn weakest_perception_skill(&self) -> SkillKey {
        SkillKey::PERCEPTION_SKILLS
            .iter()
            .copied()
            .min_by(|a, b| {
                self.mastery_of(*a)
                    .total_cmp(&self.mastery_of(*b))
                    .then_with(|| a.cmp(b))
            })
            .unwrap_or(SkillKey::PerceptionAtamadaka)
    }

    /// Selects the weakest pitch production or rhythm hazard skill for adaptive lesson targeting.
    pub fn weakest_production_skill(&self) -> SkillKey {
        SkillKey::PITCH_PRODUCTION_SKILLS
            .iter()
            .chain(SkillKey::MORA_RHYTHM_SKILLS.iter())
            .copied()
            .min_by(|a, b| {
                self.mastery_of(*a)
                    .total_cmp(&self.mastery_of(*b))
                    .then_with(|| a.cmp(b))
            })
            .unwrap_or(SkillKey::ProductionHeiban)
    }
}

/// Detected target word + trailing particle pairing inside an example sentence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WordParticlePhrase {
    /// Highlighted word + particle surface text (e.g., `"桜が"`).
    pub target_phrase: String,
    /// Matched Japanese particle surface (e.g., `"が"`, `"は"`, `"から"`).
    pub particle_surface: String,
    /// Display morae for the trailing particle (e.g., `["は"]`, `["か", "ら"]`).
    pub particle_morae: Vec<String>,
    /// Cleaned example sentence text for highlighted prompt context.
    pub sentence_text: String,
    /// Half-open `[start, end)` canonical mora range inside the sentence utterance for PCM slicing.
    #[serde(default)]
    pub sentence_mora_range: Option<(usize, usize)>,
}

/// Indexed metadata for an Anki card in the Bring-Your-Own-Recordings (BYOR) media corpus.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ByorCorpusEntry {
    /// Source deck name.
    pub deck_name: String,
    /// Anki card ID.
    pub card_id: i64,
    /// Display word or expression.
    pub word: String,
    /// Normalized canonical hiragana reading.
    pub canonical_kana: String,
    /// Classified Tokyo pitch-accent pattern.
    pub pitch_pattern: PitchPatternKind,
    /// Word mora count.
    pub mora_count: usize,
    /// Whether the word or sentence provides particle attachment context.
    pub has_particle_context: bool,
    /// Whether the word starts with a heavy initial syllable (`ん`, `っ`, or long vowel on mora 2).
    pub is_heavy_initial: bool,
    /// Sentence mora count if sentence audio is available.
    pub sentence_mora_count: Option<usize>,
    /// Phonetic hazards detected on this item.
    pub hazards: Vec<PronunciationHazard>,
    /// Last practiced timestamp in Unix milliseconds (used for exemplar variety).
    pub last_practiced_at_ms: i64,
    /// Total times this exemplar has been served in lessons.
    pub practice_count: u32,
    /// Semitone pitch-contrast magnitude measured across verified reference audio, if available.
    #[serde(default)]
    pub pitch_contrast_st: Option<f32>,
    /// Trailing particle surface detected right after this word in its example sentence.
    #[serde(default)]
    pub particle_surface: Option<String>,
    /// Cached word + particle slice start offset in milliseconds within `sentence_audio`.
    #[serde(default)]
    pub phrase_slice_start_ms: Option<f32>,
    /// Cached word + particle slice end offset in milliseconds within `sentence_audio`.
    #[serde(default)]
    pub phrase_slice_end_ms: Option<f32>,
}

impl Default for ByorCorpusEntry {
    fn default() -> Self {
        Self {
            deck_name: String::new(),
            card_id: 0,
            word: String::new(),
            canonical_kana: String::new(),
            pitch_pattern: PitchPatternKind::Heiban,
            mora_count: 0,
            has_particle_context: false,
            is_heavy_initial: false,
            sentence_mora_count: None,
            hazards: Vec::new(),
            last_practiced_at_ms: 0,
            practice_count: 0,
            pitch_contrast_st: None,
            particle_surface: None,
            phrase_slice_start_ms: None,
            phrase_slice_end_ms: None,
        }
    }
}

impl ByorCorpusEntry {
    /// Builds a [`ByorCorpusEntry`] from an [`AnkiCard`] and its resolved canonical utterances.
    pub fn from_card_and_targets(
        card: &AnkiCard,
        word_utt: Option<&CanonicalUtterance>,
        sentence_utt: Option<&CanonicalUtterance>,
    ) -> Option<Self> {
        let utt = word_utt?;
        if utt.morae.is_empty() {
            return None;
        }
        let pitch_pattern = PitchPatternKind::from_canonical_utterance(utt);
        let mora_count = utt.morae.len();
        let is_heavy_initial = utt.morae.get(1).is_some_and(|m| {
            m.is_geminate || m.is_long_vowel_continuation || m.kana == "ん"
        });
        let hazards = card
            .phonetic_profile
            .as_ref()
            .map(|p| p.hazards.clone())
            .unwrap_or_default();
        let sentence_mora_count = card
            .sentence_audio
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .and_then(|_| sentence_utt.map(|s| s.morae.len()))
            .filter(|&len| len > 0);
        let particle_surface =
            crate::scoring::card_targets::extract_word_particle_phrase(card, Some(utt), sentence_utt)
                .map(|p| p.particle_surface);
        let has_particle_context =
            sentence_mora_count.is_some() || particle_surface.is_some() || utt.accent_phrase_count > 1;

        Some(Self {
            deck_name: card.deck_name.clone(),
            card_id: card.card_id,
            word: card.word.clone(),
            canonical_kana: utt.canonical_kana.clone(),
            pitch_pattern,
            mora_count,
            has_particle_context,
            is_heavy_initial,
            sentence_mora_count,
            hazards,
            last_practiced_at_ms: 0,
            practice_count: 0,
            pitch_contrast_st: None,
            particle_surface,
            phrase_slice_start_ms: None,
            phrase_slice_end_ms: None,
        })
    }
}

/// Kind of block inside an adaptive Daily Lesson.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LessonBlockKind {
    /// Ungraded teaching intro pairing a micro-lesson with 2–3 playable BYOR recordings.
    TeachingIntro,
    /// Gated ear-first Kotu-style pitch-shape perception multiple-choice block.
    PerceptionDrill,
    /// Ungraded calibration take before graded production.
    UngradedWarmup,
    /// Graded blocked production set (5–8 varied words sharing a target skill).
    BlockedProduction,
    /// Graded sentence shadowing bounded by the learner's Sentence Length Ceiling.
    SentenceShadowing,
}

/// Explicit grading state badge shown to the learner in Today's Lesson.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LessonGradingState {
    /// Ungraded teaching intro (does not affect mastery or streak).
    UngradedTeaching,
    /// Ungraded warmup take for mic/pitch calibration.
    UngradedWarmup,
    /// Graded drill updating the Learner Skill Profile.
    Graded,
}

impl LessonGradingState {
    /// Short badge label rendered in the Practice header.
    pub const fn badge(self) -> &'static str {
        match self {
            Self::UngradedTeaching => "Lesson Guide · Ungraded",
            Self::UngradedWarmup => "Warmup · Ungraded",
            Self::Graded => "Graded",
        }
    }
}

/// Structured pitch-diagram and listening-tip metadata attached to Teaching items.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeachingPromptInfo {
    /// Classified pitch-accent pattern for this example.
    pub pattern: PitchPatternKind,
    /// Plain-English pattern label (for example, `"Atamadaka · Drops after mora 1"`).
    pub pattern_label: String,
    /// Plain-English listening tip explaining what to listen for in the recording.
    pub listening_tip: String,
    /// Mora pitch cells `(kana, is_high, drop_after)` rendered directly over the kana.
    pub mora_specs: Vec<(String, bool, bool)>,
    /// Canonical kana reading shown beneath the pitch diagram.
    pub canonical_kana: String,
    /// Highlighted word + particle target phrase when using a sliced sentence clip.
    #[serde(default)]
    pub highlighted_phrase: Option<String>,
    /// Optional cleaned example sentence context containing `highlighted_phrase`.
    #[serde(default)]
    pub sentence_context: Option<String>,
}

/// Single choice in a Kotu-style `1`–`4` pitch-shape perception drill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerceptionOption {
    /// Zero-based choice index (`0..options.len()`), mapped to keys `1`–`4`.
    pub index: usize,
    /// Human-readable pattern choice label.
    pub label: String,
    /// Mora pitch cells `(kana, is_high, drop_after)` for rendering the `PitchShape` widget.
    pub mora_specs: Vec<(String, bool, bool)>,
    /// Whether this choice is the correct answer.
    pub is_correct: bool,
}

/// Multiple-choice ear-first perception question for a BYOR recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PerceptionQuestion {
    /// Source Anki card ID.
    pub card_id: i64,
    /// Display word or phrase.
    pub word: String,
    /// Canonical kana reading.
    pub kana: String,
    /// Audio filename played to the learner.
    pub audio_filename: String,
    /// Whether this prompt includes particle context (separating *Heiban* vs. *Odaka*).
    pub is_particle_phrase: bool,
    /// Canonical correct pattern.
    pub correct_pattern: PitchPatternKind,
    /// `2`–`4` pitch-shape options mapped to keyboard shortcuts `1`–`4`.
    pub options: Vec<PerceptionOption>,
    /// Tracked perception skill updated when the learner answers.
    pub target_skill: SkillKey,
    /// Highlighted word + particle target phrase when judging a particle phrase recording.
    #[serde(default)]
    pub highlighted_phrase: Option<String>,
    /// Optional cleaned example sentence context containing `highlighted_phrase`.
    #[serde(default)]
    pub sentence_context: Option<String>,
}

/// Single practice item within a [`LessonBlock`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LessonItem {
    /// Source BYOR Anki card.
    pub card: AnkiCard,
    /// Audio clip target (`Word` or `Sentence`).
    pub target_clip: PracticeTargetClip,
    /// Skill tracked by this item.
    pub target_skill: SkillKey,
    /// Optional perception question (populated for `PerceptionDrill` blocks).
    pub perception: Option<PerceptionQuestion>,
    /// Optional teaching breakdown (populated for `TeachingIntro` blocks).
    #[serde(default)]
    pub teaching: Option<TeachingPromptInfo>,
    /// Optional precomputed `(start_ms, end_ms)` audio window when slicing a sentence to word + particle.
    #[serde(default)]
    pub audio_slice_ms: Option<(f32, f32)>,
    /// Optional detected word + particle metadata used for live CTC slicing and prompt highlighting.
    #[serde(default)]
    pub phrase_slice: Option<WordParticlePhrase>,
}

/// Ordered block inside a [`DailyLessonPlan`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LessonBlock {
    /// Structural role of this block.
    pub kind: LessonBlockKind,
    /// Short block title.
    pub title: String,
    /// Concise guidance subtitle.
    pub subtitle: String,
    /// Explicit ungraded vs. graded indicator.
    pub grading_state: LessonGradingState,
    /// Associated Phase 17 micro-lesson slug ID, if any.
    pub micro_lesson_id: Option<String>,
    /// Ordered BYOR items in this block.
    pub items: Vec<LessonItem>,
}

/// Deterministic ~5–10 minute adaptive daily lesson generated from the BYOR corpus and Skill Profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DailyLessonPlan {
    /// Local calendar date for this lesson.
    pub date: NaiveDate,
    /// Primary target skill selected for today's lesson.
    pub focus_skill: SkillKey,
    /// Human-readable focus title.
    pub focus_label: String,
    /// Whether Production blocks are unlocked (`>= 85%` perception mastery or placement test-out).
    pub perception_unlocked: bool,
    /// Learner's current Sentence Length Ceiling in morae.
    pub sentence_length_ceiling: usize,
    /// Ordered teaching, perception, warmup, blocked production, and sentence shadowing blocks.
    pub blocks: Vec<LessonBlock>,
}
