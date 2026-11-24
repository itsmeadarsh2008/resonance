//! Scrobble acceptance rules (SPEC §4.1.4).
//!
//! The server does not judge taste — it enforces sanity: required fields,
//! batch cap, timestamp window, and the `ignoredMessage` codes clients
//! display.

use chrono::{DateTime, Utc};
use thiserror::Error;

/// Maximum scrobbles per `track.scrobble` request.
pub const MAX_BATCH: usize = 50;
/// Realtime path rejects timestamps more than this far in the future.
pub const MAX_FUTURE_SKEW_SECS: i64 = 5 * 60;
/// Realtime path rejects timestamps older than this (import path has no cap).
pub const MAX_AGE_SECS: i64 = 14 * 24 * 60 * 60;

/// One submitted scrobble before persistence.
#[derive(Debug, Clone)]
pub struct ScrobbleDraft {
    pub artist: String,
    pub track: String,
    pub timestamp: i64,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub track_number: Option<u32>,
    pub mbid: Option<String>,
    pub duration_secs: Option<u32>,
    pub chosen_by_user: bool,
    pub context: Option<String>,
    pub stream_id: Option<String>,
}

/// Why a scrobble was ignored (`ignoredMessage.code`, §4.1.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IgnoredReason {
    /// `1` artist ignored.
    ArtistIgnored = 1,
    /// `2` track ignored.
    TrackIgnored = 2,
    /// `3` timestamp too old.
    TimestampTooOld = 3,
    /// `4` timestamp too new.
    TimestampTooNew = 4,
    /// `5` daily limit exceeded.
    DailyLimitExceeded = 5,
}

/// Per-scrobble outcome. Retried duplicates are `Accepted` (idempotent
/// no-ops, §6.3), never errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScrobbleOutcome {
    Accepted,
    Ignored(IgnoredReason),
}

/// Validation failures: malformed requests, not judgement calls.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ScrobbleValidationError {
    #[error("batch exceeds 50 scrobbles")]
    BatchTooLarge,
    #[error("artist is required")]
    MissingArtist,
    #[error("track is required")]
    MissingTrack,
    #[error("timestamp is required")]
    MissingTimestamp,
}

/// Validate batch size and required fields (SPEC §4.1.4).
pub fn validate_batch(drafts: &[ScrobbleDraft]) -> Result<(), ScrobbleValidationError> {
    if drafts.len() > MAX_BATCH {
        return Err(ScrobbleValidationError::BatchTooLarge);
    }
    for draft in drafts {
        if draft.artist.trim().is_empty() {
            return Err(ScrobbleValidationError::MissingArtist);
        }
        if draft.track.trim().is_empty() {
            return Err(ScrobbleValidationError::MissingTrack);
        }
        if draft.timestamp <= 0 {
            return Err(ScrobbleValidationError::MissingTimestamp);
        }
    }
    Ok(())
}

/// Apply the realtime timestamp window to one draft.
///
/// `now` is injected so tests control time. The import path (native /
/// ListenBrainz `import`) bypasses this and has no age limit.
pub fn check_timestamp(draft: &ScrobbleDraft, now: DateTime<Utc>) -> ScrobbleOutcome {
    let now_secs = now.timestamp();
    if draft.timestamp > now_secs + MAX_FUTURE_SKEW_SECS {
        return ScrobbleOutcome::Ignored(IgnoredReason::TimestampTooNew);
    }
    if draft.timestamp < now_secs - MAX_AGE_SECS {
        return ScrobbleOutcome::Ignored(IgnoredReason::TimestampTooOld);
    }
    ScrobbleOutcome::Accepted
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 24, 12, 0, 0).unwrap()
    }

    fn draft(timestamp: i64) -> ScrobbleDraft {
        ScrobbleDraft {
            artist: "Slowdive".to_string(),
            track: "Alison".to_string(),
            timestamp,
            album: None,
            album_artist: None,
            track_number: None,
            mbid: None,
            duration_secs: None,
            chosen_by_user: false,
            context: None,
            stream_id: None,
        }
    }

    #[test]
    fn batch_cap_is_50() {
        let drafts: Vec<_> = (0..51).map(|i| draft(now().timestamp() - i)).collect();
        assert_eq!(
            validate_batch(&drafts),
            Err(ScrobbleValidationError::BatchTooLarge)
        );
        assert!(validate_batch(&drafts[..50]).is_ok());
    }

    #[test]
    fn required_fields_rejected() {
        let mut missing_artist = draft(now().timestamp());
        missing_artist.artist = "  ".to_string();
        assert_eq!(
            validate_batch(&[missing_artist]),
            Err(ScrobbleValidationError::MissingArtist)
        );
        let mut missing_track = draft(now().timestamp());
        missing_track.track = String::new();
        assert_eq!(
            validate_batch(&[missing_track]),
            Err(ScrobbleValidationError::MissingTrack)
        );
    }

    #[test]
    fn timestamp_window() {
        let n = now();
        assert_eq!(
            check_timestamp(&draft(n.timestamp()), n),
            ScrobbleOutcome::Accepted
        );
        assert_eq!(
            check_timestamp(&draft(n.timestamp() + MAX_FUTURE_SKEW_SECS + 1), n),
            ScrobbleOutcome::Ignored(IgnoredReason::TimestampTooNew)
        );
        assert_eq!(
            check_timestamp(&draft(n.timestamp() - MAX_AGE_SECS - 1), n),
            ScrobbleOutcome::Ignored(IgnoredReason::TimestampTooOld)
        );
        // Boundary values are accepted.
        assert_eq!(
            check_timestamp(&draft(n.timestamp() + MAX_FUTURE_SKEW_SECS), n),
            ScrobbleOutcome::Accepted
        );
    }
}
