// SPDX-License-Identifier: MPL-2.0

use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::UNIX_EPOCH;

use anyhow::{Context, Result};
use rayon::prelude::*;
use sha2::{Digest, Sha256};

use crate::audio::decode::decode_audio_file;
use crate::models::{
    AnkiCard, AudioQualityIssue, CachedAudioFileValidation, DeckAudioReport,
};

const MIN_AUDIO_DURATION_MS: u64 = 200;

const CLIPPING_PEAK_THRESHOLD: f32 = 0.99;

const MIN_CLIPPED_SAMPLES: usize = 4;

/// Safely resolves an Anki media filename within `media_dir`, rejecting empty or traversal paths.
pub fn resolve_media_path(media_dir: &Path, filename: &str) -> Option<PathBuf> {
    let trimmed = filename.trim();
    if trimmed.is_empty() {
        return None;
    }

    let candidate = Path::new(trimmed);
    if candidate.is_absolute()
        || !candidate
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
    {
        return None;
    }

    Some(media_dir.join(candidate))
}

/// Computes the lowercase hex SHA-256 digest of the raw file bytes at `path`.
pub fn compute_file_sha256(path: &Path) -> Result<String> {
    let mut file = File::open(path)
        .with_context(|| format!("Failed to open file for SHA-256 hashing at {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 65_536];
    loop {
        let bytes_read = file.read(&mut buffer).with_context(|| {
            format!("Failed to read file for SHA-256 hashing at {}", path.display())
        })?;
        if bytes_read == 0 {
            break;
        }
        hasher.update(&buffer[..bytes_read]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    Ok(hex)
}

fn file_fingerprint(path: &Path) -> Option<(u64, i64, u32)> {
    let meta = fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    let duration = modified.duration_since(UNIX_EPOCH).ok()?;
    let secs = i64::try_from(duration.as_secs()).ok()?;
    Some((meta.len(), secs, duration.subsec_nanos()))
}

fn validate_audio_clip(media_dir: &Path, filename: &str) -> (Vec<AudioQualityIssue>, Option<String>) {
    let Some(path) = resolve_media_path(media_dir, filename) else {
        return (vec![AudioQualityIssue::MissingFile], None);
    };

    if !path.is_file() {
        return (vec![AudioQualityIssue::MissingFile], None);
    }

    let sha256 = compute_file_sha256(&path).ok();

    let decoded = match decode_audio_file(&path) {
        Ok(audio) => audio,
        Err(err) => {
            return (
                vec![AudioQualityIssue::DecodeFailed {
                    reason: format!("{err:#}"),
                }],
                sha256,
            );
        }
    };

    let mut issues = Vec::new();
    let duration_ms = decoded.duration_ms();
    if duration_ms < MIN_AUDIO_DURATION_MS {
        issues.push(AudioQualityIssue::TooShort { duration_ms });
    }

    let mut peak_ratio = 0.0_f32;
    let mut clipped_samples = 0_usize;
    for &sample in &decoded.samples {
        let magnitude = sample.abs();
        if magnitude > peak_ratio {
            peak_ratio = magnitude;
        }
        if magnitude >= CLIPPING_PEAK_THRESHOLD {
            clipped_samples = clipped_samples.saturating_add(1);
        }
    }

    if peak_ratio >= CLIPPING_PEAK_THRESHOLD && clipped_samples >= MIN_CLIPPED_SAMPLES {
        issues.push(AudioQualityIssue::ClippedAudio { peak_ratio });
    }

    (issues, sha256)
}

/// Validates a card's word and optional sentence audio clips, storing discovered issues and SHA-256 digests on `card`.
pub fn validate_card_audio(card: &mut AnkiCard, media_dir: &Path) -> usize {
    let mut issues = Vec::new();
    let word = validate_or_reuse_clip(media_dir, &card.word_audio, &HashMap::new());
    card.word_audio_sha256 = word.sha256;
    issues.extend(word.issues);
    let mut clips_checked = 1_usize;

    if let Some(sentence_audio) = &card.sentence_audio {
        clips_checked = clips_checked.saturating_add(1);
        let sent = validate_or_reuse_clip(media_dir, sentence_audio, &HashMap::new());
        card.sentence_audio_sha256 = sent.sha256;
        issues.extend(sent.issues);
    } else {
        card.sentence_audio_sha256 = None;
    }

    card.audio_issues = issues;
    clips_checked
}

/// Validates all cards in a deck against `media_dir` and returns an aggregated [`DeckAudioReport`].
pub fn validate_deck_cards(cards: &mut [AnkiCard], media_dir: &Path) -> DeckAudioReport {
    validate_deck_cards_with_cache_and_progress(cards, media_dir, &HashMap::new(), |_, _| {}).0
}

/// Validates all unique audio clips across `cards` in parallel, skipping re-hashing/decoding for
/// unchanged cached files, and reports progress as `(completed, total)` unique clips.
pub fn validate_deck_cards_with_cache_and_progress(
    cards: &mut [AnkiCard],
    media_dir: &Path,
    existing_cache: &HashMap<String, CachedAudioFileValidation>,
    on_progress: impl Fn(usize, usize) + Sync,
) -> (DeckAudioReport, Vec<CachedAudioFileValidation>, usize) {
    let mut unique_names: BTreeSet<String> = BTreeSet::new();
    for card in cards.iter() {
        unique_names.insert(card.word_audio.clone());
        if let Some(sentence_audio) = &card.sentence_audio {
            unique_names.insert(sentence_audio.clone());
        }
    }
    let filenames: Vec<String> = unique_names.into_iter().collect();
    let total_unique = filenames.len();
    let completed = AtomicUsize::new(0);
    if total_unique == 0 {
        on_progress(0, 0);
    }

    let validated: Vec<ClipValidationResult> = filenames
        .par_iter()
        .map(|filename| {
            let mut result = validate_or_reuse_clip(media_dir, filename, existing_cache);
            result.filename = filename.clone();
            let done = completed.fetch_add(1, Ordering::Relaxed) + 1;
            if done == total_unique || done == 1 || done.is_multiple_of(8) {
                on_progress(done, total_unique);
            }
            result
        })
        .collect();

    let mut clip_map: HashMap<String, (Vec<AudioQualityIssue>, Option<String>)> =
        HashMap::with_capacity(validated.len());
    let mut new_cache_entries = Vec::new();
    let mut cache_hits = 0_usize;
    for entry in validated {
        if entry.cache_hit {
            cache_hits = cache_hits.saturating_add(1);
        }
        if let Some(cache_entry) = entry.new_cache_entry {
            new_cache_entries.push(cache_entry);
        }
        clip_map.insert(entry.filename, (entry.issues, entry.sha256));
    }

    let mut report = DeckAudioReport {
        total_cards: cards.len(),
        ..DeckAudioReport::default()
    };

    for card in cards {
        let mut issues = Vec::new();
        let mut clips_checked = 1_usize;
        if let Some((word_issues, word_sha)) = clip_map.get(&card.word_audio) {
            card.word_audio_sha256 = word_sha.clone();
            issues.extend(word_issues.iter().cloned());
        } else {
            card.word_audio_sha256 = None;
            issues.push(AudioQualityIssue::MissingFile);
        }

        if let Some(sentence_audio) = &card.sentence_audio {
            clips_checked = clips_checked.saturating_add(1);
            if let Some((sent_issues, sent_sha)) = clip_map.get(sentence_audio) {
                card.sentence_audio_sha256 = sent_sha.clone();
                issues.extend(sent_issues.iter().cloned());
            } else {
                card.sentence_audio_sha256 = None;
                issues.push(AudioQualityIssue::MissingFile);
            }
        } else {
            card.sentence_audio_sha256 = None;
        }

        card.audio_issues = issues;
        report.total_clips_checked = report.total_clips_checked.saturating_add(clips_checked);

        if card.has_audio_warnings() {
            report.flagged_cards = report.flagged_cards.saturating_add(1);
            for issue in &card.audio_issues {
                match issue {
                    AudioQualityIssue::MissingFile => {
                        report.missing_files = report.missing_files.saturating_add(1);
                    }
                    AudioQualityIssue::TooShort { .. } => {
                        report.too_short_clips = report.too_short_clips.saturating_add(1);
                    }
                    AudioQualityIssue::ClippedAudio { .. } => {
                        report.clipped_clips = report.clipped_clips.saturating_add(1);
                    }
                    AudioQualityIssue::DecodeFailed { .. } => {
                        report.decode_failures = report.decode_failures.saturating_add(1);
                    }
                    AudioQualityIssue::CanonicalMoraMismatch { .. } => {
                        report.canonical_mora_mismatches =
                            report.canonical_mora_mismatches.saturating_add(1);
                    }
                    AudioQualityIssue::CanonicalPitchMismatch { .. } => {
                        report.canonical_pitch_mismatches =
                            report.canonical_pitch_mismatches.saturating_add(1);
                    }
                }
            }
        }
    }

    (report, new_cache_entries, cache_hits)
}

struct ClipValidationResult {
    filename: String,
    issues: Vec<AudioQualityIssue>,
    sha256: Option<String>,
    new_cache_entry: Option<CachedAudioFileValidation>,
    cache_hit: bool,
}

fn validate_or_reuse_clip(
    media_dir: &Path,
    filename: &str,
    existing_cache: &HashMap<String, CachedAudioFileValidation>,
) -> ClipValidationResult {
    let Some(path) = resolve_media_path(media_dir, filename) else {
        return ClipValidationResult {
            filename: String::new(),
            issues: vec![AudioQualityIssue::MissingFile],
            sha256: None,
            new_cache_entry: None,
            cache_hit: false,
        };
    };
    if !path.is_file() {
        return ClipValidationResult {
            filename: String::new(),
            issues: vec![AudioQualityIssue::MissingFile],
            sha256: None,
            new_cache_entry: None,
            cache_hit: false,
        };
    }

    let path_key = path.to_string_lossy().into_owned();
    let fingerprint = file_fingerprint(&path);
    if let (Some((file_size, modified_secs, modified_nanos)), Some(cached)) =
        (fingerprint, existing_cache.get(&path_key))
        && cached.file_size == file_size
        && cached.modified_secs == modified_secs
        && cached.modified_nanos == modified_nanos
        && !cached.audio_sha256.is_empty()
    {
        return ClipValidationResult {
            filename: String::new(),
            issues: cached.issues.clone(),
            sha256: Some(cached.audio_sha256.clone()),
            new_cache_entry: None,
            cache_hit: true,
        };
    }

    let (issues, sha256) = validate_audio_clip(media_dir, filename);
    let new_cache_entry = match (fingerprint, sha256.as_ref()) {
        (Some((file_size, modified_secs, modified_nanos)), Some(hash)) => {
            Some(CachedAudioFileValidation {
                file_path: path_key,
                file_size,
                modified_secs,
                modified_nanos,
                audio_sha256: hash.clone(),
                issues: issues.clone(),
            })
        }
        _ => None,
    };
    ClipValidationResult {
        filename: String::new(),
        issues,
        sha256,
        new_cache_entry,
        cache_hit: false,
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;
    use std::fs;

    use anyhow::Result;
    use tempfile::TempDir;

    use super::*;

    fn write_wav(path: &Path, sample_rate: u32, duration_ms: u64, amplitude: f32) -> Result<()> {
        let total_frames = (u64::from(sample_rate) * duration_ms / 1000) as usize;
        let data_bytes_len = (total_frames * 2) as u32;
        let riff_size = 36_u32 + data_bytes_len;

        let mut bytes = Vec::with_capacity(44 + data_bytes_len as usize);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&riff_size.to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&sample_rate.to_le_bytes());
        bytes.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        bytes.extend_from_slice(&2_u16.to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_bytes_len.to_le_bytes());

        for frame in 0..total_frames {
            let t = frame as f32 / sample_rate as f32;
            let sample = (TAU * 330.0 * t).sin() * amplitude;
            let pcm = (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16;
            bytes.extend_from_slice(&pcm.to_le_bytes());
        }

        fs::write(path, bytes)?;
        Ok(())
    }

    fn sample_card(card_id: i64, word_audio: &str, sentence_audio: Option<&str>) -> AnkiCard {
        AnkiCard {
            card_id,
            note_id: card_id + 1000,
            deck_name: "Core 2k".to_string(),
            word: "水".to_string(),
            kana: "みず".to_string(),
            sentence: None,
            sentence_kana: None,
            word_audio: word_audio.to_string(),
            word_audio_sha256: None,
            sentence_audio: sentence_audio.map(str::to_string),
            sentence_audio_sha256: None,
            anki_queue: AnkiCard::LEARNED_QUEUE,
            audio_issues: Vec::new(),
            last_pitch_error_percent: None,
            phonetic_profile: None,
        }
    }

    #[test]
    fn resolve_media_path_rejects_empty_and_parent_traversal() {
        let dir = Path::new("/tmp/collection.media");
        assert_eq!(resolve_media_path(dir, ""), None);
        assert_eq!(resolve_media_path(dir, "../secret.wav"), None);
        assert_eq!(resolve_media_path(dir, "/etc/passwd"), None);
        assert_eq!(
            resolve_media_path(dir, "kutsu.mp3"),
            Some(dir.join("kutsu.mp3"))
        );
    }

    #[test]
    fn validator_flags_short_clipped_missing_and_corrupt_audio() -> Result<()> {
        let dir = TempDir::new()?;
        let clean_path = dir.path().join("clean.wav");
        let short_path = dir.path().join("short.wav");
        let clipped_path = dir.path().join("clipped.wav");
        let corrupt_path = dir.path().join("corrupt.mp3");

        write_wav(&clean_path, 16_000, 400, 0.5)?;
        write_wav(&short_path, 16_000, 100, 0.5)?;
        write_wav(&clipped_path, 16_000, 350, 2.0)?;
        fs::write(&corrupt_path, b"corrupt header")?;

        assert!(validate_audio_clip(dir.path(), "clean.wav").0.is_empty());
        assert_eq!(
            validate_audio_clip(dir.path(), "missing.wav").0,
            vec![AudioQualityIssue::MissingFile]
        );
        assert_eq!(
            validate_audio_clip(dir.path(), "").0,
            vec![AudioQualityIssue::MissingFile]
        );

        let (short_issues, short_sha) = validate_audio_clip(dir.path(), "short.wav");
        assert!(short_sha.is_some());
        assert!(matches!(
            short_issues.as_slice(),
            [AudioQualityIssue::TooShort { duration_ms }] if *duration_ms < MIN_AUDIO_DURATION_MS
        ));

        let (clipped_issues, _) = validate_audio_clip(dir.path(), "clipped.wav");
        assert!(matches!(
            clipped_issues.as_slice(),
            [AudioQualityIssue::ClippedAudio { peak_ratio }] if *peak_ratio >= CLIPPING_PEAK_THRESHOLD
        ));

        let (corrupt_issues, corrupt_sha) = validate_audio_clip(dir.path(), "corrupt.mp3");
        assert!(corrupt_sha.is_some());
        assert!(matches!(
            corrupt_issues.as_slice(),
            [AudioQualityIssue::DecodeFailed { .. }]
        ));
        Ok(())
    }

    #[test]
    fn compute_file_sha256_matches_known_vectors_and_validator_populates_card_hashes() -> Result<()> {
        let dir = TempDir::new()?;
        let empty_path = dir.path().join("empty.bin");
        fs::write(&empty_path, b"")?;
        assert_eq!(
            compute_file_sha256(&empty_path)?,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );

        let known_path = dir.path().join("known.bin");
        fs::write(&known_path, b"kotodama")?;
        assert_eq!(
            compute_file_sha256(&known_path)?,
            "0757357b825a12d8c2032e928272a4d0bfd22221355acd2c9aeff81686f812a1"
        );

        let word_wav = dir.path().join("word.wav");
        let sent_wav = dir.path().join("sent.wav");
        write_wav(&word_wav, 16_000, 350, 0.4)?;
        write_wav(&sent_wav, 16_000, 500, 0.4)?;

        let mut cards = vec![
            sample_card(1, "word.wav", Some("sent.wav")),
            sample_card(2, "missing.wav", Some("sent.wav")),
        ];
        validate_deck_cards(&mut cards, dir.path());

        assert_eq!(
            cards[0].word_audio_sha256,
            Some(compute_file_sha256(&word_wav)?)
        );
        assert_eq!(
            cards[0].sentence_audio_sha256,
            Some(compute_file_sha256(&sent_wav)?)
        );
        assert_eq!(cards[1].word_audio_sha256, None);
        assert_eq!(
            cards[1].sentence_audio_sha256,
            Some(compute_file_sha256(&sent_wav)?)
        );
        Ok(())
    }

    #[test]
    fn validate_deck_cards_aggregates_counts_across_word_and_sentence_clips() -> Result<()> {
        let dir = TempDir::new()?;
        write_wav(&dir.path().join("clean.wav"), 16_000, 400, 0.4)?;
        write_wav(&dir.path().join("short.wav"), 16_000, 80, 0.4)?;
        write_wav(&dir.path().join("clipped.wav"), 16_000, 350, 2.0)?;

        let mut cards = vec![
            sample_card(1, "clean.wav", Some("clean.wav")),
            sample_card(2, "short.wav", Some("missing.wav")),
            sample_card(3, "clipped.wav", None),
        ];

        let report = validate_deck_cards(&mut cards, dir.path());
        assert_eq!(report.total_cards, 3);
        assert_eq!(report.total_clips_checked, 5);
        assert_eq!(report.flagged_cards, 2);
        assert_eq!(report.missing_files, 1);
        assert_eq!(report.too_short_clips, 1);
        assert_eq!(report.clipped_clips, 1);
        assert_eq!(report.decode_failures, 0);
        assert!(cards[0].audio_issues.is_empty());
        assert_eq!(cards[1].audio_issues.len(), 2);
        assert_eq!(cards[2].audio_issues.len(), 1);
        Ok(())
    }

    #[test]
    fn parallel_validator_reuses_unchanged_file_hashes_and_invalidates_on_change() -> Result<()> {
        let dir = TempDir::new()?;
        let word_path = dir.path().join("word.wav");
        let sent_path = dir.path().join("sent.wav");
        write_wav(&word_path, 16_000, 350, 0.4)?;
        write_wav(&sent_path, 16_000, 450, 0.4)?;

        let mut cards = vec![sample_card(1, "word.wav", Some("sent.wav"))];
        let progress_calls = AtomicUsize::new(0);
        let (r1, new_entries, hits1) = validate_deck_cards_with_cache_and_progress(
            &mut cards,
            dir.path(),
            &HashMap::new(),
            |_, _| {
                progress_calls.fetch_add(1, Ordering::Relaxed);
            },
        );
        assert_eq!(r1.flagged_cards, 0);
        assert_eq!(hits1, 0);
        assert_eq!(new_entries.len(), 2);
        assert!(progress_calls.load(Ordering::Relaxed) >= 1);

        let cache: HashMap<String, CachedAudioFileValidation> = new_entries
            .into_iter()
            .map(|e| (e.file_path.clone(), e))
            .collect();

        // Second run with unchanged files hits cache for both clips without re-hashing.
        let mut cards2 = vec![sample_card(1, "word.wav", Some("sent.wav"))];
        let (r2, new2, hits2) = validate_deck_cards_with_cache_and_progress(
            &mut cards2,
            dir.path(),
            &cache,
            |_, _| {},
        );
        assert_eq!(r2.flagged_cards, 0);
        assert_eq!(hits2, 2);
        assert!(new2.is_empty());
        assert_eq!(cards2[0].word_audio_sha256, cards[0].word_audio_sha256);

        // Changing file contents/size invalidates only the modified clip.
        write_wav(&word_path, 16_000, 100, 0.4)?;
        let mut cards3 = vec![sample_card(1, "word.wav", Some("sent.wav"))];
        let (r3, new3, hits3) = validate_deck_cards_with_cache_and_progress(
            &mut cards3,
            dir.path(),
            &cache,
            |_, _| {},
        );
        assert_eq!(r3.too_short_clips, 1);
        assert_eq!(hits3, 1);
        assert_eq!(new3.len(), 1);
        assert_ne!(cards3[0].word_audio_sha256, cards[0].word_audio_sha256);
        assert_eq!(cards3[0].sentence_audio_sha256, cards[0].sentence_audio_sha256);
        Ok(())
    }
}
