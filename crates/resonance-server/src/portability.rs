//! Portability endpoints: destinations, imports, exports (§12).

use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
    Json,
};
use resonance_db::social;
use serde::Deserialize;
use std::collections::HashMap;

use crate::{errors::ApiError, native::native_auth, state::AppState};

#[derive(Debug, Deserialize)]
pub struct DestBody {
    pub kind: String,
    pub config: serde_json::Value,
}

pub async fn list_destinations(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let _ = match native_auth(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match resonance_db::users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    let dests = social::user_destinations(&db, &user.id).unwrap_or_default();
    Json(serde_json::json!({ "items": dests.iter().map(|d| {
        serde_json::json!({ "id": d.id, "kind": d.kind, "enabled": d.enabled,
            "config": serde_json::from_str::<serde_json::Value>(&d.config).unwrap_or_default() })
    }).collect::<Vec<_>>() }))
    .into_response()
}

pub async fn add_destination(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(body): Json<DestBody>,
) -> Response {
    let _ = match native_auth(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match resonance_db::users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    match social::add_destination(&db, &user.id, &body.kind, &body.config.to_string()) {
        Ok(id) => (
            axum::http::StatusCode::CREATED,
            Json(serde_json::json!({ "id": id })),
        )
            .into_response(),
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

pub async fn remove_destination(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((name, id)): Path<(String, String)>,
) -> Response {
    let _ = match native_auth(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match resonance_db::users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    let n: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM destinations WHERE id = ?1 AND user_id = ?2",
            rusqlite::params![id, user.id],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if n == 0 {
        return ApiError::NotFound.into_problem_response();
    }
    db.execute(
        "DELETE FROM destinations WHERE id = ?1",
        rusqlite::params![id],
    )
    .ok();
    Json(serde_json::json!({ "status": "ok" })).into_response()
}

#[derive(Debug, Deserialize)]
pub struct ImportBody {
    pub source: String,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub data: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
}

pub async fn start_import(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(body): Json<ImportBody>,
) -> Response {
    use resonance_sync::importers;
    let caller = match native_auth(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    // Resolve the user first, then release the lock before any network I/O:
    // the SQLite guard is !Send and must not be held across awaits.
    let (user_id, username) = {
        let db = match state.lock_db() {
            Ok(db) => db,
            Err(e) => return e.into_problem_response(),
        };
        let user = match resonance_db::users::find_user_by_name(&db, &name) {
            Ok(u) => u,
            Err(_) => return ApiError::NotFound.into_problem_response(),
        };
        if caller != user.id {
            return ApiError::Forbidden.into_problem_response();
        }
        (user.id, user.username)
    };
    // Parse or pull drafts (may hit the network; no lock held).
    let drafts: Result<Vec<importers::Draft>, String> = match body.source.as_str() {
        "listenbrainz" | "spotify" | "csv" | "generic" => {
            let data = body.data.unwrap_or_default();
            match body.source.as_str() {
                "listenbrainz" => importers::parse_listenbrainz(&data, "import:listenbrainz"),
                "spotify" => importers::parse_spotify(&data),
                _ => importers::parse_csv(&data, "import:csv"),
            }
            .map_err(|e| e.to_string())
        }
        "lastfm" => {
            let (Some(username), Some(api_key)) = (body.username, body.api_key) else {
                return ApiError::BadRequest("lastfm needs username + api_key".into())
                    .into_problem_response();
            };
            let base = body
                .base_url
                .unwrap_or_else(|| "https://ws.audioscrobbler.com".into());
            // Page cap per request; checkpoint stored for resume (M3 scope).
            let mut all = Vec::new();
            let mut page = 1u32;
            let total = loop {
                match importers::fetch_lastfm_page(&base, &username, &api_key, page).await {
                    Ok((mut drafts, total)) => {
                        all.append(&mut drafts);
                        if page >= total || page >= 5 {
                            break total;
                        }
                        page += 1;
                    }
                    Err(e) => return ApiError::BadRequest(e.to_string()).into_problem_response(),
                }
            };
            let _ = total;
            Ok(all)
        }
        other => {
            return ApiError::BadRequest(format!("unknown source {other}")).into_problem_response()
        }
    };
    let drafts = match drafts {
        Ok(d) => d,
        Err(e) => return ApiError::BadRequest(e).into_problem_response(),
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let import_id = match social::create_import(&db, &user_id, &body.source, body.dry_run) {
        Ok(id) => id,
        Err(e) => return ApiError::from(e).into_problem_response(),
    };
    let preview = body.dry_run;
    // run_drafts records the final report (or dry-run zeros) itself.
    match importers::run_drafts(&db, &import_id, &user_id, &drafts, body.dry_run) {
        Ok(report) => Json(serde_json::json!({
            "import_id": import_id, "dry_run": preview, "report": report,
            "user": username,
        }))
        .into_response(),
        Err(e) => ApiError::BadRequest(e.to_string()).into_problem_response(),
    }
}

pub async fn list_imports(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let _ = match native_auth(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match resonance_db::users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    let mut stmt = db.prepare(
        "SELECT id, source, status, dry_run, report, created_at FROM imports WHERE user_id = ?1 ORDER BY created_at DESC LIMIT 50",
    ).unwrap();
    let mut items = Vec::new();
    if let Ok(rows) = stmt.query_map(rusqlite::params![user.id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, Option<String>>(4)?,
        ))
    }) {
        for row in rows.flatten() {
            items.push(serde_json::json!({
                "id": row.0, "source": row.1, "status": row.2,
                "dry_run": row.3 != 0, "report": row.4,
            }));
        }
    }
    Json(serde_json::json!({ "items": items })).into_response()
}

/// Build a fan-out payload and enqueue to the user's destinations.
#[allow(clippy::too_many_arguments)]
pub fn fanout_listen(
    conn: &rusqlite::Connection,
    user_id: &str,
    listen_id: &str,
    artist: &str,
    track: &str,
    album: Option<&str>,
    listened_at: i64,
    source: &str,
    private: bool,
) {
    resonance_sync::delivery::fanout(
        conn,
        user_id,
        &serde_json::json!({
            "id": listen_id,
            "artist": artist,
            "track": track,
            "album": album,
            "listened_at": listened_at,
            "source": source,
            "private": private,
        }),
    );
}

pub async fn export_data(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let _ = match native_auth(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match resonance_db::users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    let format = q.get("format").map(|s| s.as_str()).unwrap_or("jsonl");
    match resonance_sync::exporters::export(&db, &user.username, &user.id, format) {
        Ok((body, ctype)) => ([("content-type", ctype)], body).into_response(),
        Err(e) => ApiError::BadRequest(e.to_string()).into_problem_response(),
    }
}
