// SPDX-License-Identifier: MPL-2.0

/// User-selected visual appearance mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiThemeMode {
    /// Follow the operating system's light or dark setting.
    System,
    /// Use Kotodama's warm cream light theme.
    Light,
    /// Use Kotodama's warm charcoal dark theme.
    Dark,
}

/// Three progressive stages on Kotodama's learning path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiLearningStage {
    /// Stage 1: train your ear to distinguish pitch patterns before speaking.
    PitchListening,
    /// Stage 2: speak blocked words by pitch pattern and mora rhythm.
    WordPronunciation,
    /// Stage 3: shadow natural sentences scaled to your pace.
    SentenceShadowing,
}

/// Canonical Tokyo Japanese pitch-accent pattern classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiPitchPatternKind {
    /// Flat pattern (`L-H-H...`, stays high onto particles).
    Heiban,
    /// Head-high pattern (`H-L-L...`, drops after mora 1).
    Atamadaka,
    /// Mid-word pattern (`L-H...-L...`, drops inside the word).
    Nakadaka,
    /// Tail-high pattern (`L-H...H`, drops onto an attached particle).
    Odaka,
    /// Multi-phrase utterance with more than one accent phrase.
    MultiPhrase,
}

/// On-demand focused drill categories outside Today's Lesson.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiFocusedPracticeKind {
    /// Contrasting pitch-shape listening practice with recordings from your deck.
    PitchListening,
    /// Word speaking drill cycling across deck pitch patterns.
    PitchAccent,
    /// Rhythm drills targeting doubled consonants (`っ`), long vowels, and tricky morae.
    MoraRhythm,
    /// Sentence shadowing matched to your comfortable sentence length.
    SentenceShadowing,
    /// Targeted speaking drills on the kana you miss most often.
    WeakestKana,
}

/// Structural role of a block inside an adaptive lesson.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiLessonBlockKind {
    /// Ungraded lesson guide pairing a phonetics tip with deck recordings.
    LessonGuide,
    /// Graded multiple-choice pitch-shape listening practice.
    ListeningPractice,
    /// Ungraded calibration take before graded speaking drills.
    SpeakingWarmup,
    /// Graded word pronunciation drill.
    WordSpeaking,
    /// Graded sentence shadowing drill.
    SentenceShadowing,
}

/// Grading state indicator for a lesson block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiLessonGradingState {
    /// Ungraded lesson guide.
    UngradedGuide,
    /// Ungraded microphone warmup take.
    UngradedWarmup,
    /// Graded practice item updating skill mastery.
    Graded,
}

/// Category grouping for entries in the interactive Mora Pronunciation Chart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiMoraChartCategory {
    /// Basic 45 gojuon morae.
    Gojuon,
    /// Voiced and semi-voiced morae.
    DakutenHandakuten,
    /// Palatalized glide combinations.
    Yoon,
    /// Timing and nasal morae (`っ`, `ん`, `ー`).
    SpecialMorae,
}

/// Cache status of the local HuBERT phoneme scoring model.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FfiModelStatus {
    /// Model files have not been downloaded yet.
    NotDownloaded,
    /// Model files are cached locally and ready to score speech.
    Ready {
        /// Display name of the cached model.
        display_name: String,
        /// Approximate size in megabytes.
        expected_size_mb: u32,
    },
    /// Model cache is missing or failed validation.
    Error {
        /// Plain-English status explanation.
        message: String,
    },
}

/// Single mora cell inside a visual pitch-shape diagram.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiPitchMoraCell {
    /// Kana text for this mora.
    pub kana: String,
    /// Whether this mora is pronounced at High pitch.
    pub is_high: bool,
    /// Whether a pitch drop occurs immediately after this mora.
    pub drop_after: bool,
}

/// Visual kana pitch-shape diagram embedded in a micro-lesson.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiPitchDiagram {
    /// Display word or phrase.
    pub word: String,
    /// Kana reading matching the morae cells.
    pub kana: String,
    /// Ordered pitch cells rendered left to right.
    pub morae: Vec<FfiPitchMoraCell>,
    /// Concise pattern badge (for example, `"Odaka [2]"`).
    pub pattern_label: String,
    /// Short English gloss or note.
    pub gloss: String,
}

/// Concrete rule takeaway inside a micro-lesson section.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiLessonRule {
    /// Short rule headline.
    pub title: String,
    /// Plain-language explanation of the rule.
    pub detail: String,
}

/// Thematic section inside a built-in phonetics micro-lesson.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiLessonSection {
    /// Section heading.
    pub heading: String,
    /// Teaching prose explaining the concept.
    pub body: String,
    /// Structured actionable rules.
    pub rules: Vec<FfiLessonRule>,
    /// Visual pitch-shape diagrams illustrating this section.
    pub diagrams: Vec<FfiPitchDiagram>,
}

/// Complete built-in phonetics micro-lesson guide.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiMicroLesson {
    /// Stable slug identifier.
    pub id: String,
    /// 1-based curriculum order number (`1..=6`).
    pub number: u8,
    /// Lesson title.
    pub title: String,
    /// Short subtitle summarizing lesson scope.
    pub subtitle: String,
    /// One-sentence summary shown on lesson cards.
    pub summary: String,
    /// Ordered teaching sections.
    pub sections: Vec<FfiLessonSection>,
}

/// Reference entry for a single Japanese kana/mora in the pronunciation chart.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiMoraChartEntry {
    /// Primary hiragana symbol (or `"ー"`).
    pub kana: String,
    /// Corresponding katakana symbol.
    pub katakana: String,
    /// Hepburn-style romaji label.
    pub romaji: String,
    /// Row or group label.
    pub row_label: String,
    /// Chart category.
    pub category: FfiMoraChartCategory,
    /// Primary IPA transcription.
    pub ipa: String,
    /// Physical articulation mechanics.
    pub articulation: String,
    /// Common English interference trap to avoid.
    pub english_trap: String,
    /// Native allophones, devoicing rules, and positional variations.
    pub allophones_and_variations: String,
    /// Optional micro-lesson slug ID covering this mora.
    pub related_lesson_id: Option<String>,
}

/// Playable example clip matched from the learner's synced deck.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiDeckAudioExample {
    /// Anki card ID owning this example.
    pub card_id: i64,
    /// Target word or expression.
    pub word: String,
    /// Kana reading of the card.
    pub kana: String,
    /// Whether sentence audio is available on this card.
    pub has_sentence_audio: bool,
    /// Optional example sentence text.
    pub sentence: Option<String>,
    /// Pattern or mora that matched this card.
    pub matched_token: String,
}

/// Structured pitch-diagram and listening-tip metadata for a Lesson Guide item.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiTeachingPrompt {
    /// Classified pitch pattern.
    pub pattern: FfiPitchPatternKind,
    /// Plain-English pattern label.
    pub pattern_label: String,
    /// Plain-English listening tip.
    pub listening_tip: String,
    /// Mora pitch cells rendered over the kana.
    pub mora_specs: Vec<FfiPitchMoraCell>,
    /// Canonical kana reading shown beneath the diagram.
    pub canonical_kana: String,
    /// Highlighted word + particle target phrase when using a sliced sentence clip.
    pub highlighted_phrase: Option<String>,
    /// Optional cleaned sentence context containing `highlighted_phrase`.
    pub sentence_context: Option<String>,
}

/// Single option in a multiple-choice pitch-shape listening drill.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiPerceptionOption {
    /// Zero-based choice index.
    pub index: u32,
    /// Human-readable pattern choice label.
    pub label: String,
    /// Mora pitch cells rendered above the kana.
    pub mora_specs: Vec<FfiPitchMoraCell>,
    /// Whether this choice is the correct answer.
    pub is_correct: bool,
}

/// Multiple-choice listening question for a recording from the learner's deck.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiPerceptionQuestion {
    /// Source Anki card ID.
    pub card_id: i64,
    /// Display word or phrase.
    pub word: String,
    /// Canonical kana reading.
    pub kana: String,
    /// Whether this prompt includes particle context.
    pub is_particle_phrase: bool,
    /// Canonical correct pitch pattern.
    pub correct_pattern: FfiPitchPatternKind,
    /// Pitch-shape answer choices.
    pub options: Vec<FfiPerceptionOption>,
    /// Tracked skill database key updated when answered.
    pub target_skill_key: String,
    /// Highlighted word + particle phrase when judging a sliced phrase clip.
    pub highlighted_phrase: Option<String>,
    /// Optional sentence context containing `highlighted_phrase`.
    pub sentence_context: Option<String>,
}

/// Single practice item inside a lesson block.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiLessonItem {
    /// Source card ID.
    pub card_id: i64,
    /// Source deck name.
    pub deck_name: String,
    /// Display word or expression.
    pub word: String,
    /// Kana reading.
    pub kana: String,
    /// Optional example sentence text.
    pub sentence: Option<String>,
    /// Optional example sentence kana reading.
    pub sentence_kana: Option<String>,
    /// Whether this item targets the sentence clip (`true`) or isolated word clip (`false`).
    pub is_sentence_clip: bool,
    /// Tracked skill database key.
    pub skill_key: String,
    /// Optional teaching prompt for Lesson Guide items.
    pub teaching: Option<FfiTeachingPrompt>,
    /// Optional listening question for Listening Practice items.
    pub perception: Option<FfiPerceptionQuestion>,
    /// Optional precomputed slice start offset in milliseconds.
    pub slice_start_ms: Option<f32>,
    /// Optional precomputed slice end offset in milliseconds.
    pub slice_end_ms: Option<f32>,
    /// Whether a word + particle phrase slice target is available for live CTC slicing.
    pub has_phrase_slice: bool,
    /// Optional word + particle surface text.
    pub word_particle_phrase: Option<String>,
    /// Optional cleaned sentence context for phrase highlights.
    pub sentence_context: Option<String>,
}

/// Ordered block inside an adaptive lesson plan.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiLessonBlock {
    /// Structural role of this block.
    pub kind: FfiLessonBlockKind,
    /// Short block title.
    pub title: String,
    /// Plain-English guidance subtitle.
    pub subtitle: String,
    /// Ungraded vs. graded badge state.
    pub grading_state: FfiLessonGradingState,
    /// Associated micro-lesson slug ID, if any.
    pub micro_lesson_id: Option<String>,
    /// Ordered items in this block.
    pub items: Vec<FfiLessonItem>,
}

/// Adaptive lesson generated from the learner's skill profile and synced deck.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiDailyLessonPlan {
    /// Local calendar date (`YYYY-MM-DD`).
    pub date_iso: String,
    /// Human-readable focus title.
    pub focus_label: String,
    /// Whether speaking drills are unlocked.
    pub production_unlocked: bool,
    /// Current comfortable sentence length in morae.
    pub sentence_length_ceiling: u32,
    /// Ordered lesson blocks.
    pub blocks: Vec<FfiLessonBlock>,
}

/// Decoded mono PCM audio buffer ready for native playback.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiDecodedAudioChunk {
    /// Mono normalized `f32` PCM samples in `[-1.0, 1.0]`.
    pub samples: Vec<f32>,
    /// Sampling rate in Hertz.
    pub sample_rate: u32,
    /// Clip duration in milliseconds.
    pub duration_ms: u32,
}

/// Per-mora clarity, rhythm, and pitch evaluation result.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiMoraResult {
    /// Expected target hiragana mora.
    pub expected_kana: String,
    /// Recognized mora, if any.
    pub heard_kana: Option<String>,
    /// Scorer confidence (`0.0..=1.0`).
    pub confidence: f32,
    /// Whether this mora matched the target.
    pub passed: bool,
    /// Duration ratio relative to the utterance's average regular mora (`None` when unaligned).
    pub duration_ratio: Option<f32>,
    /// Optional timing feedback (for example, rushed long vowel or clipped `っ`).
    pub timing_feedback: Option<String>,
    /// Expected pitch height (`"H"` or `"L"`), if available.
    pub pitch_level_expected: Option<String>,
    /// Observed pitch height (`"H"` or `"L"`), if available.
    pub pitch_level_heard: Option<String>,
}

/// Normalized semitone contour series for rendering a pitch curve graph.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiContourSeries {
    /// Reference speaker semitone frames (`None` = unvoiced).
    pub reference_st: Vec<Option<f32>>,
    /// Learner speaker semitone frames (`None` = unvoiced).
    pub user_st: Vec<Option<f32>>,
    /// Suggested minimum semitone axis bound.
    pub min_st: f32,
    /// Suggested maximum semitone axis bound.
    pub max_st: f32,
}

/// Full pronunciation evaluation returned after grading a speaking take.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiSpeakingEvaluation {
    /// Combined overall score percentage (`0.0..=100.0`).
    pub combined_score_percent: f32,
    /// Overall mora clarity percentage (`0.0..=100.0`), when the speech model is loaded.
    pub mora_accuracy_percent: Option<f32>,
    /// Overall pitch accuracy percentage (`0.0..=100.0`).
    pub pitch_accuracy_percent: Option<f32>,
    /// Overall pitch error percentage (`0.0..=100.0`).
    pub pitch_error_percent: Option<f32>,
    /// Whether this take met the passing threshold (`>= 70%`).
    pub passed: bool,
    /// Per-mora clarity, timing, and pitch judgements.
    pub mora_results: Vec<FfiMoraResult>,
    /// Loudness-spike coaching warning when high pitch was produced via volume instead of pitch.
    pub loudness_warning: Option<String>,
    /// Plain-English pattern and rhythm coaching tips.
    pub coaching_tips: Vec<String>,
    /// Concise summary of accent drop timing diagnosis, if available.
    pub pitch_feedback_summary: Option<String>,
    /// Unwarped F0 curves preserving real elapsed timing differences.
    pub actual_timing_contour: FfiContourSeries,
    /// DTW-aligned F0 curves comparing pitch shape directly.
    pub aligned_contour: FfiContourSeries,
    /// Optional `Native -> 300ms pause -> Your Take` mono 16 kHz PCM clip for A/B replay.
    pub ab_replay_audio: Option<FfiDecodedAudioChunk>,
}

/// Single skill mastery bar shown on the Dashboard.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiSkillMasteryBar {
    /// Plain-English skill category label.
    pub label: String,
    /// Progress percentage (`0.0..=100.0`).
    pub mastery_percent: f32,
    /// Concise formatted metric label (for example, `"88%"` or `"10 morae"`).
    pub value_label: String,
    /// Short plain-English detail subtitle.
    pub detail: String,
}

/// One calendar day point on the Dashboard accuracy trend chart.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiAccuracyPoint {
    /// Local date (`YYYY-MM-DD`).
    pub date_iso: String,
    /// Mean mora accuracy percentage for this day, if available.
    pub mora_accuracy: Option<f32>,
    /// Mean pitch accuracy percentage for this day, if available.
    pub pitch_accuracy: Option<f32>,
}

/// Top per-kana mistake entry for Dashboard confusion breakdowns.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiKanaMistake {
    /// Expected hiragana mora.
    pub kana: String,
    /// Overall accuracy percentage (`0.0..=100.0`).
    pub accuracy_percent: f32,
    /// Total recorded attempts.
    pub total_attempts: u64,
    /// Plain-English summary of what this sound is confused with.
    pub summary: String,
}

/// Complete learner progress snapshot displayed on the Dashboard.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiDashboardSnapshot {
    /// Current consecutive practice days.
    pub current_streak_days: u32,
    /// All-time longest consecutive practice days.
    pub longest_streak_days: u32,
    /// Adaptive lessons completed today.
    pub lessons_completed_today: u32,
    /// Daily lesson goal count.
    pub daily_goal_lessons: u32,
    /// Formatted streak label with proper singular/plural grammar (`"1 day"`, `"3 days"`).
    pub streak_label: String,
    /// Formatted today's goal label with proper singular/plural grammar (`"1 lesson today"`).
    pub today_progress_label: String,
    /// Active stage on the 3-Stage Learning Path.
    pub current_stage: FfiLearningStage,
    /// Plain-English guidance on unlocking the next stage.
    pub stage_unlock_hint: String,
    /// Whether Stage 2 & 3 speaking drills are unlocked.
    pub production_unlocked: bool,
    /// Whether the learner unlocked speaking via the Placement Check.
    pub placement_tested_out: bool,
    /// Cumulative passed listening quiz items.
    pub perception_passed_items: u32,
    /// Cumulative listening quiz attempts.
    pub perception_total_attempts: u32,
    /// Overall listening accuracy percentage (`0.0..=100.0`).
    pub perception_accuracy_percent: f32,
    /// Current comfortable sentence length in morae.
    pub sentence_length_ceiling: u32,
    /// Skill mastery bars (*Pitch Listening*, *Pitch Patterns*, *Mora Rhythm*, *Max Sentence Length*).
    pub skill_bars: Vec<FfiSkillMasteryBar>,
    /// Overall lifetime mora clarity percentage, if any takes exist.
    pub overall_mora_accuracy_percent: Option<f32>,
    /// Overall lifetime pitch accuracy percentage, if any takes exist.
    pub overall_pitch_accuracy_percent: Option<f32>,
    /// Total graded speaking takes recorded.
    pub total_reviews: u64,
    /// Daily accuracy trend points.
    pub accuracy_series: Vec<FfiAccuracyPoint>,
    /// Top lowest-accuracy kana entries with confusion breakdown.
    pub kana_mistakes: Vec<FfiKanaMistake>,
}

/// Summary of the currently synced active Anki deck on this device.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiActiveDeckSummary {
    /// Active deck name.
    pub deck_name: String,
    /// Total non-deleted cards synced into the local library.
    pub total_cards: u32,
    /// Cards currently active for practice (excluding excluded cards).
    pub active_cards: u32,
    /// ISO-8601 timestamp of last desktop Anki sync, if available.
    pub last_synced_iso: Option<String>,
}

/// Persisted mobile client preferences.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiAppSettings {
    /// Theme appearance preference.
    pub theme_mode: FfiThemeMode,
    /// Software microphone input gain multiplier (`0.25..=3.0`).
    pub mic_input_gain: f32,
    /// Minimum RMS speech level required before auto-stop counts silence (`0.005..=0.15`).
    pub vad_rms_threshold: f32,
    /// Trailing silence duration in milliseconds before recording auto-stops.
    pub vad_silence_ms: u64,
    /// Whether to automatically play `Native -> 300ms -> Your Take` after a missed speaking take.
    pub auto_play_ab_on_miss: bool,
    /// Daily lesson target (`1..=10`).
    pub daily_goal_lessons: u32,
    /// Default slow `0.75x` playback toggle.
    pub playback_slow_default: bool,
    /// Hide target text during speaking until recording stops.
    pub blind_mode: bool,
}

/// Live microphone signal telemetry used for calibration meters and recording feedback.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct FfiMicLevelSnapshot {
    /// Root-mean-square amplitude.
    pub rms: f32,
    /// Peak absolute sample amplitude.
    pub peak: f32,
    /// Normalized meter ratio (`0.0..=1.0`) mapped from `-60..=0 dBFS`.
    pub meter_ratio: f32,
    /// Whether the RMS level exceeds the active silence threshold.
    pub speech_detected: bool,
    /// Whether the signal reached near-full-scale clipping.
    pub clipping: bool,
    /// Level in decibels relative to full scale (`-60.0..=0.0`).
    pub db_fs: f32,
}

/// Validated pairing information parsed from a Kotodama Desktop QR payload.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiPairingQrInfo {
    /// Desktop LAN host address or hostname.
    pub host: String,
    /// Desktop LAN sync TCP port.
    pub port: u16,
    /// Single-use pairing token.
    pub token: String,
    /// Desktop host display name.
    pub host_name: String,
    /// Desktop device UUID.
    pub host_device_id: String,
}

/// Persisted connection metadata for the currently paired Kotodama Desktop host.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiPairedHostInfo {
    /// Desktop HTTP base URL.
    pub base_url: String,
    /// Desktop host display name.
    pub host_name: String,
    /// Desktop device UUID.
    pub server_device_id: String,
    /// ISO-8601 timestamp when pairing succeeded.
    pub paired_at_iso: String,
    /// ISO-8601 timestamp of the most recent sync cycle, if any.
    pub last_synced_iso: Option<String>,
}

/// Summary returned after completing a full bidirectional LAN sync cycle.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiSyncSummary {
    /// Number of deck records synced.
    pub decks_synced: u32,
    /// Number of cards synced or updated.
    pub cards_synced: u32,
    /// Number of new audio clips downloaded over WiFi.
    pub audio_files_downloaded: u32,
    /// Number of audio clips already cached locally.
    pub audio_files_cached: u32,
    /// Number of new practice log entries uploaded to desktop.
    pub reviews_uploaded: u32,
    /// Number of practice log entries merged from desktop.
    pub reviews_downloaded: u32,
    /// Current streak after sync convergence.
    pub current_streak_days: u32,
}

/// Callback invoked during on-device HuBERT phoneme model download.
#[uniffi::export(callback_interface)]
pub trait ModelDownloadCallback: Send + Sync {
    /// Reports download progress for `file_name` (`total_bytes` is `0` when unknown).
    fn on_progress(&self, file_name: String, bytes_downloaded: u64, total_bytes: u64);
}
