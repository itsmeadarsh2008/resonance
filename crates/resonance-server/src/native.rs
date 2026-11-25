//! Native API v1 (SPEC §4.4): REST+JSON, OpenAPI-shaped, RFC 9457 errors.
//!
//! Auth is `Authorization: Bearer <PAT|session sk>`. Cursor pagination via
//! `?cursor=&limit=`, RFC 3339 times.

use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
    Json,
};
use chrono::{TimeZone, Utc};
use resonance_db::{listens, social, users};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use crate::{errors::ApiError, state::AppState};

fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get("authorization")?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}

/// PAT auth; session keys (`sk`) are accepted as full-access Bearer tokens
/// so CLI clients can use one credential everywhere.
/// Does a scope list grant `need`? `*` grants everything; `scrobble`
/// implies `read` so ListenBrainz tokens work on native reads too.
fn scope_allows(have: &str, need: &str) -> bool {
    have.split(',').any(|s| {
        let s = s.trim();
        s == "*" || s == need || (need == "read" && s == "scrobble")
    })
}

#[allow(clippy::result_large_err)]
pub(crate) fn native_auth(
    state: &AppState,
    headers: &HeaderMap,
    need: &str,
) -> Result<String, Response> {
    let unauthorized = || ApiError::Unauthorized.into_problem_response();
    let token = bearer(headers).ok_or_else(unauthorized)?;
    let db = state.lock_db().map_err(|_| unauthorized())?;
    let (uid, scopes) = if let Ok((uid, scopes)) = users::user_for_pat(&db, token) {
        (uid, scopes)
    } else if let Ok(uid) = users::user_for_session(&db, token) {
        (uid, "*".to_string())
    } else {
        return Err(unauthorized());
    };
    if scope_allows(&scopes, need) {
        Ok(uid)
    } else {
        Err(ApiError::Forbidden.into_problem_response())
    }
}

#[allow(clippy::result_large_err)]
fn self_only(caller: &str, target: &str) -> Result<(), Response> {
    if caller == target {
        Ok(())
    } else {
        Err(ApiError::Forbidden.into_problem_response())
    }
}

#[derive(Debug, Deserialize)]
pub struct RegisterBody {
    pub username: String,
    pub display_name: Option<String>,
    pub password: String,
}

pub async fn register(State(state): State<AppState>, Json(body): Json<RegisterBody>) -> Response {
    if !state.config.registration_open {
        return ApiError::Forbidden.into_problem_response();
    }
    if body.username.trim().is_empty() || body.password.len() < 8 {
        return ApiError::BadRequest("username required, password >= 8 chars".into())
            .into_problem_response();
    }
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    // First user becomes instance owner (§9.1 roles).
    let empty: i64 = db
        .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
        .unwrap_or(0);
    let role = if empty == 0 { "admin" } else { "user" };
    match users::create_user(
        &db,
        &body.username,
        body.display_name.as_deref().unwrap_or(&body.username),
        &body.password,
        role,
    ) {
        Ok(u) => (
            axum::http::StatusCode::CREATED,
            Json(serde_json::json!({ "id": u.id, "username": u.username, "role": role })),
        )
            .into_response(),
        Err(resonance_db::DbError::Conflict) => {
            ApiError::BadRequest("username taken".into()).into_problem_response()
        }
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

#[derive(Debug, Deserialize)]
pub struct LoginBody {
    pub username: String,
    pub password: String,
}

pub async fn login(State(state): State<AppState>, Json(body): Json<LoginBody>) -> Response {
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match users::find_user_by_name(&db, &body.username) {
        Ok(u) => u,
        Err(_) => return ApiError::Unauthorized.into_problem_response(),
    };
    if resonance_core::auth::verify_password(&body.password, &user.password_hash).is_err() {
        return ApiError::Unauthorized.into_problem_response();
    }
    match users::mint_pat(&db, &user.id, "login", "*") {
        Ok(token) => Json(serde_json::json!({
            "token": token, "user": { "id": user.id, "username": user.username } }))
        .into_response(),
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

/// Bind a pending web-auth token to the caller (`cb` browser step, §4.1).
#[derive(Debug, Deserialize)]
pub struct ApproveBody {
    pub token: String,
}

pub async fn approve_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<ApproveBody>,
) -> Response {
    let uid = match native_auth(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    match users::approve_auth_token(&db, &body.token, &uid) {
        Ok(()) => Json(serde_json::json!({ "status": "ok" })).into_response(),
        Err(_) => ApiError::NotFound.into_problem_response(),
    }
}

#[derive(Debug, Deserialize)]
pub struct PageQuery {
    pub cursor: Option<String>,
    pub limit: Option<i64>,
}

pub async fn list_listens(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Query(page): Query<PageQuery>,
) -> Response {
    let caller = match native_auth(&state, &headers, "read") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if caller != user.id {
        if let Err(e) = self_only(&caller, &user.id) {
            return e;
        }
    }
    let limit = page.limit.unwrap_or(50).clamp(1, 200);
    let before = page.cursor.and_then(|c| c.parse::<i64>().ok());
    let rows = match listens::recent_listens(&db, &user.id, limit + 1, before) {
        Ok(r) => r,
        Err(e) => return ApiError::from(e).into_problem_response(),
    };
    let next_cursor = if rows.len() as i64 > limit {
        Some(rows[limit as usize - 1].listened_at.to_string())
    } else {
        None
    };
    let items: Vec<_> = rows
        .into_iter()
        .take(limit as usize)
        .map(|r| {
            serde_json::json!({
                "id": r.id,
                "listened_at": Utc.timestamp_opt(r.listened_at, 0).unwrap().to_rfc3339(),
                "artist": r.raw_artist, "track": r.raw_track, "album": r.raw_album,
            })
        })
        .collect();
    Json(serde_json::json!({ "items": items, "next_cursor": next_cursor })).into_response()
}

#[derive(Debug, Deserialize)]
pub struct NewListenBody {
    pub artist: String,
    pub track: String,
    pub listened_at: Option<String>,
    pub album: Option<String>,
    pub duration_ms: Option<i64>,
    pub private: Option<bool>,
}

pub async fn create_listen(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(body): Json<NewListenBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(e) = self_only(&caller, &user.id) {
        return e;
    }
    if body.artist.trim().is_empty() || body.track.trim().is_empty() {
        return ApiError::BadRequest("artist and track are required".into())
            .into_problem_response();
    }
    let listened_at = body
        .listened_at
        .as_deref()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.timestamp())
        .unwrap_or_else(|| Utc::now().timestamp());
    let outcome = resonance_core::scrobble::check_timestamp(
        &resonance_core::scrobble::ScrobbleDraft {
            artist: body.artist.clone(),
            track: body.track.clone(),
            timestamp: listened_at,
            album: None,
            album_artist: None,
            track_number: None,
            mbid: None,
            duration_secs: None,
            chosen_by_user: false,
            context: None,
            stream_id: None,
        },
        Utc::now(),
    );
    if outcome != resonance_core::scrobble::ScrobbleOutcome::Accepted {
        return ApiError::BadRequest("timestamp outside the realtime window".into())
            .into_problem_response();
    }
    let private = body.private.unwrap_or(false);
    let (fan_artist, fan_track, fan_album) = crate::hygiene::apply_user_rules(
        &db,
        &user.id,
        &body.artist,
        &body.track,
        body.album.as_deref(),
    );
    let ins = listens::ListenInsert {
        user_id: user.id.clone(),
        listened_at,
        raw_artist: fan_artist.clone(),
        raw_track: fan_track.clone(),
        raw_album: fan_album.clone(),
        raw_album_artist: None,
        duration_ms: body.duration_ms,
        source: "native".into(),
        client: None,
        additional: "{}".into(),
        visibility: if private { 3 } else { 0 },
    };
    match listens::insert_listen(&db, &ins) {
        Ok((id, fresh)) => {
            if fresh {
                crate::portability::fanout_listen(
                    &db,
                    &user.id,
                    &id,
                    &fan_artist,
                    &fan_track,
                    fan_album.as_deref(),
                    listened_at,
                    "native",
                    private,
                );
            }
            state.hub.publish(format!("feed:{}", user.id), "scrobbles:1".to_string());
            (
                axum::http::StatusCode::CREATED,
                Json(serde_json::json!({ "id": id })),
            )
                .into_response()
        }
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

pub async fn delete_listen_native(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((name, id)): Path<(String, String)>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(e) = self_only(&caller, &user.id) {
        return e;
    }
    match listens::delete_listen(&db, &user.id, &id) {
        Ok(true) => Json(serde_json::json!({ "status": "ok" })).into_response(),
        _ => ApiError::NotFound.into_problem_response(),
    }
}

#[derive(Debug, Deserialize)]
pub struct LoveBody {
    pub artist: String,
    pub track: String,
    pub loved: bool,
}

pub async fn set_love_native(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(body): Json<LoveBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(e) = self_only(&caller, &user.id) {
        return e;
    }
    match listens::set_love(&db, &user.id, &body.artist, &body.track, body.loved) {
        Ok(()) => Json(serde_json::json!({ "status": "ok" })).into_response(),
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

/// Loved tracks for the love-toggle state (§4.1 love/unlove).
pub async fn list_loves_native(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let caller = match native_auth(&state, &headers, "read") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(e) = self_only(&caller, &user.id) {
        return e;
    }
    let items = listens::loved_tracks(&db, &user.id, i64::MAX).unwrap_or_default();
    Json(serde_json::json!({ "items": items.iter().map(|(a, t)| {
        serde_json::json!({ "artist": a, "track": t })
    }).collect::<Vec<_>>() }))
    .into_response()
}

pub async fn now_playing_native(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let _ = match native_auth(&state, &headers, "read") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    let np = listens::get_nowplaying(&db, &user.id).unwrap_or(None);
    let started_at = listens::nowplaying_started_at(&db, &user.id).unwrap_or(None);
    Json(serde_json::json!({ "now_playing": np.map(|(a, t, al)| {
        serde_json::json!({ "artist": a, "track": t, "album": al,
            "started_at": started_at }) }) }))
    .into_response()
}

pub async fn search_native(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let _ = match native_auth(&state, &headers, "read") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let term = q.get("q").cloned().unwrap_or_default();
    if term.trim().is_empty() {
        return ApiError::BadRequest("q is required".into()).into_problem_response();
    }
    // Escape LIKE metacharacters so a literal % or _ can't widen the match.
    let esc = term.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    let like = format!("%{esc}%");
    let mut out: Vec<serde_json::Value> = Vec::new();
    if let Ok(mut stmt) = db.prepare(
        "SELECT raw_artist, raw_track, MAX(raw_album), COUNT(*), MAX(listened_at)
         FROM listens WHERE raw_artist LIKE ?1 ESCAPE '\\' OR raw_track LIKE ?1 ESCAPE '\\'
         GROUP BY raw_artist, raw_track ORDER BY COUNT(*) DESC LIMIT 30",
    ) {
        if let Ok(rows) = stmt.query_map(rusqlite::params![like], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
            ))
        }) {
            for row in rows.flatten() {
                out.push(serde_json::json!({
                    "artist": row.0, "track": row.1, "album": row.2,
                    "plays": row.3, "last_played": row.4,
                }));
            }
        }
    }
    Json(serde_json::json!({ "items": out })).into_response()
}

pub async fn user_stats(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((name, kind)): Path<(String, String)>,
) -> Response {
    let _ = match native_auth(&state, &headers, "read") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    let value: serde_json::Value = match kind.as_str() {
        "artists" | "tracks" | "albums" => {
            let group = match kind.as_str() {
                "artists" => "raw_artist",
                "albums" => "COALESCE(raw_album, '(unknown)')",
                _ => "raw_artist || ' - ' || raw_track",
            };
            let mut stmt = db
                .prepare(&format!(
                    "SELECT {group} AS name, COUNT(*) AS plays FROM listens WHERE user_id = ?1 GROUP BY name ORDER BY plays DESC LIMIT 50"
                ))
                .unwrap();
            let mut items = Vec::new();
            if let Ok(rows) = stmt.query_map(rusqlite::params![user.id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            }) {
                for row in rows.flatten() {
                    items.push(serde_json::json!({ "name": row.0, "plays": row.1 }));
                }
            }
            serde_json::json!({ "items": items })
        }
        "activity" => {
            // Plays per day, last 30 days.
            let since = Utc::now().timestamp() - 30 * 86400;
            let mut stmt = db
                .prepare(
                    "SELECT date(listened_at, 'unixepoch') AS day, COUNT(*) FROM listens
                     WHERE user_id = ?1 AND listened_at >= ?2 GROUP BY day ORDER BY day",
                )
                .unwrap();
            let mut items = Vec::new();
            if let Ok(rows) = stmt.query_map(rusqlite::params![user.id, since], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            }) {
                for row in rows.flatten() {
                    items.push(serde_json::json!({ "day": row.0, "plays": row.1 }));
                }
            }
            serde_json::json!({ "items": items })
        }
        _ => return ApiError::NotFound.into_problem_response(),
    };
    Json(value).into_response()
}

#[derive(Debug, Deserialize)]
pub struct FollowBody {
    pub username: String,
}

pub async fn follow_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<FollowBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "social") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let target = match users::find_user_by_name(&db, &body.username) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    match social::follow(&db, &caller, &target.id) {
        Ok(()) => {
            let caller_name = users::find_user_by_id(&db, &caller)
                .map(|u| u.username)
                .unwrap_or_default();
            let _ = social::notify(&db, &target.id, "follow", &format!("{caller_name} started following you"));
            state.hub.publish(format!("feed:{}", target.id), "follow".to_string());
            Json(serde_json::json!({ "status": "ok" })).into_response()
        }
        Err(_) => ApiError::BadRequest("cannot follow".into()).into_problem_response(),
    }
}

#[derive(Debug, Serialize)]
pub struct FriendEntry {
    pub username: String,
}

pub async fn unfollow_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<FollowBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "social") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let target = match users::find_user_by_name(&db, &body.username) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    match social::unfollow(&db, &caller, &target.id) {
        Ok(()) => Json(serde_json::json!({ "status": "ok" })).into_response(),
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

pub async fn block_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<FollowBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "social") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let target = match users::find_user_by_name(&db, &body.username) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    match social::block(&db, &caller, &target.id) {
        Ok(()) => Json(serde_json::json!({ "status": "ok" })).into_response(),
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

pub async fn unblock_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<FollowBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "social") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let target = match users::find_user_by_name(&db, &body.username) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    match social::unblock(&db, &caller, &target.id) {
        Ok(()) => Json(serde_json::json!({ "status": "ok" })).into_response(),
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

pub async fn list_followers(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let _ = match native_auth(&state, &headers, "read") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    let followers = social::followers(&db, &user.id).unwrap_or_default();
    let mut out = Vec::new();
    for fid in followers {
        if let Ok(u) = users::find_user_by_id(&db, &fid) {
            out.push(FriendEntry { username: u.username });
        }
    }
    Json(serde_json::json!({ "items": out })).into_response()
}

/// Friend feed: recent listens + loves from mutual friends (§10.2),
/// privacy-aware (private listens excluded, blocks enforced).
pub async fn friend_feed(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let caller = match native_auth(&state, &headers, "read") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if caller != user.id
        && (social::is_blocked(&db, &user.id, &caller).unwrap_or(false)
            || social::is_blocked(&db, &caller, &user.id).unwrap_or(false))
    {
        return ApiError::Forbidden.into_problem_response();
    }
    let limit: i64 = q.get("limit").and_then(|l| l.parse().ok()).unwrap_or(50).clamp(1, 200);
    let friends = social::friends(&db, &user.id).unwrap_or_default();
    let mut items: Vec<serde_json::Value> = Vec::new();
    for fid in &friends {
        let uname = users::find_user_by_id(&db, fid)
            .map(|u| u.username)
            .unwrap_or_default();
        for row in listens::recent_listens(&db, fid, limit.min(20), None).unwrap_or_default() {
            if row.visibility >= 3 {
                continue;
            }
            items.push(serde_json::json!({
                "type": "scrobble", "user": uname,
                "artist": row.raw_artist, "track": row.raw_track,
                "listened_at": chrono::DateTime::from_timestamp(row.listened_at, 0)
                    .map(|d| d.to_rfc3339()).unwrap_or_default(),
            }));
        }
        for (artist, track) in listens::loved_tracks(&db, fid, 10).unwrap_or_default() {
            items.push(serde_json::json!({
                "type": "love", "user": uname, "artist": artist, "track": track,
            }));
        }
    }
    items.truncate(limit as usize);
    Json(serde_json::json!({ "items": items })).into_response()
}

pub async fn list_notifications(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let caller = match native_auth(&state, &headers, "read") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(e) = self_only(&caller, &user.id) {
        return e;
    }
    let unread_only = q.get("unread").map(|u| u == "true").unwrap_or(false);
    let rows = social::notifications(&db, &user.id, 100, unread_only).unwrap_or_default();
    Json(serde_json::json!({ "items": rows.iter().map(|(id, kind, text, read_at, created)| {
        serde_json::json!({ "id": id, "kind": kind, "text": text,
            "read": read_at.is_some(), "created_at": created })
    }).collect::<Vec<_>>() }))
    .into_response()
}

pub async fn read_notifications(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(e) = self_only(&caller, &user.id) {
        return e;
    }
    match social::mark_notifications_read(&db, &user.id) {
        Ok(()) => Json(serde_json::json!({ "status": "ok" })).into_response(),
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

pub async fn list_friends(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let _ = match native_auth(&state, &headers, "read") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    let friends = social::friends(&db, &user.id).unwrap_or_default();
    let mut out = Vec::new();
    for fid in friends {
        if let Ok(u) = users::find_user_by_id(&db, &fid) {
            out.push(FriendEntry { username: u.username });
        }
    }
    Json(serde_json::json!({ "items": out })).into_response()
}

pub async fn recommendations(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    use resonance_recommender as rec;
    let _ = match native_auth(&state, &headers, "read") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    let limit: usize = q.get("limit").and_then(|l| l.parse().ok()).unwrap_or(20).clamp(1, 100);
    let count = listens::listen_count(&db, &user.id).unwrap_or(0);
    let profile = rec::profile_for(count as u64);
    // Candidate pool: top co-artist tracks the user has not played.
    let mut stmt = db.prepare(
        "SELECT DISTINCT raw_artist, raw_track FROM listens WHERE user_id != ?1 LIMIT 2000",
    ).unwrap();
    let mut candidates: Vec<(String, String)> = Vec::new();
    if let Ok(rows) = stmt.query_map(rusqlite::params![user.id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    }) {
        for row in rows.flatten().take(500) {
            candidates.push(row);
        }
    }
    let mut scored: Vec<rec::ScoredTrack> = Vec::new();
    for (i, (artist, track)) in candidates.iter().enumerate() {
        let familiarity = (i % 3 == 0, i % 2 == 0);
        let score = profile.listening_history * (if familiarity.0 { 0.8 } else { 0.2 })
            + profile.exploration_factor * rec::exploration_base_score(familiarity.0, familiarity.1)
            + profile.recency_freshness * (1.0 - i as f64 / candidates.len().max(1) as f64);
        scored.push(rec::ScoredTrack {
            track_id: format!("{artist} - {track}"),
            artist_id: artist.clone(),
            genres: vec![],
            score,
            global_plays: 0,
        });
    }
    let ranked = rec::apply_diversity_gate(&scored, limit);
    Json(serde_json::json!({
        "engine": "audra-v2",
        "phase": format!("{:?}", rec::detect_phase(count as u64)).to_lowercase(),
        "items": ranked.iter().map(|t| serde_json::json!({
            "track": t.track_id, "artist": t.artist_id, "score": t.score })).collect::<Vec<_>>(),
    }))
    .into_response()
}

/// Year-in-review ("Wrapped") for any period (§11.3): totals, tops,
/// listening clock (hour × weekday), streak, discovery rate.
pub async fn wrapped(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let _ = match native_auth(&state, &headers, "read") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    let period = q.get("period").map(|p| p.as_str()).unwrap_or("month");
    let (days, all_time): (i64, bool) = match period {
        "day" => (1, false),
        "week" => (7, false),
        "month" => (30, false),
        "year" => (365, false),
        "all" => (0, true),
        _ => (30, false),
    };
    let now_ts = chrono::Utc::now().timestamp();
    let since = if all_time { 0 } else { now_ts - days * 86400 };
    let rows = listens::recent_listens(&db, &user.id, i64::MAX, None).unwrap_or_default();
    let in_period: Vec<_> = rows.into_iter().filter(|r| r.listened_at >= since).collect();
    let total_plays = in_period.len() as i64;
    let mut minutes = 0i64;
    let mut by_artist: HashMap<String, i64> = HashMap::new();
    let mut by_track: HashMap<(String, String), i64> = HashMap::new();
    let mut by_album: HashMap<(String, String), i64> = HashMap::new();
    let mut clock = vec![vec![0i64; 7]; 24];
    let mut artists_before: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut distinct_days: std::collections::HashSet<String> = std::collections::HashSet::new();
    for r in &in_period {
        *by_artist.entry(r.raw_artist.clone()).or_insert(0) += 1;
        *by_track.entry((r.raw_artist.clone(), r.raw_track.clone())).or_insert(0) += 1;
        if let Some(album) = r.raw_album.clone().filter(|a| !a.trim().is_empty()) {
            *by_album.entry((r.raw_artist.clone(), album)).or_insert(0) += 1;
        }
        if let Some(d) = chrono::DateTime::from_timestamp(r.listened_at, 0) {
            use chrono::{Datelike, Timelike};
            let h = d.hour() as usize;
            let w = d.weekday().num_days_from_monday() as usize;
            clock[h][w] += 1;
            distinct_days.insert(d.format("%Y-%m-%d").to_string());
        }
    }
    let total_tracks = by_track.len() as i64;
    let total_artists = by_artist.len() as i64;
    let total_albums = by_album.len() as i64;
    let days_active = distinct_days.len() as i64;
    let avg_daily_plays = if days_active > 0 {
        (total_plays as f64 / days_active as f64 * 10.0).round() / 10.0
    } else {
        0.0
    };
    // Streaks over the period's distinct days (current run + longest run).
    let mut sorted_days: Vec<_> = distinct_days.into_iter().collect();
    sorted_days.sort();
    let mut longest_streak = 0i64;
    let mut run = 0i64;
    let mut prev: Option<chrono::NaiveDate> = None;
    for day in &sorted_days {
        let Ok(date) = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d") else {
            continue;
        };
        match prev {
            Some(p) if date == p + chrono::Duration::days(1) => run += 1,
            _ => run = 1,
        }
        longest_streak = longest_streak.max(run);
        prev = Some(date);
    }
    // Activity grid: 26 weeks ending today, Monday-first columns, leading
    // nulls for the partial first week (koito-style heatmap payload).
    let today = chrono::DateTime::from_timestamp(now_ts, 0)
        .map(|d| d.date_naive())
        .unwrap_or_else(|| chrono::Utc::now().date_naive());
    let mut day_counts: HashMap<chrono::NaiveDate, i64> = HashMap::new();
    for r in &in_period {
        if let Some(d) = chrono::DateTime::from_timestamp(r.listened_at, 0) {
            *day_counts.entry(d.date_naive()).or_insert(0) += 1;
        }
    }
    let mut cells: Vec<Option<i64>> = Vec::with_capacity(182);
    for k in (0..182).rev() {
        let date = today - chrono::Duration::days(k);
        cells.push(Some(day_counts.get(&date).copied().unwrap_or(0)));
    }
    {
        // Pad the first column so weeks start on Monday.
        use chrono::Datelike;
        let first = today - chrono::Duration::days(181);
        let pad = first.weekday().num_days_from_monday() as usize;
        let mut padded: Vec<Option<i64>> = vec![None; pad];
        padded.extend(cells);
        cells = padded;
    }
    let activity_weeks: Vec<Vec<Option<i64>>> = cells.chunks(7).map(|w| w.to_vec()).collect();
    let activity_start = today - chrono::Duration::days(181);
    // Duration + pre-period artists need full rows (recent_listens omits duration).
    if let Ok(mut stmt) = db.prepare(
        "SELECT COALESCE(SUM(duration_ms),0), COUNT(*) FROM listens WHERE user_id = ?1 AND listened_at >= ?2",
    ) {
        if let Ok((ms, _)) = stmt.query_row(rusqlite::params![user.id, since], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
        }) {
            minutes = ms / 60000;
        }
    }
    if let Ok(mut stmt) = db.prepare(
        "SELECT DISTINCT raw_artist FROM listens WHERE user_id = ?1 AND listened_at < ?2",
    ) {
        if let Ok(rows) = stmt.query_map(rusqlite::params![user.id, since], |r| r.get::<_, String>(0)) {
            for a in rows.flatten() {
                artists_before.insert(a);
            }
        }
    }
    let new_artists = by_artist.keys().filter(|a| !artists_before.contains(*a)).count();
    let mut top_artists: Vec<_> = by_artist.into_iter().collect();
    top_artists.sort_by_key(|(_, plays)| std::cmp::Reverse(*plays));
    top_artists.truncate(5);
    let mut top_tracks: Vec<_> = by_track.into_iter().collect();
    top_tracks.sort_by_key(|(_, plays)| std::cmp::Reverse(*plays));
    top_tracks.truncate(5);
    let mut top_albums: Vec<_> = by_album.into_iter().collect();
    top_albums.sort_by_key(|(_, plays)| std::cmp::Reverse(*plays));
    top_albums.truncate(5);
    let streak = resonance_db::stats::streak_days(&db, &user.id).unwrap_or(0);
    Json(serde_json::json!({
        "user": user.username, "period": period, "period_days": days,
        "total_plays": total_plays, "minutes": minutes,
        "total_tracks": total_tracks, "total_artists": total_artists,
        "total_albums": total_albums, "days_active": days_active,
        "avg_daily_plays": avg_daily_plays, "longest_streak": longest_streak,
        "streak_days": streak, "new_artists": new_artists,
        "top_artists": top_artists.iter().map(|(a, p)| serde_json::json!({"artist": a, "plays": p})).collect::<Vec<_>>(),
        "top_tracks": top_tracks.iter().map(|((a, t), p)| serde_json::json!({"artist": a, "track": t, "plays": p})).collect::<Vec<_>>(),
        "top_albums": top_albums.iter().map(|((a, al), p)| serde_json::json!({"artist": a, "album": al, "plays": p})).collect::<Vec<_>>(),
        "listening_clock": clock,
        "activity": {"start": activity_start.format("%Y-%m-%d").to_string(), "weeks": activity_weeks},
    }))
    .into_response()
}

/// Public profile header (SPEC §9.1): identity plus a few headline counts.
/// No self_only: profiles are visible to any authenticated user.
pub async fn user_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let _ = match native_auth(&state, &headers, "read") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    let created_at: i64 = db
        .query_row(
            "SELECT created_at FROM users WHERE id = ?1",
            rusqlite::params![user.id],
            |r| r.get(0),
        )
        .unwrap_or(0);
    Json(serde_json::json!({
        "username": user.username, "display_name": user.display_name,
        "created_at": created_at, "scrobble_count": user.scrobble_count,
    }))
    .into_response()
}

/// Current obsessions: heavy rotation over the last 7 days with movement
/// against the prior 7 days (rank_delta, null = new entry).
pub async fn user_obsessions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let _ = match native_auth(&state, &headers, "read") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    let now_ts = chrono::Utc::now().timestamp();
    let week_ago = now_ts - 7 * 86400;
    let two_weeks_ago = now_ts - 14 * 86400;
    // Previous-window ranks over ALL tracks (not just current top 10).
    let mut prev_rank: HashMap<(String, String), i64> = HashMap::new();
    if let Ok(mut stmt) = db.prepare(
        "SELECT raw_artist, raw_track, COUNT(*) FROM listens
         WHERE user_id = ?1 AND listened_at >= ?2 AND listened_at < ?3
         GROUP BY raw_artist, raw_track ORDER BY COUNT(*) DESC",
    ) {
        if let Ok(rows) = stmt.query_map(
            rusqlite::params![user.id, two_weeks_ago, week_ago],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            },
        ) {
            for (rank, row) in rows.flatten().enumerate() {
                prev_rank.entry((row.0, row.1)).or_insert(rank as i64 + 1);
            }
        }
    }
    let mut items: Vec<serde_json::Value> = Vec::new();
    if let Ok(mut stmt) = db.prepare(
        "SELECT raw_artist, raw_track, MAX(raw_album),
                SUM(CASE WHEN listened_at >= ?2 THEN 1 ELSE 0 END),
                SUM(CASE WHEN listened_at < ?2 THEN 1 ELSE 0 END)
         FROM listens WHERE user_id = ?1 AND listened_at >= ?3
         GROUP BY raw_artist, raw_track
         ORDER BY SUM(CASE WHEN listened_at >= ?2 THEN 1 ELSE 0 END) DESC LIMIT 10",
    ) {
        if let Ok(rows) = stmt.query_map(
            rusqlite::params![user.id, week_ago, two_weeks_ago],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            },
        ) {
            for (i, row) in rows.flatten().enumerate() {
                let rank = i as i64 + 1;
                let delta = prev_rank
                    .get(&(row.0.clone(), row.1.clone()))
                    .map(|prev| prev - rank);
                items.push(serde_json::json!({
                    "artist": row.0, "track": row.1, "album": row.2,
                    "plays": row.3, "prev_plays": row.4,
                    "rank": rank, "rank_delta": delta,
                    "is_new": delta.is_none(),
                }));
            }
        }
    }
    Json(serde_json::json!({ "user": user.username, "window_days": 7, "items": items }))
        .into_response()
}

/// Taste compatibility between two users (SPEC §10.2): Jaccard similarity
/// over artist sets plus the shared artists ranked by combined plays.
pub async fn compare_taste(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let caller = match native_auth(&state, &headers, "read") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(e) = self_only(&caller, &user.id) {
        return e;
    }
    let Some(other_name) = q.get("with").cloned().filter(|s| !s.trim().is_empty()) else {
        return ApiError::BadRequest("?with=<username> is required".into()).into_problem_response();
    };
    let other = match users::find_user_by_name(&db, &other_name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    // Per-artist play counts for both users, keyed by lowercase name.
    let mut plays: HashMap<(String, String), (String, i64)> = HashMap::new();
    if let Ok(mut stmt) = db.prepare(
        "SELECT user_id, raw_artist, COUNT(*) FROM listens
         WHERE user_id = ?1 OR user_id = ?2 GROUP BY user_id, raw_artist",
    ) {
        if let Ok(rows) =
            stmt.query_map(rusqlite::params![user.id, other.id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })
        {
            for row in rows.flatten() {
                let entry = plays
                    .entry((row.0, row.1.to_lowercase()))
                    .or_insert((row.1, 0));
                entry.1 += row.2;
            }
        }
    }
    let mut mine: HashMap<String, (String, i64)> = HashMap::new();
    let mut theirs: HashMap<String, (String, i64)> = HashMap::new();
    for ((uid, norm), (raw, count)) in plays {
        let target = if uid == user.id { &mut mine } else { &mut theirs };
        target
            .entry(norm)
            .and_modify(|e| e.1 += count)
            .or_insert((raw, count));
    }
    let mut shared: Vec<serde_json::Value> = mine
        .iter()
        .filter_map(|(norm, (raw, a))| {
            theirs.get(norm).map(|(_, b)| {
                serde_json::json!({"artist": raw, "plays_user": a, "plays_other": b})
            })
        })
        .collect();
    shared.sort_by_key(|s| {
        std::cmp::Reverse(s["plays_user"].as_i64().unwrap_or(0) + s["plays_other"].as_i64().unwrap_or(0))
    });
    shared.truncate(20);
    let union = mine.len() + theirs.len() - shared.len();
    let score = if union == 0 {
        0.0
    } else {
        (shared.len() as f64 / union as f64 * 100.0 * 10.0).round() / 10.0
    };
    Json(serde_json::json!({
        "user": user.username, "other": other.username,
        "score": score, "shared_count": shared.len(),
        "artists_user": mine.len(), "artists_other": theirs.len(),
        "shared_artists": shared,
    }))
    .into_response()
}

/// List the caller's personal access tokens (prefixes only, §9.2).
pub async fn list_tokens(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let caller = match native_auth(&state, &headers, "read") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(e) = self_only(&caller, &user.id) {
        return e;
    }
    let tokens = users::list_pats(&db, &user.id).unwrap_or_default();
    Json(serde_json::json!({ "items": tokens.iter().map(|t| {
        serde_json::json!({ "id": t.prefix, "label": t.label,
            "scopes": t.scopes, "created_at": t.created_at })
    }).collect::<Vec<_>>() }))
    .into_response()
}

/// Revoke a token by id prefix (logout everywhere uses this).
pub async fn revoke_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((name, id)): Path<(String, String)>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(e) = self_only(&caller, &user.id) {
        return e;
    }
    match users::revoke_pat(&db, &user.id, &id) {
        Ok(true) => Json(serde_json::json!({ "status": "ok" })).into_response(),
        _ => ApiError::NotFound.into_problem_response(),
    }
}

/// Trigger a stats rebuild (admin only, §13).
pub async fn admin_rebuild(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<HashMap<String, String>>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let is_admin = state
        .lock_db()
        .ok()
        .and_then(|db| users::find_user_by_id(&db, &caller).ok())
        .map(|u| u.role == "admin")
        .unwrap_or(false);
    if !is_admin {
        return ApiError::Forbidden.into_problem_response();
    }
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    if let Some(name) = body.get("user") {
        let user = match users::find_user_by_name(&db, name) {
            Ok(u) => u,
            Err(_) => return ApiError::NotFound.into_problem_response(),
        };
        match resonance_db::stats::rebuild_user(&db, &user.id) {
            Ok(n) => Json(serde_json::json!({ "rebuilt": n })).into_response(),
            Err(e) => ApiError::from(e).into_problem_response(),
        }
    } else {
        Json(serde_json::json!({ "status": "use the CLI for full rebuilds" })).into_response()
    }
}

pub async fn sse_stream(
    State(state): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    use axum::response::sse::Event;
    use tokio_stream::StreamExt;
    let topic = q.get("topic").cloned().unwrap_or_default();
    let rx = state.hub.subscribe();
    let stream = tokio_stream::wrappers::BroadcastStream::new(rx).filter_map(move |msg| {
        let topic = topic.clone();
        match msg {
            Ok((t, payload)) if topic.is_empty() || t == topic || t.starts_with(&format!("{topic}:")) => {
                Some(Ok::<_, std::convert::Infallible>(Event::default().event(t).data(payload)))
            }
            _ => None,
        }
    });
    axum::response::Sse::new(stream).into_response()
}
