// SPDX-License-Identifier: MPL-2.0

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Duration, Utc};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::anki::validator::resolve_media_path;

/// Generates a high-entropy lowercase hex secret token using OS-random UUID v4 pairs.
pub fn generate_secret_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

/// Computes the lowercase hex SHA-256 digest of a raw byte slice.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

/// Computes the lowercase hex SHA-256 digest of a plaintext bearer or pairing token.
pub fn hash_token(token: &str) -> String {
    sha256_hex(token.as_bytes())
}

/// Performs constant-time equality comparison between two byte slices.
pub fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    let max_len = left.len().max(right.len());
    let mut diff = u8::from(left.len() != right.len());
    for idx in 0..max_len {
        let a = left.get(idx).copied().unwrap_or(0);
        let b = right.get(idx).copied().unwrap_or(0);
        diff |= a ^ b;
    }
    diff == 0
}

/// Validates that `value` is a canonical 64-character lowercase hexadecimal SHA-256 digest.
pub fn is_valid_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Safely resolves a single media filename inside `media_dir` and verifies canonical containment.
pub fn resolve_safe_media_path(media_dir: &Path, filename: &str) -> Result<PathBuf> {
    let trimmed = filename.trim();
    if trimmed.contains('/') || trimmed.contains('\\') {
        bail!("Media filename cannot contain path separators");
    }
    let joined = resolve_media_path(media_dir, trimmed)
        .context("Media filename is empty or contains unsafe path components")?;

    let canonical_root = fs::canonicalize(media_dir).with_context(|| {
        format!(
            "Failed to canonicalize media directory {}",
            media_dir.display()
        )
    })?;
    let canonical_file = fs::canonicalize(&joined)
        .with_context(|| format!("Media file does not exist at {}", joined.display()))?;
    if !canonical_file.starts_with(&canonical_root) {
        bail!("Resolved media path escapes the configured media directory");
    }
    Ok(canonical_file)
}

#[derive(Debug, Clone)]
struct PendingPairingToken {
    token_hash: String,
    expires_at: DateTime<Utc>,
    used: bool,
}

/// Thread-safe manager issuing and atomically consuming single-use QR pairing tokens.
#[derive(Debug)]
pub struct PairingTokenManager {
    ttl: Duration,
    pending: Mutex<Option<PendingPairingToken>>,
}

impl PairingTokenManager {
    /// Creates a new pairing token manager whose issued tokens expire after `ttl_secs`.
    pub fn new(ttl_secs: u64) -> Self {
        let clamped_secs = i64::try_from(ttl_secs).unwrap_or(i64::MAX);
        Self {
            ttl: Duration::seconds(clamped_secs),
            pending: Mutex::new(None),
        }
    }

    /// Issues a fresh single-use pairing token, replacing any previously active token.
    pub fn issue_token(&self, now: DateTime<Utc>) -> Result<(String, DateTime<Utc>)> {
        let token = generate_secret_token();
        let expires_at = now + self.ttl;
        let mut guard = self
            .pending
            .lock()
            .map_err(|_| anyhow::anyhow!("Pairing token manager lock poisoned"))?;
        *guard = Some(PendingPairingToken {
            token_hash: hash_token(&token),
            expires_at,
            used: false,
        });
        Ok((token, expires_at))
    }

    /// Atomically verifies and consumes `candidate_token` if active, unused, and unexpired.
    pub fn consume_if_valid(&self, candidate_token: &str, now: DateTime<Utc>) -> Result<()> {
        let candidate = candidate_token.trim();
        if candidate.is_empty() {
            bail!("Pairing token cannot be empty");
        }
        let candidate_hash = hash_token(candidate);

        let mut guard = self
            .pending
            .lock()
            .map_err(|_| anyhow::anyhow!("Pairing token manager lock poisoned"))?;
        let Some(pending) = guard.as_mut() else {
            bail!("No active pairing token; open the QR pairing dialog to issue one");
        };
        if pending.used {
            bail!("Pairing token has already been used");
        }
        if now > pending.expires_at {
            *guard = None;
            bail!("Pairing token has expired");
        }
        if !constant_time_eq(pending.token_hash.as_bytes(), candidate_hash.as_bytes()) {
            bail!("Invalid pairing token");
        }

        pending.used = true;
        *guard = None;
        Ok(())
    }

    /// Invalidates any active unconsumed pairing token immediately.
    pub fn invalidate(&self) {
        if let Ok(mut guard) = self.pending.lock() {
            *guard = None;
        }
    }

    /// Returns the expiration timestamp of an active unused token if still valid at `now`.
    pub fn active_expires_at(&self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        let guard = self.pending.lock().ok()?;
        let pending = guard.as_ref()?;
        if !pending.used && now <= pending.expires_at {
            Some(pending.expires_at)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use tempfile::tempdir;

    use super::*;
    use crate::models::sample_time;

    #[test]
    fn token_generation_hashing_and_constant_time_comparison_work() {
        let mut seen = HashSet::new();
        for _ in 0..32 {
            let tok = generate_secret_token();
            assert_eq!(tok.len(), 64);
            assert!(is_valid_sha256_hex(&tok));
            assert!(seen.insert(tok));
        }

        let hash_a = hash_token("alpha-token");
        let hash_b = hash_token("beta-token");
        assert!(is_valid_sha256_hex(&hash_a));
        assert!(constant_time_eq(hash_a.as_bytes(), hash_a.as_bytes()));
        assert!(!constant_time_eq(hash_a.as_bytes(), hash_b.as_bytes()));
        assert!(!constant_time_eq(b"short", b"longer"));
    }

    #[test]
    fn pairing_token_manager_enforces_single_use_expiry_and_regeneration() -> Result<()> {
        let now = sample_time();
        let manager = PairingTokenManager::new(120);
        assert_eq!(manager.active_expires_at(now), None);

        let (tok1, exp1) = manager.issue_token(now)?;
        assert_eq!(manager.active_expires_at(now), Some(exp1));
        assert!(manager.consume_if_valid("wrong-token", now).is_err());

        // Issuing a second token invalidates the first.
        let (tok2, _) = manager.issue_token(now + Duration::seconds(5))?;
        assert!(manager.consume_if_valid(&tok1, now + Duration::seconds(6)).is_err());
        manager.consume_if_valid(&tok2, now + Duration::seconds(6))?;

        // Single-use: second consumption fails.
        assert!(manager.consume_if_valid(&tok2, now + Duration::seconds(7)).is_err());
        assert_eq!(manager.active_expires_at(now + Duration::seconds(7)), None);

        // Expiry rejection.
        let (tok3, _) = manager.issue_token(now)?;
        assert!(
            manager
                .consume_if_valid(&tok3, now + Duration::seconds(121))
                .is_err()
        );

        // Manual invalidation clears active token.
        let (tok4, _) = manager.issue_token(now)?;
        manager.invalidate();
        assert!(manager.consume_if_valid(&tok4, now).is_err());
        Ok(())
    }

    #[test]
    fn sha256_validator_and_safe_media_path_reject_traversal() -> Result<()> {
        assert!(is_valid_sha256_hex(&sha256_hex(b"hello")));
        assert!(!is_valid_sha256_hex(&sha256_hex(b"hello").to_uppercase()));
        assert!(!is_valid_sha256_hex("not-hex"));

        let dir = tempdir()?;
        let media = dir.path().join("collection.media");
        fs::create_dir_all(&media)?;
        let clip = media.join("mizu.wav");
        fs::write(&clip, b"RIFF")?;
        let outside = dir.path().join("secret.txt");
        fs::write(&outside, b"nope")?;

        let resolved = resolve_safe_media_path(&media, "mizu.wav")?;
        assert_eq!(resolved, fs::canonicalize(&clip)?);

        assert!(resolve_safe_media_path(&media, "../secret.txt").is_err());
        assert!(resolve_safe_media_path(&media, "sub/mizu.wav").is_err());
        assert!(resolve_safe_media_path(&media, r"..\secret.txt").is_err());
        assert!(resolve_safe_media_path(&media, "").is_err());
        Ok(())
    }
}
