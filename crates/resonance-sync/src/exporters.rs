//! Exporters: lossless JSONL, CSV, ListenBrainz JSON, Last.fm-style JSON (§12.2).

use resonance_db::{db::Db, listens};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ExportError {
    #[error("database error: {0}")]
    Db(#[from] resonance_db::DbError),
    #[error("unknown format: {0}")]
    Format(String),
}

/// Lossless export: every listen with raw + resolved + metadata.
pub async fn to_jsonl(db: &Db, user_id: &str) -> Result<String, ExportError> {
    let rows = listens::recent_listens(db, user_id, i64::MAX, None).await?;
    let mut out = String::new();
    for r in rows {
        out.push_str(
            &serde_json::json!({
                "id": r.id,
                "listened_at": r.listened_at,
                "artist": r.raw_artist,
                "track": r.raw_track,
                "album": r.raw_album,
                "recording_id": r.recording_id,
            })
            .to_string(),
        );
        out.push('\n');
    }
    Ok(out)
}

pub async fn to_csv(db: &Db, user_id: &str) -> Result<String, ExportError> {
    let rows = listens::recent_listens(db, user_id, i64::MAX, None).await?;
    let mut writer = csv::Writer::from_writer(Vec::new());
    writer
        .write_record(["listened_at", "artist", "track", "album"])
        .unwrap();
    for r in &rows {
        writer
            .write_record([
                r.listened_at.to_string(),
                r.raw_artist.clone(),
                r.raw_track.clone(),
                r.raw_album.clone().unwrap_or_default(),
            ])
            .unwrap();
    }
    Ok(String::from_utf8(writer.into_inner().unwrap()).unwrap())
}

/// ListenBrainz-format JSON: `[{listened_at, track_metadata}]`.
pub async fn to_listenbrainz(db: &Db, user_id: &str) -> Result<String, ExportError> {
    let rows = listens::recent_listens(db, user_id, i64::MAX, None).await?;
    let items: Vec<_> = rows
        .iter()
        .map(|r| {
            serde_json::json!({
                "listened_at": r.listened_at,
                "track_metadata": {
                    "artist_name": r.raw_artist,
                    "track_name": r.raw_track,
                    "release_name": r.raw_album,
                }
            })
        })
        .collect();
    Ok(serde_json::to_string(&items).unwrap())
}

/// Last.fm-style JSON (`user.getRecentTracks` shape) for client migration.
pub async fn to_lastfm(db: &Db, username: &str, user_id: &str) -> Result<String, ExportError> {
    let rows = listens::recent_listens(db, user_id, i64::MAX, None).await?;
    let tracks: Vec<_> = rows
        .iter()
        .map(|r| {
            serde_json::json!({
                "artist": { "#text": r.raw_artist },
                "name": r.raw_track,
                "album": { "#text": r.raw_album },
                "date": { "@attr": { "uts": r.listened_at.to_string() } },
            })
        })
        .collect();
    Ok(
        serde_json::json!({ "recenttracks": { "@attr": { "user": username }, "track": tracks } })
            .to_string(),
    )
}

pub async fn export(
    db: &Db,
    username: &str,
    user_id: &str,
    format: &str,
) -> Result<(String, &'static str), ExportError> {
    match format {
        "jsonl" => Ok((to_jsonl(db, user_id).await?, "application/x-ndjson")),
        "csv" => Ok((to_csv(db, user_id).await?, "text/csv")),
        "listenbrainz" => Ok((to_listenbrainz(db, user_id).await?, "application/json")),
        "lastfm" => Ok((to_lastfm(db, username, user_id).await?, "application/json")),
        other => Err(ExportError::Format(other.to_string())),
    }
}
