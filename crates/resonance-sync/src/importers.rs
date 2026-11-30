//! Importers: Last.fm pull, ListenBrainz JSON, Spotify history, CSV (§12.1).

use resonance_db::{db::Db, listens, social};
use serde::{Deserialize, Serialize};
use std::time::Duration;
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
pub async fn run_drafts(
    db: &Db,
    import_id: &str,
    user_id: &str,
    drafts: &[Draft],
    dry_run: bool,
) -> Result<ImportReport, ImportError> {
    let report = ingest_drafts(db, user_id, drafts, dry_run).await?;
    let report_json =
        serde_json::to_string(&report).map_err(|e| ImportError::Parse(e.to_string()))?;
    social::update_import(db, import_id, "completed", None, Some(&report_json)).await?;
    Ok(report)
}

/// Ingest one batch without changing the import job's status.
pub async fn ingest_drafts(
    db: &Db,
    user_id: &str,
    drafts: &[Draft],
    dry_run: bool,
) -> Result<ImportReport, ImportError> {
    let mut inserted = 0i64;
    let mut duplicates = 0i64;
    let mut skipped = 0i64;
    for d in drafts {
        if d.artist.trim().is_empty() || d.track.trim().is_empty() || d.listened_at <= 0 {
            skipped += 1;
            continue;
        }
        if dry_run {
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
        let (_, fresh) = listens::insert_listen(db, &ins).await?;
        if fresh {
            inserted += 1;
        } else {
            duplicates += 1;
        }
    }
    Ok(ImportReport {
        inserted,
        duplicates,
        skipped,
    })
}

#[derive(Debug, Clone, Default, Serialize)]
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
        let (Some(track), Some(artist)) = (
            r.master_metadata_track_name,
            r.master_metadata_album_artist_name,
        ) else {
            continue;
        };
        if track.is_empty() || artist.is_empty() {
            continue;
        }
        let listened_at =
            r.ts.as_deref()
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
        return Err(ImportError::Parse(
            "csv needs artist and track columns".into(),
        ));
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

const LASTFM_SERVER_ERROR_RETRIES: u32 = 3;
const LASTFM_RETRY_BASE_DELAY_MS: u64 = 1_000;

#[derive(Debug, Clone)]
pub struct LastfmPage {
    pub drafts: Vec<Draft>,
    pub total_pages: u32,
    pub total_tracks: Option<u64>,
}

fn provider_http_error_message(
    status: reqwest::StatusCode,
    body: &str,
    api_key: Option<&str>,
) -> String {
    let value = match serde_json::from_str::<serde_json::Value>(body) {
        Ok(value) => value,
        Err(_) => return format!("provider returned HTTP {status}"),
    };
    let code = value.get("error").and_then(serde_json::Value::as_i64);
    let mut message = value
        .get("message")
        .and_then(serde_json::Value::as_str)
        .map(|message| {
            message
                .chars()
                .filter(|character| !character.is_control())
                .take(300)
                .collect::<String>()
        });
    if let (Some(key), Some(message)) = (api_key.filter(|key| !key.is_empty()), &mut message) {
        *message = message.replace(key, "[redacted]");
    }

    match (code, message.filter(|message| !message.is_empty())) {
        (Some(code), Some(message)) => {
            format!("provider returned HTTP {status} (API error {code}: {message})")
        }
        (Some(code), None) => format!("provider returned HTTP {status} (API error {code})"),
        (None, Some(message)) => format!("provider returned HTTP {status}: {message}"),
        (None, None) => format!("provider returned HTTP {status}"),
    }
}

/// Parse a `user.getRecentTracks` JSON response from Last.fm or Libre.fm.
pub fn parse_lastfm_page(
    value: &serde_json::Value,
    source: &str,
) -> Result<LastfmPage, ImportError> {
    if let Some(error) = value.get("error") {
        let code = error.as_i64().unwrap_or_default();
        let message = value["message"]
            .as_str()
            .unwrap_or("provider request failed");
        return Err(ImportError::Fetch(format!(
            "{source} API error {code}: {message}"
        )));
    }

    let recent = value
        .get("recenttracks")
        .ok_or_else(|| ImportError::Parse("response is missing recenttracks".into()))?;
    let attrs = recent
        .get("@attr")
        .ok_or_else(|| ImportError::Parse("response is missing pagination metadata".into()))?;
    let read_u64 = |key: &str| {
        attrs.get(key).and_then(|v| {
            v.as_str()
                .and_then(|s| s.parse().ok())
                .or_else(|| v.as_u64())
        })
    };
    let total_pages = read_u64("totalPages")
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| ImportError::Parse("response has invalid totalPages".into()))?
        .max(1);
    let total_tracks = read_u64("total");

    let mut tracks = recent.get("track").cloned().unwrap_or_default();
    if tracks.is_object() {
        tracks = serde_json::Value::Array(vec![tracks]);
    }
    let tracks = tracks
        .as_array()
        .ok_or_else(|| ImportError::Parse("response has invalid track list".into()))?;
    let mut drafts = Vec::new();
    for track_data in tracks {
        if track_data
            .get("@attr")
            .and_then(|attrs| attrs.get("nowplaying"))
            .is_some_and(|value| value.as_str() == Some("true") || value.as_bool() == Some(true))
        {
            continue;
        }
        let artist = track_data
            .get("artist")
            .and_then(|artist| artist.get("#text").or(Some(artist)))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let track = track_data
            .get("name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let listened_at = track_data
            .get("date")
            .and_then(|date| date.get("uts"))
            .and_then(|timestamp| {
                timestamp
                    .as_str()
                    .and_then(|s| s.parse().ok())
                    .or_else(|| timestamp.as_i64())
            })
            .unwrap_or_default();
        if artist.is_empty() || track.is_empty() || listened_at <= 0 {
            continue;
        }
        let album = track_data
            .get("album")
            .and_then(|album| album.get("#text").or(Some(album)))
            .and_then(serde_json::Value::as_str)
            .filter(|album| !album.is_empty())
            .map(str::to_string);
        drafts.push(Draft {
            artist: artist.to_string(),
            track: track.to_string(),
            album,
            listened_at,
            duration_ms: None,
            source: format!("import:{source}"),
        });
    }

    Ok(LastfmPage {
        drafts,
        total_pages,
        total_tracks,
    })
}

/// Fetch one page of `user.getRecentTracks` from Last.fm or a compatible server.
pub async fn fetch_lastfm_page(
    client: &reqwest::Client,
    base_url: &str,
    username: &str,
    api_key: Option<&str>,
    page: u32,
    source: &str,
) -> Result<LastfmPage, ImportError> {
    let url = reqwest::Url::parse(&format!("{}/2.0/", base_url.trim_end_matches('/')))
        .map_err(|e| ImportError::Fetch(e.to_string()))?;
    let mut attempt = 0u32;
    loop {
        let mut request = client
            .get(url.clone())
            .query(&[
                ("method", "user.getRecentTracks"),
                ("user", username),
                ("format", "json"),
            ])
            .query(&[("page", page.to_string()), ("limit", "200".to_string())]);
        if let Some(api_key) = api_key {
            request = request.query(&[("api_key", api_key)]);
        }
        let response = request
            .send()
            .await
            .map_err(|e| ImportError::Fetch(e.without_url().to_string()))?;
        let status = response.status();
        if status.is_server_error() && attempt < LASTFM_SERVER_ERROR_RETRIES {
            tokio::time::sleep(Duration::from_millis(
                LASTFM_RETRY_BASE_DELAY_MS * (1u64 << attempt),
            ))
            .await;
            attempt += 1;
            continue;
        }
        let body = response
            .text()
            .await
            .map_err(|e| ImportError::Fetch(e.without_url().to_string()))?;
        if !status.is_success() {
            return Err(ImportError::Fetch(provider_http_error_message(
                status, &body, api_key,
            )));
        }
        let value: serde_json::Value =
            serde_json::from_str(&body).map_err(|e| ImportError::Fetch(e.to_string()))?;
        return parse_lastfm_page(&value, source);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lb_json_and_jsonl_parse() {
        let arr =
            r#"[{"listened_at": 100, "track_metadata": {"artist_name": "A", "track_name": "T"}}]"#;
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
    fn lastfm_page_parses_pagination_and_skips_now_playing() {
        let value = serde_json::json!({
            "recenttracks": {
                "@attr": {"totalPages": "12", "total": "2240"},
                "track": [
                    {
                        "artist": {"#text": "Slowdive"},
                        "name": "Alison",
                        "album": {"#text": "Souvlaki"},
                        "date": {"uts": "1700000000"}
                    },
                    {
                        "artist": {"#text": "Slowdive"},
                        "name": "Currently playing",
                        "@attr": {"nowplaying": "true"}
                    }
                ]
            }
        });

        let page = parse_lastfm_page(&value, "librefm").unwrap();
        assert_eq!(page.total_pages, 12);
        assert_eq!(page.total_tracks, Some(2240));
        assert_eq!(page.drafts.len(), 1);
        assert_eq!(page.drafts[0].source, "import:librefm");
        assert_eq!(page.drafts[0].album.as_deref(), Some("Souvlaki"));

        let single_track = serde_json::json!({
            "recenttracks": {
                "@attr": {"totalPages": "1"},
                "track": {
                    "artist": {"#text": "Slowdive"},
                    "name": "Alison",
                    "date": {"uts": "1700000000"}
                }
            }
        });
        assert_eq!(
            parse_lastfm_page(&single_track, "lastfm")
                .unwrap()
                .drafts
                .len(),
            1
        );
    }

    #[test]
    fn lastfm_page_surfaces_api_and_malformed_response_errors() {
        let api_error = serde_json::json!({"error": 10, "message": "Invalid API key"});
        assert!(parse_lastfm_page(&api_error, "lastfm")
            .unwrap_err()
            .to_string()
            .contains("Invalid API key"));

        let malformed = serde_json::json!({"recenttracks": {"track": []}});
        assert!(parse_lastfm_page(&malformed, "lastfm").is_err());
    }

    #[test]
    fn provider_http_error_includes_message_without_leaking_api_key() {
        let error = provider_http_error_message(
            reqwest::StatusCode::INTERNAL_SERVER_ERROR,
            r#"{"error":8,"message":"temporary failure for test-api-key"}"#,
            Some("test-api-key"),
        );
        assert_eq!(
            error,
            "provider returned HTTP 500 Internal Server Error (API error 8: temporary failure for [redacted])"
        );
        assert!(!error.contains("test-api-key"));
    }

    #[tokio::test]
    async fn lastfm_fetch_retries_server_errors() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let responses = [
                (
                    "500 Internal Server Error",
                    r#"{"message":"temporary provider error"}"#,
                ),
                (
                    "500 Internal Server Error",
                    r#"{"message":"temporary provider error"}"#,
                ),
                (
                    "200 OK",
                    r#"{"recenttracks":{"@attr":{"totalPages":"1","total":"0"},"track":[]}}"#,
                ),
            ];
            for (status, body) in responses {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                let mut chunk = [0; 512];
                loop {
                    let length = stream.read(&mut chunk).await.unwrap();
                    if length == 0 {
                        break;
                    }
                    request.extend_from_slice(&chunk[..length]);
                    if request.windows(4).any(|window| window == b"\r\n\r\n") {
                        break;
                    }
                }
                let request = String::from_utf8_lossy(&request);
                assert!(request.starts_with("GET /2.0/?"));
                for parameter in [
                    "method=user.getRecentTracks",
                    "user=test-user",
                    "page=1",
                    "api_key=test-api-key",
                ] {
                    assert!(request.contains(parameter));
                }
                let response = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).await.unwrap();
            }
        });

        let client = reqwest::Client::new();
        let page = fetch_lastfm_page(
            &client,
            &format!("http://{address}"),
            "test-user",
            Some("test-api-key"),
            1,
            "lastfm",
        )
        .await
        .unwrap();
        server.await.unwrap();
        assert!(page.drafts.is_empty());
        assert_eq!(page.total_pages, 1);
    }

    #[tokio::test]
    async fn run_drafts_is_idempotent() {
        let db = resonance_db::db::Db::connect("sqlite::memory:")
            .await
            .unwrap();
        resonance_db::schema::setup_sqlite(&db).await.unwrap();
        let uid = resonance_db::users::create_user(&db, "u", "U", "password1", "user")
            .await
            .unwrap()
            .id;
        let id = social::create_import(&db, &uid, "test", false)
            .await
            .unwrap();
        let drafts = vec![Draft {
            artist: "A".into(),
            track: "T".into(),
            album: None,
            listened_at: 100,
            duration_ms: None,
            source: "t".into(),
        }];
        let r1 = run_drafts(&db, &id, &uid, &drafts, false).await.unwrap();
        let r2 = run_drafts(&db, &id, &uid, &drafts, false).await.unwrap();
        assert_eq!((r1.inserted, r2.duplicates), (1, 1));
        let dry = run_drafts(&db, &id, &uid, &drafts, true).await.unwrap();
        assert_eq!((dry.inserted, dry.duplicates), (0, 0));
        let dry_import_id = social::create_import(&db, &uid, "test", true)
            .await
            .unwrap();
        run_drafts(&db, &dry_import_id, &uid, &drafts, true)
            .await
            .unwrap();
        let status: String = sqlx::query_scalar("SELECT status FROM imports WHERE id = $1")
            .bind(&dry_import_id)
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(status, "completed");
    }
}
