//! Canonical listen model (SPEC §5).
//!
//! A listen keeps the as-submitted strings forever (`raw_*`) plus the
//! resolved entity IDs. Resolution may improve later; the original is never
//! lost. UUIDv7 is used for every internal entity ID.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Where a listen came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListenSource {
    Lastfm2,
    As12,
    Listenbrainz,
    Native,
    /// `plugin:<id>` for source plugins (§7.4 `source.poll/push`).
    Plugin(String),
}

/// A single scrobble: raw submission + resolution result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Listen {
    pub id: Uuid,
    pub user_id: Uuid,
    pub listened_at: DateTime<Utc>,
    /// Resolved recording ID (None until the async resolver runs, §6.1).
    pub recording_id: Option<Uuid>,
    pub raw_artist: String,
    pub raw_track: String,
    pub raw_album: Option<String>,
    pub raw_album_artist: Option<String>,
    pub duration_ms: Option<u32>,
    pub source: ListenSource,
    pub client: Option<String>,
    pub additional: serde_json::Value,
    /// Hex-encoded sha256 dedupe key (§6.3).
    pub dedupe_key: String,
}

impl Listen {
    /// Build a new unresolved listen (resolution happens async, §6.1).
    pub fn new(
        user_id: Uuid,
        listened_at: DateTime<Utc>,
        raw_artist: String,
        raw_track: String,
        source: ListenSource,
        dedupe_key: String,
    ) -> Self {
        Self {
            id: Uuid::now_v7(),
            user_id,
            listened_at,
            recording_id: None,
            raw_artist,
            raw_track,
            raw_album: None,
            raw_album_artist: None,
            duration_ms: None,
            source,
            client: None,
            additional: serde_json::Value::Object(Default::default()),
            dedupe_key,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_listen_is_unresolved_and_has_v7_id() {
        let listen = Listen::new(
            Uuid::now_v7(),
            Utc::now(),
            "Slowdive".to_string(),
            "Alison".to_string(),
            ListenSource::Lastfm2,
            "key".to_string(),
        );
        assert!(listen.recording_id.is_none());
        assert_eq!(listen.id.get_version(), Some(uuid::Version::SortRand));
    }
}
