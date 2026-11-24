//! Importers: Last.fm pull, ListenBrainz JSON, Spotify history, CSV (§12.1).

use resonance_db::{listens, social};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ImportError {
    #[error("parse error: {0}")]
    Parse(String),
    #[error("fetch error: {0}")]
    Fetch(String),
    #[error("database error: {0}")]
    Db(#[from] resonance_db::DbError),
}

/// One normalized listen candidate from any source.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Draft {
    pub artist: String,
    pub track: String,
    pub album: Option<String>,
    pub listened_at: i64,
    pub duration_ms: Option<i64>,
    pub source: String,
}

/// Run drafts through ingest: idempotent, counted, checkpointed.
pub fn run_drafts(
    conn: &Connection,
    import_id: &str,
    user_id: &str,
    drafts: &[Draft],
    dry_run: bool,
) -> Result<ImportReport, ImportError> {
    let mut inserted = 0i64;
    let mut duplicates = 0i64;
    let mut skipped = 0i64;
    if !dry_run {
        for d in drafts {
            if d.artist.trim().is_empty() || d.track.trim().is_empty() || d.listened_at <= 0 {
                skipped += 1;
                continue;
            }
            let ins = listens::ListenInsert {
                user_id: user_id.to_string(),
                listened_at: d.listened_at,
                raw_artist: d.artist.clone(),
                raw_track: d.track.clone(),
                raw_album: d.album.clone(),
                raw_album_artist: None,
                duration_ms: d.duration_ms,
                source: d.source.clone(),
                client: None,
                additional: "{}".into(),
                visibility: 0,
            };
            let (_, fresh) = listens::insert_listen(conn, &ins)?;
            if fresh {
                inserted += 1;
            } else {
                duplicates += 1;
            }
        }
        let report = serde_json::json!({ "inserted": inserted, "duplicates": duplicates, "skipped": skipped });
        social::update_import(
            conn,
            import_id,
            "completed",
            None,
            Some(&report.to_string()),
        )?;
    }
    Ok(ImportReport { inserted, duplicates, skipped })
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportReport {
    pub inserted: i64,
    pub duplicates: i64,
    pub skipped: i64,
}

// --- ListenBrainz export JSON --------------------------------------------

#[derive(Debug, Deserialize)]
struct LbListen {
    listened_at: Option<i64>,
    track_metadata: Option<LbMeta>,
}

#[derive(Debug, Deserialize)]
struct LbMeta {
    artist_name: Option<String>,
    track_name: Option<String>,
    release_name: Option<String>,
    additional_info: Option<serde_json::Value>,
}

/// Parse a ListenBrainz JSON/JSONL export.
pub fn parse_listenbrainz(text: &str, source: &str) -> Result<Vec<Draft>, ImportError> {
    // Accept one JSON array or JSONL.
    let items: Vec<LbListen> = if text.trim_start().starts_with('[') {
        serde_json::from_str(text).map_err(|e| ImportError::Parse(e.to_string()))?
    } else {
        text.lines()
            .filter(|l| !l.trim().is_empty())
            .map(serde_json::from_str)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e: serde_json::Error| ImportError::Parse(e.to_string()))?
    };
    Ok(items
        .into_iter()
        .filter_map(|l| {
            let m = l.track_metadata?;
            Some(Draft {
                artist: m.artist_name?,
                track: m.track_name?,
                album: m.release_name,
                listened_at: l.listened_at?,
                duration_ms: m
                    .additional_info
                    .as_ref()
                    .and_then(|a| a.get("duration_ms"))
                    .and_then(|d| d.as_i64()),
                source: source.to_string(),
            })
        })
        .collect())
}

// --- Spotify extended history --------------------------------------------

#[derive(Debug, Deserialize)]
struct SpotifyRow {
    ts: Option<String>,
    ms_played: Option<i64>,
    master_metadata_track_name: Option<String>,
    master_metadata_album_artist_name: Option<String>,
    master_metadata_album_album_name: Option<String>,
}

/// Parse Spotify extended-streaming-history JSON (filter <30 s plays).
pub fn parse_spotify(text: &str) -> Result<Vec<Draft>, ImportError> {
    let rows: Vec<SpotifyRow> =
        serde_json::from_str(text).map_err(|e| ImportError::Parse(e.to_string()))?;
    let mut out = Vec::new();
    for r in rows {
        if r.ms_played.unwrap_or(0) < 30_000 {
            continue;
        }
        let (Some(track), Some(artist)) =
            (r.master_metadata_track_name, r.master_metadata_album_artist_name)
        else {
            continue;
        };
        if track.is_empty() || artist.is_empty() {
            continue;
        }
        let listened_at = r
            .ts
            .as_deref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|d| d.timestamp())
            .unwrap_or(0);
        out.push(Draft {
            artist,
            track,
            album: r.master_metadata_album_album_name,
            listened_at,
            duration_ms: r.ms_played,
            source: "import:spotify".into(),
        });
    }
    Ok(out)
}

// --- Generic CSV ----------------------------------------------------------

/// Parse CSV with a header row. Expected columns: artist, track, album?,
/// listened_at? (unix or RFC 3339), duration_ms?/duration? (seconds or ms).
pub fn parse_csv(text: &str, source: &str) -> Result<Vec<Draft>, ImportError> {
    let mut reader = csv::Reader::from_reader(text.as_bytes());
    let headers: Vec<String> = reader
        .headers()
        .map_err(|e| ImportError::Parse(e.to_string()))?
        .iter()
        .map(|h| h.to_lowercase())
        .collect();
    let col = |name: &str| headers.iter().position(|h| h == name);
    let (Some(ai), Some(ti)) = (col("artist"), col("track")) else {
        return Err(ImportError::Parse("csv needs artist and track columns".into()));
    };
    let album_i = col("album");
    let ts_i = col("listened_at").or_else(|| col("timestamp"));
    let dur_i = col("duration_ms").or_else(|| col("duration"));
    let mut out = Vec::new();
    for row in reader.records() {
        let row = row.map_err(|e| ImportError::Parse(e.to_string()))?;
        let get = |i: Option<usize>| i.and_then(|i| row.get(i)).unwrap_or("").to_string();
        let listened_at = get(ts_i)
            .parse::<i64>()
            .ok()
            .or_else(|| {
                chrono::DateTime::parse_from_rfc3339(&get(ts_i))
                    .ok()
                    .map(|d| d.timestamp())
            })
            .unwrap_or(0);
        let duration_ms = get(dur_i).parse::<i64>().ok().map(|d| {
            if d > 0 && d < 10_000 {
                d * 1000 // seconds → ms heuristic
            } else {
                d
            }
        });
        out.push(Draft {
            artist: get(Some(ai)),
            track: get(Some(ti)),
            album: album_i.map(|_| get(album_i)).filter(|a| !a.is_empty()),
            listened_at,
            duration_ms,
            source: source.to_string(),
        });
    }
    Ok(out)
}

// --- Last.fm pull ----------------------------------------------------------

/// Fetch one page of `user.getRecentTracks` from a compatible server.
pub async fn fetch_lastfm_page(
    base_url: &str,
    username: &str,
    api_key: &str,
    page: u32,
) -> Result<(Vec<Draft>, u32), ImportError> {
    let url = format!(
        "{}/2.0/?method=user.getRecentTracks&user={}&api_key={}&format=json&page={}&limit=200",
        base_url.trim_end_matches('/'),
        username,
        api_key,
        page
    );
    let value: serde_json::Value = reqwest::Client::new()
        .get(&url)
        .send()
        .await
        .map_err(|e| ImportError::Fetch(e.to_string()))?
        .json()
        .await
        .map_err(|e| ImportError::Fetch(e.to_string()))?;
    let recent = &value["recenttracks"];
    let total_pages: u32 = recent["@attr"]["totalPages"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .unwrap_or(page);
    let mut tracks = recent["track"].clone();
    if tracks.is_object() {
        tracks = serde_json::Value::Array(vec![tracks]);
    }
    let mut out = Vec::new();
    for t in tracks.as_array().cloned().unwrap_or_default() {
        if t.get("@attr").and_then(|a| a.get("nowplaying")).is_some() {
            continue;
        }
        let artist = t["artist"]["#text"].as_str().or(t["artist"].as_str()).unwrap_or("");
        let track = t["name"].as_str().unwrap_or("");
        let listened_at: i64 = t["date"]["uts"]
            .as_str()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        if artist.is_empty() || track.is_empty() || listened_at <= 0 {
            continue;
        }
        out.push(Draft {
            artist: artist.to_string(),
            track: track.to_string(),
            album: t["album"]["#text"].as_str().map(|s| s.to_string()),
            listened_at,
            duration_ms: None,
            source: "import:lastfm".into(),
        });
    }
    Ok((out, total_pages))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lb_json_and_jsonl_parse() {
        let arr = r#"[{"listened_at": 100, "track_metadata": {"artist_name": "A", "track_name": "T"}}]"#;
        assert_eq!(parse_listenbrainz(arr, "lb").unwrap().len(), 1);
        let jsonl = "{\"listened_at\": 100, \"track_metadata\": {\"artist_name\": \"A\", \"track_name\": \"T\"}}\n";
        assert_eq!(parse_listenbrainz(jsonl, "lb").unwrap().len(), 1);
    }

    #[test]
    fn spotify_filters_short_plays() {
        let text = r#"[
          {"ts": "2024-01-01T00:00:00Z", "ms_played": 5000, "master_metadata_track_name": "X", "master_metadata_album_artist_name": "Y"},
          {"ts": "2024-01-01T00:01:00Z", "ms_played": 200000, "master_metadata_track_name": "X", "master_metadata_album_artist_name": "Y"}
        ]"#;
        let drafts = parse_spotify(text).unwrap();
        assert_eq!(drafts.len(), 1);
        assert_eq!(drafts[0].listened_at, 1704067260);
    }

    #[test]
    fn csv_column_mapping() {
        let text = "artist,track,album,listened_at\nSlowdive,Alison,Souvlaki,1700000000\n";
        let drafts = parse_csv(text, "csv").unwrap();
        assert_eq!(drafts.len(), 1);
        assert_eq!(drafts[0].album.as_deref(), Some("Souvlaki"));
    }

    #[test]
    fn run_drafts_is_idempotent() {
        let conn = resonance_db::open(":memory:").unwrap();
        let uid = resonance_db::users::create_user(&conn, "u", "U", "password1", "user")
            .unwrap()
            .id;
        let id = social::create_import(&conn, &uid, "test", false).unwrap();
        let drafts = vec![Draft {
            artist: "A".into(),
            track: "T".into(),
            album: None,
            listened_at: 100,
            duration_ms: None,
            source: "t".into(),
        }];
        let r1 = run_drafts(&conn, &id, &uid, &drafts, false).unwrap();
        let r2 = run_drafts(&conn, &id, &uid, &drafts, false).unwrap();
        assert_eq!((r1.inserted, r2.duplicates), (1, 1));
        let dry = run_drafts(&conn, &id, &uid, &drafts, true).unwrap();
        assert_eq!((dry.inserted, dry.duplicates), (0, 0));
    }
}
