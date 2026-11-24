//! Exporters: lossless JSONL, CSV, ListenBrainz JSON, Last.fm-style JSON (§12.2).

use resonance_db::listens;
use rusqlite::Connection;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ExportError {
    #[error("database error: {0}")]
    Db(#[from] resonance_db::DbError),
    #[error("unknown format: {0}")]
    Format(String),
}

/// Lossless export: every listen with raw + resolved + metadata.
pub fn to_jsonl(conn: &Connection, user_id: &str) -> Result<String, ExportError> {
    let rows = listens::recent_listens(conn, user_id, i64::MAX, None)?;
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

pub fn to_csv(conn: &Connection, user_id: &str) -> Result<String, ExportError> {
    let rows = listens::recent_listens(conn, user_id, i64::MAX, None)?;
    let mut writer = csv::Writer::from_writer(Vec::new());
    writer.write_record(["listened_at", "artist", "track", "album"]).unwrap();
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
pub fn to_listenbrainz(conn: &Connection, user_id: &str) -> Result<String, ExportError> {
    let rows = listens::recent_listens(conn, user_id, i64::MAX, None)?;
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
pub fn to_lastfm(conn: &Connection, username: &str, user_id: &str) -> Result<String, ExportError> {
    let rows = listens::recent_listens(conn, user_id, i64::MAX, None)?;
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
    Ok(serde_json::json!({ "recenttracks": { "@attr": { "user": username }, "track": tracks } }).to_string())
}

pub fn export(
    conn: &Connection,
    username: &str,
    user_id: &str,
    format: &str,
) -> Result<(String, &'static str), ExportError> {
    match format {
        "jsonl" => Ok((to_jsonl(conn, user_id)?, "application/x-ndjson")),
        "csv" => Ok((to_csv(conn, user_id)?, "text/csv")),
        "listenbrainz" => Ok((to_listenbrainz(conn, user_id)?, "application/json")),
        "lastfm" => Ok((to_lastfm(conn, username, user_id)?, "application/json")),
        other => Err(ExportError::Format(other.to_string())),
    }
}
