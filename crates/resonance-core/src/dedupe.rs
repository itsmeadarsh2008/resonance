//! Deduplication (SPEC §6.3).
//!
//! `dedupe_key = sha256(user_id ‖ floor(listened_at / 1s) ‖
//! norm(artist) ‖ norm(track))`
//!
//! Exact duplicates are idempotent no-ops counted as *accepted* so retried
//! requests converge.

use sha2::{Digest, Sha256};
use uuid::Uuid;

/// Normalize a raw artist/track string for dedupe comparison: trim,
/// lowercase, collapse inner whitespace.
pub fn normalize_field(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Compute the hex-encoded dedupe key for a listen.
pub fn dedupe_key(user_id: &Uuid, listened_at_secs: i64, artist: &str, track: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(user_id.as_bytes());
    hasher.update(listened_at_secs.to_le_bytes());
    hasher.update(normalize_field(artist).as_bytes());
    hasher.update([0u8]);
    hasher.update(normalize_field(track).as_bytes());
    hex::encode(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalization_trims_case_and_whitespace() {
        assert_eq!(normalize_field("  SlowDIVE\t Alison  "), "slowdive alison");
    }

    #[test]
    fn identical_submissions_share_a_key() {
        let user = Uuid::now_v7();
        let a = dedupe_key(&user, 1_700_000_000, "Slowdive", "Alison");
        let b = dedupe_key(&user, 1_700_000_000, "  slowdive ", "ALISON");
        assert_eq!(a, b);
    }

    #[test]
    fn key_differs_per_user_second_artist_track() {
        let user = Uuid::now_v7();
        let base = dedupe_key(&user, 1_700_000_000, "Slowdive", "Alison");
        assert_ne!(
            base,
            dedupe_key(&Uuid::now_v7(), 1_700_000_000, "Slowdive", "Alison")
        );
        assert_ne!(base, dedupe_key(&user, 1_700_000_001, "Slowdive", "Alison"));
        assert_ne!(
            base,
            dedupe_key(&user, 1_700_000_000, "My Bloody Valentine", "Alison")
        );
        assert_ne!(
            base,
            dedupe_key(&user, 1_700_000_000, "Slowdive", "Alisonnn")
        );
    }
}
