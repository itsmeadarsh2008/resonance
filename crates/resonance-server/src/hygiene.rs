//! Scrobble hygiene: user normalization rules, aliases, app passwords,
//! destination backfill, DLQ replay (§6.4, §6.6, §9.2, §12.3).

use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
    Json,
};
use resonance_core::normalize::{apply_rules, NormalizableFields, Rule, RuleAction, RuleField};
use resonance_db::{db::Db, social, users};
use serde::Deserialize;
use std::collections::HashMap;

use crate::{errors::ApiError, native::native_auth, state::AppState};

async fn is_admin(db: &Db, user_id: &str) -> bool {
    users::find_user_by_id(db, user_id)
        .await
        .map(|u| u.role == "admin")
        .unwrap_or(false)
}

/// Apply a user's enabled rules in order; returns normalized fields.
pub async fn apply_user_rules(
    db: &Db,
    user_id: &str,
    artist: &str,
    track: &str,
    album: Option<&str>,
) -> (String, String, Option<String>) {
    let rows = social::list_rules(db, user_id).await.unwrap_or_default();
    let mut rules = Vec::new();
    for r in rows.into_iter().filter(|r| r.enabled) {
        let field = match r.field.as_str() {
            "artist" => RuleField::Artist,
            "album" => RuleField::Album,
            _ => RuleField::Track,
        };
        let action = RuleAction::ReplaceMatch {
            replacement: r.replacement,
        };
        if let Ok(rule) = Rule::compile(r.name, field, &r.pattern, action) {
            rules.push(rule);
        }
    }
    if rules.is_empty() {
        return (
            artist.to_string(),
            track.to_string(),
            album.map(|s| s.to_string()),
        );
    }
    let mut fields = NormalizableFields {
        artist: artist.to_string(),
        track: track.to_string(),
        album: album.map(|s| s.to_string()),
        extra: Vec::new(),
    };
    apply_rules(&mut fields, &rules);
    (fields.artist, fields.track, fields.album)
}

// --- rules ---------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct RuleBody {
    pub name: String,
    pub field: String,
    pub pattern: String,
    pub replacement: Option<String>,
    pub position: Option<i64>,
}

#[allow(clippy::result_large_err)]
async fn self_user(
    state: &AppState,
    headers: &HeaderMap,
    name: &str,
    need: &str,
) -> Result<String, Response> {
    let caller = native_auth(state, headers, need).await?;
    let user = users::find_user_by_name(&state.db, name)
        .await
        .map_err(|_| ApiError::NotFound.into_problem_response())?;
    if caller != user.id {
        return Err(ApiError::Forbidden.into_problem_response());
    }
    Ok(user.id)
}

pub async fn list_rules(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let uid = match self_user(&state, &headers, &name, "read").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let rules = social::list_rules(db, &uid).await.unwrap_or_default();
    Json(serde_json::json!({ "items": rules.iter().map(|r| {
        serde_json::json!({ "id": r.id, "name": r.name, "field": r.field,
            "pattern": r.pattern, "replacement": r.replacement, "position": r.position,
            "enabled": r.enabled })
    }).collect::<Vec<_>>() }))
    .into_response()
}

pub async fn add_rule(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(body): Json<RuleBody>,
) -> Response {
    let uid = match self_user(&state, &headers, &name, "scrobble").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    if !["artist", "track", "album"].contains(&body.field.as_str()) {
        return ApiError::BadRequest("field must be artist, track or album".into())
            .into_problem_response();
    }
    // Validate the regex before storing.
    if Rule::compile(
        &body.name,
        RuleField::Track,
        &body.pattern,
        RuleAction::ReplaceMatch {
            replacement: String::new(),
        },
    )
    .is_err()
    {
        return ApiError::BadRequest("invalid regex".into()).into_problem_response();
    }
    let db = &state.db;
    match social::add_rule(
        db,
        &uid,
        &body.name,
        &body.field,
        &body.pattern,
        "replace",
        body.replacement.as_deref().unwrap_or(""),
        body.position.unwrap_or(0),
    )
    .await
    {
        Ok(id) => (
            axum::http::StatusCode::CREATED,
            Json(serde_json::json!({ "id": id })),
        )
            .into_response(),
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

pub async fn delete_rule(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((name, id)): Path<(String, String)>,
) -> Response {
    let uid = match self_user(&state, &headers, &name, "scrobble").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    match social::delete_rule(db, &uid, &id).await {
        Ok(true) => Json(serde_json::json!({ "status": "ok" })).into_response(),
        _ => ApiError::NotFound.into_problem_response(),
    }
}

// --- aliases (entity merges, §6.6) -----------------------------------------

#[derive(Debug, Deserialize)]
pub struct AliasBody {
    pub canonical: String,
    pub alias: String,
    pub kind: String,
}

pub async fn upsert_alias(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<AliasBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    if !is_admin(&state.db, &caller).await {
        return ApiError::Forbidden.into_problem_response();
    }
    if !["artist", "track", "album"].contains(&body.kind.as_str()) {
        return ApiError::BadRequest("kind must be artist, track or album".into())
            .into_problem_response();
    }
    let db = &state.db;
    match social::upsert_alias(db, &body.canonical, &body.alias, &body.kind).await {
        Ok(()) => Json(serde_json::json!({ "status": "ok" })).into_response(),
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

// --- app passwords (§9.2) ---------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct AppPasswordBody {
    pub label: String,
}

pub async fn list_app_passwords(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let uid = match self_user(&state, &headers, &name, "read").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let items = social::list_app_passwords(db, &uid)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|(id, label, created_at)| {
            serde_json::json!({ "id": id, "label": label, "created_at": created_at })
        })
        .collect::<Vec<_>>();
    Json(serde_json::json!({ "items": items })).into_response()
}

pub async fn create_app_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(body): Json<AppPasswordBody>,
) -> Response {
    let uid = match self_user(&state, &headers, &name, "scrobble").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    match users::create_app_password(db, &uid, &body.label).await {
        // Returned once: never stored, never logged.
        Ok(pw) => (
            axum::http::StatusCode::CREATED,
            Json(serde_json::json!({ "app_password": pw })),
        )
            .into_response(),
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

pub async fn revoke_app_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((name, id)): Path<(String, String)>,
) -> Response {
    let uid = match self_user(&state, &headers, &name, "scrobble").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    match social::revoke_app_password(db, &uid, &id).await {
        Ok(true) => Json(serde_json::json!({ "status": "ok" })).into_response(),
        _ => ApiError::NotFound.into_problem_response(),
    }
}

// --- backfill (§12.3) --------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct BackfillBody {
    pub since: Option<i64>,
}

pub async fn backfill_destination(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((name, id)): Path<(String, String)>,
    Json(body): Json<BackfillBody>,
) -> Response {
    let uid = match self_user(&state, &headers, &name, "scrobble").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let since = body.since.unwrap_or(0);
    let rows = social::backfill_listens(db, &uid, since)
        .await
        .unwrap_or_default();
    let mut queued = 0i64;
    for row in rows {
        let payload = serde_json::json!({
            "id": row.0, "artist": row.1, "track": row.2,
            "album": row.3, "listened_at": row.4, "source": "backfill",
            "private": false,
        });
        if social::enqueue_delivery(db, &id, Some(&row.0), &payload.to_string())
            .await
            .is_ok()
        {
            queued += 1;
        }
    }
    Json(serde_json::json!({ "queued": queued })).into_response()
}

// --- dead-letter queue ---------------------------------------------------------

pub async fn list_dlq(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    if !is_admin(&state.db, &caller).await {
        return ApiError::Forbidden.into_problem_response();
    }
    let db = &state.db;
    let limit: i64 = q
        .get("limit")
        .and_then(|l| l.parse().ok())
        .unwrap_or(50)
        .clamp(1, 200);
    let items = social::dlq_list(db, limit)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|row| {
            serde_json::json!({
                "id": row.0, "destination_id": row.1, "listen_id": row.2,
                "last_error": row.3, "created_at": row.4,
            })
        })
        .collect::<Vec<_>>();
    Json(serde_json::json!({ "items": items })).into_response()
}

pub async fn replay_dlq(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    if !is_admin(&state.db, &caller).await {
        return ApiError::Forbidden.into_problem_response();
    }
    let db = &state.db;
    let rows = social::dlq_all(db).await.unwrap_or_default();
    let mut replayed = 0i64;
    for row in rows {
        if social::enqueue_delivery(db, &row.1, row.2.as_deref(), &row.3)
            .await
            .is_ok()
        {
            social::dlq_remove(db, &row.0).await.ok();
            replayed += 1;
        }
    }
    Json(serde_json::json!({ "replayed": replayed })).into_response()
}
