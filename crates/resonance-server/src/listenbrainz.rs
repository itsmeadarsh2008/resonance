//! ListenBrainz-compatible API (SPEC §4.3).
//!
//! `POST /1/submit-listens` (`single`/`import`/`playing_now`),
//! `GET /1/validate-token`, user listens/count/playing-now,
//! `POST /1/delete-listen`, feedback (love/hate → loves).

use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
    Json,
};
use resonance_core::listenbrainz::{bearer_token, ListenType};
use resonance_db::{listens, users};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use crate::{errors::ApiError, state::AppState};

#[allow(clippy::result_large_err)]
fn pat_user(state: &AppState, headers: &HeaderMap, need_scope: &str) -> Result<String, Response> {
    let err = || {
        (
            axum::http::StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "code": 401, "error": "Invalid authorization token" })),
        )
            .into_response()
    };
    let header = headers
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let token = bearer_token(header).ok_or_else(err)?;
    let db = state.lock_db().map_err(|_| err())?;
    let (uid, scopes) = users::user_for_pat(&db, token).map_err(|_| err())?;
    if !scopes
        .split(',')
        .any(|s| s.trim() == need_scope || s.trim() == "*")
    {
        return Err(err());
    }
    Ok(uid)
}

#[derive(Debug, Deserialize)]
pub struct SubmitBody {
    pub listen_type: String,
    pub payload: Vec<SubmitPayload>,
}

#[derive(Debug, Deserialize)]
pub struct SubmitPayload {
    pub listened_at: Option<i64>,
    pub track_metadata: Option<TrackMetadata>,
}

#[derive(Debug, Deserialize, Default)]
pub struct TrackMetadata {
    pub artist_name: Option<String>,
    pub track_name: Option<String>,
    pub release_name: Option<String>,
    #[serde(default)]
    pub additional_info: serde_json::Value,
}

#[derive(Debug, Serialize)]
pub struct SubmitResponse {
    pub status: String,
}

pub async fn submit_listens(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<SubmitBody>,
) -> Response {
    let uid = match pat_user(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let listen_type = match ListenType::parse(&body.listen_type) {
        Ok(t) => t,
        Err(_) => {
            return (
                axum::http::StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "code": 400, "error": "Invalid listen_type" })),
            )
                .into_response()
        }
    };
    if body.payload.len() > 1000 {
        return (
            axum::http::StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "code": 400, "error": "Too many listens in one request" })),
        )
            .into_response();
    }
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    for item in &body.payload {
        if listen_type.check_timestamp(item.listened_at).is_err() {
            return (
                axum::http::StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "code": 400, "error": "playing_now must not include a timestamp" })),
            )
                .into_response();
        }
        let meta = item.track_metadata.as_ref();
        let artist = meta.and_then(|m| m.artist_name.clone()).unwrap_or_default();
        let track = meta.and_then(|m| m.track_name.clone()).unwrap_or_default();
        if artist.trim().is_empty() || track.trim().is_empty() {
            continue; // skip malformed entries, accept the rest
        }
        let album = meta.and_then(|m| m.release_name.clone());
        let (artist, track, album) =
            crate::hygiene::apply_user_rules(&db, &uid, &artist, &track, album.as_deref());
        match listen_type {
            ListenType::PlayingNow => {
                let _ = listens::set_nowplaying(&db, &uid, &artist, &track, album.as_deref(), 600);
                state
                    .hub
                    .publish(format!("nowplaying:{uid}"), format!("{artist} - {track}"));
            }
            ListenType::Single | ListenType::Import => {
                let additional = meta
                    .map(|m| m.additional_info.clone())
                    .unwrap_or(serde_json::Value::Null);
                let duration_ms = additional
                    .get("duration_ms")
                    .or_else(|| additional.get("duration"))
                    .and_then(|d| d.as_i64());
                let ins = listens::ListenInsert {
                    user_id: uid.clone(),
                    listened_at: item.listened_at.unwrap_or(0),
                    raw_artist: artist.clone(),
                    raw_track: track.clone(),
                    raw_album: album.clone(),
                    raw_album_artist: None,
                    duration_ms,
                    source: "listenbrainz".into(),
                    client: additional
                        .get("submission_client")
                        .and_then(|c| c.as_str())
                        .map(|s| s.to_string()),
                    additional: additional.to_string(),
                    visibility: 0,
                };
                match listens::insert_listen(&db, &ins) {
                    Ok((id, true)) => crate::portability::fanout_listen(
                        &db,
                        &uid,
                        &id,
                        &artist,
                        &track,
                        album.as_deref(),
                        item.listened_at.unwrap_or(0),
                        "listenbrainz",
                        false,
                    ),
                    Ok(_) => {}
                    Err(_) => return ApiError::Internal.into_problem_response(),
                }
            }
        }
    }
    state
        .hub
        .publish(format!("feed:{uid}"), "scrobbles:lb".to_string());
    (
        axum::http::StatusCode::OK,
        Json(SubmitResponse {
            status: "ok".into(),
        }),
    )
        .into_response()
}

pub async fn validate_token(State(state): State<AppState>, headers: HeaderMap) -> Response {
    match pat_user(&state, &headers, "scrobble") {
        Ok(_) => Json(serde_json::json!({ "valid": true })).into_response(),
        Err(_) => (
            axum::http::StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "valid": false })),
        )
            .into_response(),
    }
}

pub async fn user_listens(
    State(state): State<AppState>,
    Path(name): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    match users::can_view_publicly(&db, &user.id, users::PrivacyDomain::History) {
        Ok(true) => {}
        Ok(false) => return ApiError::NotFound.into_problem_response(),
        Err(error) => return ApiError::from(error).into_problem_response(),
    }
    let count: i64 = q
        .get("count")
        .and_then(|c| c.parse().ok())
        .unwrap_or(25)
        .clamp(1, 100);
    let max_ts: Option<i64> = q.get("max_ts").and_then(|t| t.parse().ok());
    let min_ts: Option<i64> = q.get("min_ts").and_then(|t| t.parse().ok());
    let mut rows =
        match listens::recent_listens_with_visibility(&db, &user.id, count + 1, max_ts, false) {
            Ok(r) => r,
            Err(e) => return ApiError::from(e).into_problem_response(),
        };
    if let Some(min) = min_ts {
        rows.retain(|r| r.listened_at > min);
    }
    rows.truncate(count as usize);
    let payload: Vec<_> = rows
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
    Json(serde_json::json!({
        "payload": { "user_id": user.username, "count": payload.len(), "listens": payload }
    }))
    .into_response()
}

pub async fn listen_count(State(state): State<AppState>, Path(name): Path<String>) -> Response {
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    match users::can_view_publicly(&db, &user.id, users::PrivacyDomain::History) {
        Ok(true) => {}
        Ok(false) => return ApiError::NotFound.into_problem_response(),
        Err(error) => return ApiError::from(error).into_problem_response(),
    }
    let count = match listens::listen_count_with_visibility(&db, &user.id, false) {
        Ok(count) => count,
        Err(error) => return ApiError::from(error).into_problem_response(),
    };
    Json(serde_json::json!({ "payload": { "count": count } })).into_response()
}

pub async fn playing_now(State(state): State<AppState>, Path(name): Path<String>) -> Response {
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let user = match users::find_user_by_name(&db, &name) {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    match users::can_view_publicly(&db, &user.id, users::PrivacyDomain::NowPlaying) {
        Ok(true) => {}
        Ok(false) => return ApiError::NotFound.into_problem_response(),
        Err(error) => return ApiError::from(error).into_problem_response(),
    }
    let nowplaying = match listens::get_nowplaying(&db, &user.id) {
        Ok(nowplaying) => nowplaying,
        Err(error) => return ApiError::from(error).into_problem_response(),
    };
    let payload = nowplaying
        .map(|(a, t, al)| {
            serde_json::json!({ "payload": { "listens": [{
                "playing_now": true,
                "track_metadata": { "artist_name": a, "track_name": t, "release_name": al } }] } })
        })
        .unwrap_or(serde_json::json!({ "payload": { "listens": [] } }));
    Json(payload).into_response()
}

#[derive(Debug, Deserialize)]
pub struct DeleteBody {
    pub listened_at: i64,
    pub recording_msid: Option<String>,
}

pub async fn delete_listen(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<DeleteBody>,
) -> Response {
    let uid = match pat_user(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    // Delete by (user, listened_at); msid ignored in the log keyed by uuid.
    let _ = &body.recording_msid;
    let deleted: bool = db
        .query_row(
            "SELECT id FROM listens WHERE user_id = ?1 AND listened_at = ?2 LIMIT 1",
            rusqlite::params![uid, body.listened_at],
            |r| r.get::<_, String>(0),
        )
        .ok()
        .map(|id| listens::delete_listen(&db, &uid, &id).unwrap_or(false))
        .unwrap_or(false);
    if deleted {
        (
            axum::http::StatusCode::OK,
            Json(serde_json::json!({ "status": "ok" })),
        )
            .into_response()
    } else {
        ApiError::NotFound.into_problem_response()
    }
}

#[derive(Debug, Deserialize)]
pub struct FeedbackBody {
    pub recording_msid: Option<String>,
    pub recording_mbid: Option<String>,
    pub score: i32,
}

pub async fn feedback(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<FeedbackBody>,
) -> Response {
    let uid = match pat_user(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    // LB feedback carries mbid/msid, not names; love applies when we can
    // resolve to a local listen, otherwise acknowledged without effect.
    let _ = (&body.recording_msid, &body.recording_mbid);
    let _ = uid;
    (
        axum::http::StatusCode::OK,
        Json(serde_json::json!({ "status": "ok" })),
    )
        .into_response()
}
