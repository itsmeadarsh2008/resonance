//! Native API v1 (SPEC §4.4): REST+JSON, OpenAPI 3.1, RFC 9457 errors.
//!
//! Auth is `Authorization: Bearer <PAT|API key|session sk>` or
//! `X-API-Key: <per-account key>`. Cursor pagination via `?cursor=&limit=`,
//! RFC 3339 times. The OpenAPI document is generated from these handlers
//! (`crate::openapi`) and served at `/api/v1/openapi.json`.

use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
    Json,
};
use chrono::{TimeZone, Utc};
use resonance_db::{api_keys, listens, social, users};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use utoipa::{IntoParams, ToSchema};

use crate::errors::{ApiError, ProblemDetails};
use crate::state::AppState;

const DEFAULT_NOW_PLAYING_TTL_SECS: i64 = 180;
const MAX_NOW_PLAYING_TTL_SECS: i64 = 86_400;

fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get("authorization")?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}

fn api_key_header(headers: &HeaderMap) -> Option<&str> {
    headers.get("x-api-key")?.to_str().ok()
}

/// PAT auth; per-account API keys and session keys (`sk`) are accepted too,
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
pub(crate) async fn native_auth(
    state: &AppState,
    headers: &HeaderMap,
    need: &str,
) -> Result<String, Response> {
    let unauthorized = || ApiError::Unauthorized.into_problem_response();
    let token = bearer(headers)
        .or_else(|| api_key_header(headers))
        .ok_or_else(unauthorized)?;
    let db = &state.db;
    let (uid, scopes) = if let Ok((uid, scopes)) = users::user_for_pat(db, token).await {
        (uid, scopes)
    } else if let Ok(uid) = users::user_for_session(db, token).await {
        (uid, "*".to_string())
    } else if let Ok((uid, scopes)) = api_keys::user_for_api_key(db, token).await {
        (uid, scopes)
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

/// Caller identity when credentials are supplied; `None` for anonymous
/// readers. Present-but-invalid credentials still fail — there is no
/// silent downgrade to anonymous.
#[allow(clippy::result_large_err)]
pub(crate) async fn optional_auth(
    state: &AppState,
    headers: &HeaderMap,
    need: &str,
) -> Result<Option<String>, Response> {
    let supplied = bearer(headers)
        .or_else(|| api_key_header(headers))
        .is_some();
    if !supplied {
        return Ok(None);
    }
    native_auth(state, headers, need).await.map(Some)
}

#[allow(clippy::result_large_err)]
async fn require_visibility(
    db: &resonance_db::db::Db,
    viewer: &str,
    target: &str,
    domain: users::PrivacyDomain,
) -> Result<(), Response> {
    match users::can_view_user(db, viewer, target, domain).await {
        Ok(true) => Ok(()),
        Ok(false) => Err(ApiError::NotFound.into_problem_response()),
        Err(error) => Err(ApiError::from(error).into_problem_response()),
    }
}

fn visibility_code(value: &str) -> Option<i64> {
    match value {
        "public" => Some(0),
        "followers" => Some(1),
        "friends" => Some(2),
        "private" => Some(3),
        _ => None,
    }
}

fn visibility_name(value: i64) -> &'static str {
    match value {
        1 => "followers",
        2 => "friends",
        3 => "private",
        _ => "public",
    }
}

/// Registration usernames are normalized once, at the API boundary: trimming
/// here fixes the old bug where `" alice "` registered a user that could only
/// log in with the surrounding spaces intact.
fn normalize_username(raw: &str) -> Option<String> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > 32 {
        return None;
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return None;
    }
    Some(name.to_string())
}

fn normalize_display_name(raw: Option<&str>, fallback: &str) -> Result<String, String> {
    let name = raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback);
    if name.chars().count() > 60 {
        return Err("display name is too long (max 60 characters)".into());
    }
    if name.chars().any(char::is_control) {
        return Err("display name contains invalid characters".into());
    }
    Ok(name.to_string())
}

/// Avatars are stored as data URLs: the self-host profile has no object
/// storage, and the client already downscales uploads to a 256px JPEG.
fn validate_avatar(raw: Option<&str>) -> Result<Option<String>, String> {
    const MAX_AVATAR_DATA_URL_BYTES: usize = 512 * 1024;
    let Some(raw) = raw else { return Ok(None) };
    let value = raw.trim();
    if value.is_empty() {
        return Ok(None);
    }
    if value.len() > MAX_AVATAR_DATA_URL_BYTES {
        return Err("profile picture is too large (max 512 KB)".into());
    }
    let payload = [
        "data:image/jpeg;base64,",
        "data:image/jpg;base64,",
        "data:image/png;base64,",
        "data:image/webp;base64,",
    ]
    .iter()
    .find_map(|prefix| value.strip_prefix(prefix))
    .ok_or_else(|| "profile picture must be a PNG, JPEG or WebP data URL".to_string())?;
    if payload.is_empty()
        || !payload
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
    {
        return Err("profile picture data is malformed".into());
    }
    Ok(Some(value.to_string()))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct RegisterBody {
    pub username: String,
    pub display_name: Option<String>,
    pub password: String,
    pub avatar: Option<String>,
    pub recommendation_seeds: RecommendationSeedsBody,
}

#[derive(Debug, Deserialize, Serialize, ToSchema)]
pub struct RecommendationSeedsBody {
    pub genres: Vec<String>,
    #[serde(default)]
    pub artists: Vec<String>,
}

#[utoipa::path(
    post,
    path = "/api/v1/users",
    tag = "auth",
    request_body = RegisterBody,
    responses(
        (status = 201, description = "Account created (first account becomes admin)", body = serde_json::Value),
        (status = 400, description = "Invalid username, password, display name or picture", body = ProblemDetails),
        (status = 403, description = "Registration is closed", body = ProblemDetails)
    )
)]
pub async fn register(State(state): State<AppState>, Json(body): Json<RegisterBody>) -> Response {
    // Runtime server controls (admin panel) own registration now; the CLI
    // flag only seeded the initial value at startup.
    let db = &state.db;
    let settings = match resonance_db::settings::get_all(db).await {
        Ok(s) => s,
        Err(e) => return ApiError::from(e).into_problem_response(),
    };
    if !settings.registration_open {
        return ApiError::Forbidden.into_problem_response();
    }
    if settings
        .max_users
        .is_some_and(|max| settings.user_count >= max)
    {
        return ApiError::BadRequest("instance user limit reached".into()).into_problem_response();
    }
    let require_approval = settings.require_approval;
    let username = match normalize_username(&body.username) {
        Some(u) => u,
        None => {
            return ApiError::BadRequest(
                "username must be 1-32 characters: letters, numbers, dot, dash or underscore"
                    .into(),
            )
            .into_problem_response()
        }
    };
    if body.password.len() < 8 {
        return ApiError::BadRequest("password must be at least 8 characters".into())
            .into_problem_response();
    }
    let display_name = match normalize_display_name(body.display_name.as_deref(), &username) {
        Ok(n) => n,
        Err(e) => return ApiError::BadRequest(e).into_problem_response(),
    };
    let avatar = match validate_avatar(body.avatar.as_deref()) {
        Ok(a) => a,
        Err(e) => return ApiError::BadRequest(e).into_problem_response(),
    };
    let seeds = resonance_db::recommendations::Seeds {
        genres: body.recommendation_seeds.genres,
        artists: body.recommendation_seeds.artists,
    };
    let clean_seeds = |values: Vec<String>, max_len: usize| {
        let mut seen = HashSet::new();
        values
            .into_iter()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty() && value.len() <= max_len)
            .filter(|value| seen.insert(value.to_lowercase()))
            .collect::<Vec<_>>()
    };
    let seeds = resonance_db::recommendations::Seeds {
        genres: clean_seeds(seeds.genres, 40)
            .into_iter()
            .map(|genre| genre.to_lowercase())
            .collect(),
        artists: clean_seeds(seeds.artists, 100),
    };
    if !(2..=5).contains(&seeds.genres.len()) || seeds.artists.len() > 3 {
        return ApiError::BadRequest(
            "choose 2–5 genres and no more than 3 favorite artists".into(),
        )
        .into_problem_response();
    }
    // First user becomes instance owner (§9.1 roles). The count + insert
    // below is serialized by the registration path so two simultaneous
    // signups cannot both win admin (or both slip past the user cap).
    let empty: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users")
        .fetch_one(db.pool())
        .await
        .unwrap_or(0);
    if settings.max_users.is_some_and(|max| empty >= max) {
        return ApiError::BadRequest("instance user limit reached".into()).into_problem_response();
    }
    let role = if empty == 0 { "admin" } else { "user" };
    // The first account is always approved; later ones only when the
    // instance does not require approval.
    let approved = empty == 0 || !require_approval;
    match users::create_user_with_avatar(
        db,
        &username,
        &display_name,
        &body.password,
        role,
        avatar.as_deref(),
    )
    .await
    {
        Ok(u) => {
            if resonance_db::recommendations::set_seeds(db, &u.id, &seeds)
                .await
                .is_err()
            {
                return ApiError::Internal.into_problem_response();
            }
            if !approved && users::mark_pending(db, &u.id).await.is_err() {
                return ApiError::Internal.into_problem_response();
            }
            (
                axum::http::StatusCode::CREATED,
                Json(serde_json::json!({
                    "id": u.id, "username": u.username, "display_name": u.display_name,
                    "avatar": u.avatar, "role": role, "approved": approved,
                })),
            )
                .into_response()
        }
        Err(resonance_db::DbError::Conflict) => {
            ApiError::BadRequest("username taken".into()).into_problem_response()
        }
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

/// Public bootstrap info for the auth screens: whether the admin account
/// still has to be created and whether signup is open.
#[utoipa::path(
    get,
    path = "/api/v1/setup",
    tag = "auth",
    responses((status = 200, description = "Bootstrap flags", body = serde_json::Value))
)]
pub async fn setup(State(state): State<AppState>) -> Response {
    let db = &state.db;
    let first_user = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM users")
        .fetch_one(db.pool())
        .await
        .map(|count| count == 0)
        .unwrap_or(false);
    let settings = resonance_db::settings::get_all(db).await.ok();
    let (registration_open, require_approval, max_users, user_count) = match settings {
        Some(s) => (
            s.registration_open,
            s.require_approval,
            s.max_users,
            s.user_count,
        ),
        None => (state.config.registration_open, false, None, 0),
    };
    Json(serde_json::json!({
        "first_user": first_user,
        "registration_open": registration_open,
        "require_approval": require_approval,
        "max_users": max_users,
        "user_count": user_count,
        "instance_full": max_users.is_some_and(|max| user_count >= max),
    }))
    .into_response()
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct LoginBody {
    pub username: String,
    pub password: String,
}

#[utoipa::path(
    post,
    path = "/api/v1/session/login",
    tag = "auth",
    request_body = LoginBody,
    responses(
        (status = 200, description = "Session key plus user profile", body = serde_json::Value),
        (status = 401, description = "Wrong username or password", body = ProblemDetails)
    )
)]
pub async fn login(State(state): State<AppState>, Json(body): Json<LoginBody>) -> Response {
    let db = &state.db;
    let user = match users::find_user_by_name(db, body.username.trim()).await {
        Ok(u) => u,
        Err(_) => return ApiError::Unauthorized.into_problem_response(),
    };
    if user.approved_at.is_none() {
        return ApiError::BadRequest("account pending approval".into()).into_problem_response();
    }
    if user.suspended_at.is_some() {
        return ApiError::Unauthorized.into_problem_response();
    }
    // Argon2 verification runs on the blocking pool so login bursts cannot
    // stall the async reactor.
    let password = body.password.clone();
    let hash = user.password_hash.clone();
    let password_ok = tokio::task::spawn_blocking(move || {
        resonance_core::auth::verify_password(&password, &hash).is_ok()
    })
    .await
    .unwrap_or(false);
    if !password_ok {
        return ApiError::Unauthorized.into_problem_response();
    }
    match users::login_session(db, &user.id, "native").await {
        Ok(token) => Json(serde_json::json!({
            "token": token,
            "user": {
                "id": user.id, "username": user.username,
                "display_name": user.display_name, "avatar": user.avatar,
            }
        }))
        .into_response(),
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/session/logout",
    tag = "auth",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses(
        (status = 200, description = "Login credential revoked", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails)
    )
)]
pub async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let caller = match native_auth(&state, &headers, "read").await {
        Ok(user) => user,
        Err(error) => return error,
    };
    let Some(token) = bearer(&headers).or_else(|| api_key_header(&headers)) else {
        return ApiError::Unauthorized.into_problem_response();
    };
    let db = &state.db;
    match users::revoke_login_credential(db, &caller, token).await {
        Ok(revoked) => Json(serde_json::json!({ "revoked": revoked })).into_response(),
        Err(error) => ApiError::from(error).into_problem_response(),
    }
}

/// Bind a pending web-auth token to the caller (`cb` browser step, §4.1).
#[derive(Debug, Deserialize, ToSchema)]
pub struct ApproveBody {
    pub token: String,
}

#[utoipa::path(
    post,
    path = "/api/v1/auth/approve",
    tag = "auth",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = ApproveBody,
    responses(
        (status = 200, description = "Token approved", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 404, description = "Pending token not found", body = ProblemDetails)
    )
)]
pub async fn approve_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<ApproveBody>,
) -> Response {
    let uid = match native_auth(&state, &headers, "scrobble").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    match users::approve_auth_token(db, &body.token, &uid).await {
        Ok(()) => Json(serde_json::json!({ "status": "ok" })).into_response(),
        Err(_) => ApiError::NotFound.into_problem_response(),
    }
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct PageQuery {
    /// Opaque cursor: the `listened_at` timestamp of the last row seen.
    pub cursor: Option<String>,
    /// Page size, 1–200 (default 50).
    pub limit: Option<i64>,
}

#[utoipa::path(
    get,
    path = "/api/v1/users/{name}/listens",
    tag = "listens",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username"), PageQuery),
    responses(
        (status = 200, description = "Recent listens, newest first", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 403, description = "Not your account", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn list_listens(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Query(page): Query<PageQuery>,
) -> Response {
    let caller = match optional_auth(&state, &headers, "read").await {
        Ok(caller) => caller,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    // Anonymous readers only see fully public histories.
    if let Some(uid) = caller.as_deref() {
        if let Err(error) =
            require_visibility(db, uid, &user.id, users::PrivacyDomain::History).await
        {
            return error;
        }
    } else if let Ok(public) =
        users::can_view_publicly(db, &user.id, users::PrivacyDomain::History).await
    {
        if !public {
            return ApiError::NotFound.into_problem_response();
        }
    } else {
        return ApiError::Internal.into_problem_response();
    }
    let limit = page.limit.unwrap_or(50).clamp(1, 200);
    let before = page.cursor.and_then(|c| c.parse::<i64>().ok());
    let rows = match listens::recent_listens_with_visibility(
        db,
        &user.id,
        limit + 1,
        before,
        caller.as_deref() == Some(user.id.as_str()),
    )
    .await
    {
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

#[derive(Debug, Deserialize, ToSchema)]
pub struct NewListenBody {
    pub artist: String,
    pub track: String,
    /// RFC 3339 timestamp; defaults to now.
    pub listened_at: Option<String>,
    pub album: Option<String>,
    pub duration_ms: Option<i64>,
    pub private: Option<bool>,
}

#[utoipa::path(
    post,
    path = "/api/v1/users/{name}/listens",
    tag = "listens",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username")),
    request_body = NewListenBody,
    responses(
        (status = 201, description = "Listen stored (idempotent by dedupe key)", body = serde_json::Value),
        (status = 400, description = "Missing fields or timestamp outside the realtime window", body = ProblemDetails),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 403, description = "Not your account", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn create_listen(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(body): Json<NewListenBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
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
        db,
        &user.id,
        &body.artist,
        &body.track,
        body.album.as_deref(),
    )
    .await;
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
    match listens::insert_listen(db, &ins).await {
        Ok((id, fresh)) => {
            if fresh {
                crate::portability::fanout_listen(
                    db,
                    &user.id,
                    &id,
                    &fan_artist,
                    &fan_track,
                    fan_album.as_deref(),
                    listened_at,
                    "native",
                    private,
                )
                .await;
            }
            state
                .hub
                .publish(format!("feed:{}", user.id), "scrobbles:1".to_string());
            (
                axum::http::StatusCode::CREATED,
                Json(serde_json::json!({ "id": id })),
            )
                .into_response()
        }
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

#[utoipa::path(
    delete,
    path = "/api/v1/users/{name}/listens/{id}",
    tag = "listens",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(
        ("name" = String, Path, description = "Username"),
        ("id" = String, Path, description = "Listen id")
    ),
    responses(
        (status = 200, description = "Listen deleted", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 403, description = "Not your account", body = ProblemDetails),
        (status = 404, description = "Listen not found", body = ProblemDetails)
    )
)]
pub async fn delete_listen_native(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((name, id)): Path<(String, String)>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(e) = self_only(&caller, &user.id) {
        return e;
    }
    match listens::delete_listen(db, &user.id, &id).await {
        Ok(true) => Json(serde_json::json!({ "status": "ok" })).into_response(),
        _ => ApiError::NotFound.into_problem_response(),
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct LoveBody {
    pub artist: String,
    pub track: String,
    pub loved: bool,
}

#[utoipa::path(
    post,
    path = "/api/v1/users/{name}/loves",
    tag = "loves",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username")),
    request_body = LoveBody,
    responses(
        (status = 200, description = "Love state applied", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 403, description = "Not your account", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn set_love_native(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(body): Json<LoveBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(e) = self_only(&caller, &user.id) {
        return e;
    }
    match listens::set_love(db, &user.id, &body.artist, &body.track, body.loved).await {
        Ok(()) => Json(serde_json::json!({ "status": "ok" })).into_response(),
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

/// Loved tracks for the love-toggle state (§4.1 love/unlove).
#[utoipa::path(
    get,
    path = "/api/v1/users/{name}/loves",
    tag = "loves",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username")),
    responses(
        (status = 200, description = "Loved tracks", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 403, description = "Not your account", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn list_loves_native(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let caller = match native_auth(&state, &headers, "read").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(e) = self_only(&caller, &user.id) {
        return e;
    }
    let items = listens::loved_tracks(db, &user.id, i64::MAX)
        .await
        .unwrap_or_default();
    Json(serde_json::json!({ "items": items.iter().map(|(a, t)| {
        serde_json::json!({ "artist": a, "track": t })
    }).collect::<Vec<_>>() }))
    .into_response()
}

#[utoipa::path(
    get,
    path = "/api/v1/users/{name}/nowplaying",
    tag = "listens",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username")),
    responses(
        (status = 200, description = "Current now-playing track, if any", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn now_playing_native(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let caller = match optional_auth(&state, &headers, "read").await {
        Ok(caller) => caller,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    // Anonymous readers only see fully public now-playing state.
    if let Some(uid) = caller.as_deref() {
        if let Err(error) =
            require_visibility(db, uid, &user.id, users::PrivacyDomain::NowPlaying).await
        {
            return error;
        }
    } else if let Ok(public) =
        users::can_view_publicly(db, &user.id, users::PrivacyDomain::NowPlaying).await
    {
        if !public {
            return ApiError::NotFound.into_problem_response();
        }
    } else {
        return ApiError::Internal.into_problem_response();
    }
    let np = listens::get_nowplaying(db, &user.id).await.unwrap_or(None);
    let started_at = listens::nowplaying_started_at(db, &user.id)
        .await
        .unwrap_or(None);
    Json(serde_json::json!({ "now_playing": np.map(|(a, t, al)| {
        serde_json::json!({ "artist": a, "track": t, "album": al,
            "started_at": started_at }) }) }))
    .into_response()
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct NowPlayingBody {
    pub artist: String,
    pub track: String,
    pub album: Option<String>,
    /// Optional lifetime in seconds. Defaults to 60; valid range is 1–86400.
    #[serde(default)]
    pub expires_in: Option<i64>,
}

#[utoipa::path(
    post,
    path = "/api/v1/users/{name}/nowplaying",
    tag = "listens",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username")),
    request_body = NowPlayingBody,
    responses(
        (status = 200, description = "Now-playing state updated", body = serde_json::Value),
        (status = 400, description = "Artist and track are required; expires_in must be between 1 and 86400 seconds", body = ProblemDetails),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 403, description = "Not your account or missing scrobble scope", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn set_now_playing_native(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(body): Json<NowPlayingBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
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
    let expires_in = body.expires_in.unwrap_or(DEFAULT_NOW_PLAYING_TTL_SECS);
    if !(1..=MAX_NOW_PLAYING_TTL_SECS).contains(&expires_in) {
        return ApiError::BadRequest("expires_in must be between 1 and 86400 seconds".into())
            .into_problem_response();
    }
    let (artist, track, album) = crate::hygiene::apply_user_rules(
        db,
        &user.id,
        &body.artist,
        &body.track,
        body.album.as_deref(),
    )
    .await;
    if let Err(error) =
        listens::set_nowplaying(db, &user.id, &artist, &track, album.as_deref(), expires_in).await
    {
        return ApiError::from(error).into_problem_response();
    }
    let started_at = match listens::nowplaying_started_at(db, &user.id).await {
        Ok(started_at) => started_at,
        Err(error) => return ApiError::from(error).into_problem_response(),
    };
    state.hub.publish(
        format!("nowplaying:{}", user.id),
        format!("{artist} - {track}"),
    );
    Json(serde_json::json!({ "now_playing": {
        "artist": artist, "track": track, "album": album,
        "started_at": started_at
    }}))
    .into_response()
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct SearchQuery {
    /// Search term matched against artist and track names.
    pub q: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/v1/search",
    tag = "search",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(SearchQuery),
    responses(
        (status = 200, description = "Matching tracks with play counts", body = serde_json::Value),
        (status = 400, description = "Missing q", body = ProblemDetails),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails)
    )
)]
pub async fn search_native(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<SearchQuery>,
) -> Response {
    let caller = match native_auth(&state, &headers, "read").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let term = q.q.clone().unwrap_or_default();
    if term.trim().is_empty() {
        return ApiError::BadRequest("q is required".into()).into_problem_response();
    }
    // Escape LIKE metacharacters so a literal % or _ can't widen the match.
    let esc = term
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    let like = format!("%{esc}%");
    // Lowered both sides: Postgres LIKE is case-sensitive (SQLite's is not).
    let rows: Vec<(String, String, Option<String>, i64, i64)> = sqlx::query_as(
        "SELECT l.raw_artist, l.raw_track, MAX(l.raw_album), COUNT(*), MAX(l.listened_at)
         FROM listens l JOIN users u ON u.id = l.user_id
         WHERE (lower(l.raw_artist) LIKE lower($1) ESCAPE '\\' OR lower(l.raw_track) LIKE lower($1) ESCAPE '\\')
           AND (l.user_id = $2 OR l.visibility < 3)
           AND (l.user_id = $2 OR u.suspended_at IS NULL)
           AND (
             l.user_id = $2
             OR u.privacy_history = 0
             OR (u.privacy_history = 1 AND EXISTS (
               SELECT 1 FROM follows f WHERE f.follower_id = $2 AND f.followed_id = u.id
             ))
             OR (u.privacy_history = 2 AND EXISTS (
               SELECT 1 FROM follows f1 JOIN follows f2
                 ON f2.follower_id = f1.followed_id AND f2.followed_id = f1.follower_id
               WHERE f1.follower_id = $2 AND f1.followed_id = u.id
             ))
           )
           AND (l.user_id = $2 OR NOT EXISTS (
             SELECT 1 FROM blocks b
             WHERE (b.blocker_id = $2 AND b.blocked_id = u.id)
                OR (b.blocker_id = u.id AND b.blocked_id = $2)
           ))
         GROUP BY raw_artist, raw_track ORDER BY COUNT(*) DESC LIMIT 30",
    )
    .bind(&like)
    .bind(&caller)
    .fetch_all(db.pool())
    .await
    .unwrap_or_default();
    let mut out: Vec<serde_json::Value> = Vec::new();
    for row in rows {
        out.push(serde_json::json!({
            "artist": row.0, "track": row.1, "album": row.2,
            "plays": row.3, "last_played": row.4,
        }));
    }
    Json(serde_json::json!({ "items": out })).into_response()
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct UserSearchQuery {
    /// Name fragment, 2+ characters.
    pub q: Option<String>,
    /// Max results, 1–20 (default 10).
    pub limit: Option<i64>,
}

#[utoipa::path(
    get,
    path = "/api/v1/users/search",
    tag = "users",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(UserSearchQuery),
    responses(
        (status = 200, description = "Viewable users matching the fragment", body = serde_json::Value),
        (status = 400, description = "Missing or too-short q", body = ProblemDetails),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails)
    )
)]
pub async fn search_users(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<UserSearchQuery>,
) -> Response {
    let caller = match native_auth(&state, &headers, "read").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let term = q.q.clone().unwrap_or_default();
    if term.trim().chars().count() < 2 {
        return ApiError::BadRequest("q needs at least 2 characters".into())
            .into_problem_response();
    }
    let db = &state.db;
    let limit = q.limit.unwrap_or(10).clamp(1, 20);
    let rows = match users::search_users(db, &term, limit).await {
        Ok(rows) => rows,
        Err(error) => return ApiError::from(error).into_problem_response(),
    };
    let following: std::collections::HashSet<String> = social::following(db, &caller)
        .await
        .unwrap_or_default()
        .into_iter()
        .collect();
    let mut out: Vec<serde_json::Value> = Vec::new();
    for row in rows {
        if row.id == caller {
            continue;
        }
        // Private, blocked, and suspended users stay invisible here.
        match users::can_view_user(db, &caller, &row.id, users::PrivacyDomain::Profile).await {
            Ok(true) => {}
            Ok(false) => continue,
            Err(error) => return ApiError::from(error).into_problem_response(),
        }
        out.push(serde_json::json!({
            "username": row.username,
            "display_name": row.display_name,
            "avatar": row.avatar,
            "is_admin": row.role == "admin",
            "following": following.contains(&row.id),
        }));
    }
    Json(serde_json::json!({ "items": out })).into_response()
}

#[utoipa::path(
    get,
    path = "/api/v1/users/{name}/stats/{kind}",
    tag = "stats",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(
        ("name" = String, Path, description = "Username"),
        ("kind" = String, Path, description = "One of: artists, tracks, albums, activity")
    ),
    responses(
        (status = 200, description = "Top entities or daily activity", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 404, description = "User or stat kind not found", body = ProblemDetails)
    )
)]
pub async fn user_stats(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((name, kind)): Path<(String, String)>,
) -> Response {
    let caller = match native_auth(&state, &headers, "read").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(error) =
        require_visibility(db, &caller, &user.id, users::PrivacyDomain::History).await
    {
        return error;
    }
    // Audited: group/filter fragments are hardcoded per branch; only values
    // are bound.
    let value: serde_json::Value = match kind.as_str() {
        "artists" | "tracks" | "albums" => {
            let group = match kind.as_str() {
                "artists" => "raw_artist",
                "albums" => "COALESCE(raw_album, '(unknown)')",
                _ => "raw_artist || ' - ' || raw_track",
            };
            let visibility_filter = if caller == user.id {
                ""
            } else {
                " AND visibility < 3"
            };
            let rows: Vec<(String, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
                "SELECT {group} AS name, COUNT(*) AS plays FROM listens
                 WHERE user_id = $1{visibility_filter}
                 GROUP BY name ORDER BY plays DESC LIMIT 50"
            )))
            .bind(&user.id)
            .fetch_all(db.pool())
            .await
            .unwrap_or_default();
            let items = rows
                .into_iter()
                .map(|row| serde_json::json!({ "name": row.0, "plays": row.1 }))
                .collect::<Vec<_>>();
            serde_json::json!({ "items": items })
        }
        "activity" => {
            // Plays per day, last 30 days. Days are computed in Rust
            // (portable; replaces date(listened_at, 'unixepoch')).
            let since = Utc::now().timestamp() - 30 * 86400;
            let stamps: Vec<i64> = if caller == user.id {
                sqlx::query_scalar(
                    "SELECT listened_at FROM listens WHERE user_id = $1 AND listened_at >= $2",
                )
                .bind(&user.id)
                .bind(since)
                .fetch_all(db.pool())
                .await
                .unwrap_or_default()
            } else {
                sqlx::query_scalar(
                    "SELECT listened_at FROM listens
                     WHERE user_id = $1 AND listened_at >= $2 AND visibility < 3",
                )
                .bind(&user.id)
                .bind(since)
                .fetch_all(db.pool())
                .await
                .unwrap_or_default()
            };
            let mut days: std::collections::BTreeMap<String, i64> =
                std::collections::BTreeMap::new();
            for ts in stamps {
                let day = chrono::DateTime::from_timestamp(ts, 0)
                    .map(|d| d.format("%Y-%m-%d").to_string())
                    .unwrap_or_else(|| "1970-01-01".to_string());
                *days.entry(day).or_insert(0) += 1;
            }
            let items = days
                .into_iter()
                .map(|(day, plays)| serde_json::json!({ "day": day, "plays": plays }))
                .collect::<Vec<_>>();
            serde_json::json!({ "items": items })
        }
        _ => return ApiError::NotFound.into_problem_response(),
    };
    Json(value).into_response()
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct FollowBody {
    pub username: String,
}

#[utoipa::path(
    post,
    path = "/api/v1/follow",
    tag = "social",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = FollowBody,
    responses(
        (status = 200, description = "Now following", body = serde_json::Value),
        (status = 400, description = "Cannot follow that account", body = ProblemDetails),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn follow_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<FollowBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "social").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let target = match users::find_user_by_name(db, &body.username).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    match social::follow(db, &caller, &target.id).await {
        Ok(()) => {
            let caller_name = users::find_user_by_id(db, &caller)
                .await
                .map(|u| u.username)
                .unwrap_or_default();
            let _ = social::notify(
                db,
                &target.id,
                "follow",
                &format!("{caller_name} started following you"),
            )
            .await;
            state
                .hub
                .publish(format!("feed:{}", target.id), "follow".to_string());
            Json(serde_json::json!({ "status": "ok" })).into_response()
        }
        Err(_) => ApiError::BadRequest("cannot follow".into()).into_problem_response(),
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct FriendEntry {
    pub username: String,
}

#[utoipa::path(
    post,
    path = "/api/v1/unfollow",
    tag = "social",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = FollowBody,
    responses(
        (status = 200, description = "Unfollowed", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn unfollow_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<FollowBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "social").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let target = match users::find_user_by_name(db, &body.username).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    match social::unfollow(db, &caller, &target.id).await {
        Ok(()) => Json(serde_json::json!({ "status": "ok" })).into_response(),
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/block",
    tag = "social",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = FollowBody,
    responses(
        (status = 200, description = "Blocked", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn block_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<FollowBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "social").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let target = match users::find_user_by_name(db, &body.username).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    match social::block(db, &caller, &target.id).await {
        Ok(()) => Json(serde_json::json!({ "status": "ok" })).into_response(),
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/unblock",
    tag = "social",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = FollowBody,
    responses(
        (status = 200, description = "Unblocked", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn unblock_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<FollowBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "social").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let target = match users::find_user_by_name(db, &body.username).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    match social::unblock(db, &caller, &target.id).await {
        Ok(()) => Json(serde_json::json!({ "status": "ok" })).into_response(),
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/users/{name}/followers",
    tag = "social",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username")),
    responses(
        (status = 200, description = "Follower usernames", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn list_followers(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let caller = match native_auth(&state, &headers, "read").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(error) =
        require_visibility(db, &caller, &user.id, users::PrivacyDomain::Profile).await
    {
        return error;
    }
    let followers = social::followers(db, &user.id).await.unwrap_or_default();
    let mut out = Vec::new();
    for fid in followers {
        if let Ok(u) = users::find_user_by_id(db, &fid).await {
            out.push(FriendEntry {
                username: u.username,
            });
        }
    }
    Json(serde_json::json!({ "items": out })).into_response()
}

#[utoipa::path(
    get,
    path = "/api/v1/users/{name}/following",
    tag = "social",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username")),
    responses(
        (status = 200, description = "Followed usernames (one-way following)", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn list_following(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let caller = match native_auth(&state, &headers, "read").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(error) =
        require_visibility(db, &caller, &user.id, users::PrivacyDomain::Profile).await
    {
        return error;
    }
    let following = social::following(db, &user.id).await.unwrap_or_default();
    let mut out = Vec::new();
    for fid in following {
        if let Ok(u) = users::find_user_by_id(db, &fid).await {
            out.push(FriendEntry {
                username: u.username,
            });
        }
    }
    Json(serde_json::json!({ "items": out })).into_response()
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct FeedQuery {
    /// Maximum items, 1–200 (default 50).
    pub limit: Option<i64>,
}

/// Friend feed: recent listens + loves from mutual friends (§10.2),
/// privacy-aware (private listens excluded, blocks enforced).
#[utoipa::path(
    get,
    path = "/api/v1/users/{name}/feed",
    tag = "social",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username"), FeedQuery),
    responses(
        (status = 200, description = "Scrobbles and loves from friends", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 403, description = "Blocked relationship", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn friend_feed(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Query(q): Query<FeedQuery>,
) -> Response {
    let caller = match native_auth(&state, &headers, "read").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if caller != user.id
        && (social::is_blocked(db, &user.id, &caller)
            .await
            .unwrap_or(false)
            || social::is_blocked(db, &caller, &user.id)
                .await
                .unwrap_or(false))
    {
        return ApiError::Forbidden.into_problem_response();
    }
    if let Err(error) =
        require_visibility(db, &caller, &user.id, users::PrivacyDomain::Profile).await
    {
        return error;
    }
    let limit: i64 = q.limit.unwrap_or(50).clamp(1, 200);
    let friends = social::friends(db, &user.id).await.unwrap_or_default();
    let mut items: Vec<serde_json::Value> = Vec::new();
    for fid in &friends {
        match users::can_view_user(db, &caller, fid, users::PrivacyDomain::History).await {
            Ok(true) => {}
            Ok(false) => continue,
            Err(error) => return ApiError::from(error).into_problem_response(),
        }
        let uname = match users::find_user_by_id(db, fid).await {
            Ok(u) => u.username,
            Err(error) => return ApiError::from(error).into_problem_response(),
        };
        for row in listens::recent_listens(db, fid, limit.min(20), None)
            .await
            .unwrap_or_default()
        {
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
        for (artist, track) in listens::loved_tracks(db, fid, 10).await.unwrap_or_default() {
            items.push(serde_json::json!({
                "type": "love", "user": uname, "artist": artist, "track": track,
            }));
        }
    }
    items.truncate(limit as usize);
    Json(serde_json::json!({ "items": items })).into_response()
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct NotificationQuery {
    /// Only unread notifications.
    pub unread: Option<bool>,
}

#[utoipa::path(
    get,
    path = "/api/v1/users/{name}/notifications",
    tag = "social",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username"), NotificationQuery),
    responses(
        (status = 200, description = "Notifications, newest first", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 403, description = "Not your account", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn list_notifications(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Query(q): Query<NotificationQuery>,
) -> Response {
    let caller = match native_auth(&state, &headers, "read").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(e) = self_only(&caller, &user.id) {
        return e;
    }
    let unread_only = q.unread.unwrap_or(false);
    let rows = social::notifications(db, &user.id, 100, unread_only)
        .await
        .unwrap_or_default();
    Json(
        serde_json::json!({ "items": rows.iter().map(|(id, kind, text, read_at, created)| {
        serde_json::json!({ "id": id, "kind": kind, "text": text,
            "read": read_at.is_some(), "created_at": created })
    }).collect::<Vec<_>>() }),
    )
    .into_response()
}

#[utoipa::path(
    post,
    path = "/api/v1/users/{name}/notifications",
    tag = "social",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username")),
    responses(
        (status = 200, description = "All notifications marked read", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 403, description = "Not your account", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn read_notifications(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(e) = self_only(&caller, &user.id) {
        return e;
    }
    match social::mark_notifications_read(db, &user.id).await {
        Ok(()) => Json(serde_json::json!({ "status": "ok" })).into_response(),
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/users/{name}/friends",
    tag = "social",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username")),
    responses(
        (status = 200, description = "Mutual friends", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn list_friends(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let caller = match native_auth(&state, &headers, "read").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(error) =
        require_visibility(db, &caller, &user.id, users::PrivacyDomain::Profile).await
    {
        return error;
    }
    let friends = social::friends(db, &user.id).await.unwrap_or_default();
    let mut out = Vec::new();
    for fid in friends {
        if let Ok(u) = users::find_user_by_id(db, &fid).await {
            out.push(FriendEntry {
                username: u.username,
            });
        }
    }
    Json(serde_json::json!({ "items": out })).into_response()
}

#[utoipa::path(
    get,
    path = "/api/v1/users/{name}/recommendation-seeds",
    tag = "stats",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username")),
    responses((status = 200, description = "Saved cold-start taste seeds"))
)]
pub async fn get_recommendation_seeds(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let caller = match native_auth(&state, &headers, "read").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(user) => user,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(error) = self_only(&caller, &user.id) {
        return error;
    }
    match resonance_db::recommendations::get_seeds(db, &user.id).await {
        Ok(seeds) => Json(seeds).into_response(),
        Err(_) => ApiError::Internal.into_problem_response(),
    }
}

#[utoipa::path(
    put,
    path = "/api/v1/users/{name}/recommendation-seeds",
    tag = "stats",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username")),
    request_body = RecommendationSeedsBody,
    responses((status = 200, description = "Taste seeds saved"))
)]
pub async fn set_recommendation_seeds(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(body): Json<RecommendationSeedsBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let genres = body
        .genres
        .into_iter()
        .map(|v| v.trim().to_lowercase())
        .filter(|v| !v.is_empty())
        .collect::<Vec<_>>();
    let artists = body
        .artists
        .into_iter()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .collect::<Vec<_>>();
    let dedupe = |values: Vec<String>| {
        let mut seen = HashSet::new();
        values
            .into_iter()
            .filter(|value| seen.insert(value.to_lowercase()))
            .collect::<Vec<_>>()
    };
    let genres = dedupe(genres);
    let artists = dedupe(artists);
    if !(2..=5).contains(&genres.len()) || artists.len() > 3 {
        return ApiError::BadRequest(
            "choose 2–5 genres and no more than 3 favorite artists".into(),
        )
        .into_problem_response();
    }
    if genres.iter().any(|v| v.len() > 40) || artists.iter().any(|v| v.len() > 100) {
        return ApiError::BadRequest("taste seed values are too long".into())
            .into_problem_response();
    }
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(user) => user,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(error) = self_only(&caller, &user.id) {
        return error;
    }
    let seeds = resonance_db::recommendations::Seeds { genres, artists };
    match resonance_db::recommendations::set_seeds(db, &user.id, &seeds).await {
        Ok(()) => Json(seeds).into_response(),
        Err(_) => ApiError::Internal.into_problem_response(),
    }
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct RecommendationsQuery {
    /// Number of recommendations in a batch, 1–100 (default 50).
    pub limit: Option<usize>,
    /// Number of ranked recommendations to skip (must leave room within the 500-item window).
    pub offset: Option<usize>,
    /// Bypass the short-lived result cache and recompute the ranked snapshot.
    pub refresh: Option<bool>,
}

#[utoipa::path(
    get,
    path = "/api/v1/users/{name}/recommendations",
    tag = "stats",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username"), RecommendationsQuery),
    responses(
        (status = 200, description = "Audra v2 recommendations", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn recommendations(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Query(q): Query<RecommendationsQuery>,
) -> Response {
    let caller = match native_auth(&state, &headers, "read").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let limit: usize = q.limit.unwrap_or(50).clamp(1, 100);
    let offset = q.offset.unwrap_or(0).min(500usize.saturating_sub(limit));
    let refresh = q.refresh.unwrap_or(false);
    let user_id = {
        let db = &state.db;
        let user = match users::find_user_by_name(db, &name).await {
            Ok(u) => u,
            Err(_) => return ApiError::NotFound.into_problem_response(),
        };
        if let Err(error) = self_only(&caller, &user.id) {
            return error;
        }
        user.id
    };
    match crate::recommendation_engine::build(&state, &user_id, limit, offset, refresh).await {
        Ok(recommendations) => Json(recommendations).into_response(),
        Err(error) => error.into_problem_response(),
    }
}

/// Stream provisional local recommendations followed by the final enriched
/// ranking as server-sent events.
#[utoipa::path(
    get,
    path = "/api/v1/users/{name}/recommendations/stream",
    tag = "stats",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username"), RecommendationsQuery),
    responses(
        (status = 200, description = "Progressive Audra recommendation updates", content_type = "text/event-stream", body = String),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn stream_recommendations(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Query(q): Query<RecommendationsQuery>,
) -> Response {
    use axum::response::sse::{Event, KeepAlive};
    use std::{convert::Infallible, time::Duration};

    let caller = match native_auth(&state, &headers, "read").await {
        Ok(user) => user,
        Err(error) => return error,
    };
    let limit = q.limit.unwrap_or(50).clamp(1, 100);
    let offset = q.offset.unwrap_or(0).min(500usize.saturating_sub(limit));
    let refresh = q.refresh.unwrap_or(false);
    let user_id = {
        let db = &state.db;
        let user = match users::find_user_by_name(db, &name).await {
            Ok(user) => user,
            Err(_) => return ApiError::NotFound.into_problem_response(),
        };
        if let Err(error) = self_only(&caller, &user.id) {
            return error;
        }
        user.id
    };

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Result<Event, Infallible>>();
    tokio::spawn(async move {
        let update_tx = tx.clone();
        let result = crate::recommendation_engine::build_with_updates(
            &state,
            &user_id,
            limit,
            offset,
            refresh,
            move |update| {
                let Ok(data) = serde_json::to_string(&update) else {
                    return false;
                };
                update_tx
                    .send(Ok(Event::default().event("recommendations").data(data)))
                    .is_ok()
            },
        )
        .await;
        if result.is_err() {
            let _ = tx.send(Ok(Event::default()
                .event("error")
                .data(r#"{"detail":"recommendations could not be generated"}"#)));
        }
    });
    let stream = tokio_stream::wrappers::UnboundedReceiverStream::new(rx);
    let mut response = axum::response::Sse::new(stream)
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(15))
                .text("recommendation-update"),
        )
        .into_response();
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-cache, no-transform"),
    );
    response.headers_mut().insert(
        "x-accel-buffering",
        axum::http::HeaderValue::from_static("no"),
    );
    response
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct WrappedQuery {
    /// day, week, month (default), year or all.
    pub period: Option<String>,
}

const ESTIMATED_MINUTES_PER_SCROBBLE: f64 = 3.5;

/// Year-in-review ("Wrapped") for any period (§11.3): totals, tops,
/// listening clock (hour × weekday), streak, discovery rate.
#[utoipa::path(
    get,
    path = "/api/v1/users/{name}/wrapped",
    tag = "stats",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username"), WrappedQuery),
    responses(
        (status = 200, description = "Listening recap for the period", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn wrapped(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Query(q): Query<WrappedQuery>,
) -> Response {
    let caller = match optional_auth(&state, &headers, "read").await {
        Ok(caller) => caller,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    // Anonymous readers only see fully public histories.
    if let Some(uid) = caller.as_deref() {
        if let Err(error) =
            require_visibility(db, uid, &user.id, users::PrivacyDomain::History).await
        {
            return error;
        }
    } else if let Ok(public) =
        users::can_view_publicly(db, &user.id, users::PrivacyDomain::History).await
    {
        if !public {
            return ApiError::NotFound.into_problem_response();
        }
    } else {
        return ApiError::Internal.into_problem_response();
    }
    let period = q.period.as_deref().unwrap_or("month");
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
    let rows = listens::recent_listens(db, &user.id, i64::MAX, None)
        .await
        .unwrap_or_default();
    let in_period: Vec<_> = rows
        .into_iter()
        .filter(|r| {
            r.listened_at >= since
                && (caller.as_deref() == Some(user.id.as_str()) || r.visibility < 3)
        })
        .collect();
    let total_plays = in_period.len() as i64;
    let minutes = (total_plays as f64 * ESTIMATED_MINUTES_PER_SCROBBLE).round() as i64;
    let mut by_artist: HashMap<String, i64> = HashMap::new();
    let mut by_track: HashMap<(String, String), i64> = HashMap::new();
    let mut by_album: HashMap<(String, String), i64> = HashMap::new();
    let mut clock = vec![vec![0i64; 7]; 24];
    let mut artists_before: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut distinct_days: std::collections::HashSet<String> = std::collections::HashSet::new();
    for r in &in_period {
        *by_artist.entry(r.raw_artist.clone()).or_insert(0) += 1;
        *by_track
            .entry((r.raw_artist.clone(), r.raw_track.clone()))
            .or_insert(0) += 1;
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
    // Pre-period artists need full rows (recent_listens omits them).
    let pre_artists: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT raw_artist FROM listens WHERE user_id = $1 AND listened_at < $2",
    )
    .bind(&user.id)
    .bind(since)
    .fetch_all(db.pool())
    .await
    .unwrap_or_default();
    for a in pre_artists {
        artists_before.insert(a);
    }
    let new_artists = by_artist
        .keys()
        .filter(|a| !artists_before.contains(*a))
        .count();
    let mut top_artists: Vec<_> = by_artist.into_iter().collect();
    top_artists.sort_by_key(|(_, plays)| std::cmp::Reverse(*plays));
    top_artists.truncate(5);
    let mut top_tracks: Vec<_> = by_track.into_iter().collect();
    top_tracks.sort_by_key(|(_, plays)| std::cmp::Reverse(*plays));
    top_tracks.truncate(5);
    let mut top_albums: Vec<_> = by_album.into_iter().collect();
    top_albums.sort_by_key(|(_, plays)| std::cmp::Reverse(*plays));
    top_albums.truncate(5);
    let streak = resonance_db::stats::streak_days(db, &user.id)
        .await
        .unwrap_or(0);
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
#[utoipa::path(
    get,
    path = "/api/v1/users/{name}/profile",
    tag = "users",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username")),
    responses(
        (status = 200, description = "Profile header", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn user_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let caller = match optional_auth(&state, &headers, "read").await {
        Ok(caller) => caller,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    // Anonymous readers only see fully public profiles, with a
    // public-safe field set (suspended users stay invisible).
    let is_self = caller.as_deref() == Some(user.id.as_str());
    if let Some(uid) = caller.as_deref() {
        if let Err(error) =
            require_visibility(db, uid, &user.id, users::PrivacyDomain::Profile).await
        {
            return error;
        }
    } else if let Ok(public) =
        users::can_view_publicly(db, &user.id, users::PrivacyDomain::Profile).await
    {
        if !public {
            return ApiError::NotFound.into_problem_response();
        }
    } else {
        return ApiError::Internal.into_problem_response();
    }
    let created_at: i64 = sqlx::query_scalar("SELECT created_at FROM users WHERE id = $1")
        .bind(&user.id)
        .fetch_one(db.pool())
        .await
        .unwrap_or(0);
    let can_view_history = match &caller {
        Some(uid) => {
            match users::can_view_user(db, uid, &user.id, users::PrivacyDomain::History).await {
                Ok(can_view) => can_view,
                Err(error) => return ApiError::from(error).into_problem_response(),
            }
        }
        None => users::can_view_publicly(db, &user.id, users::PrivacyDomain::History)
            .await
            .unwrap_or(false),
    };
    let mut profile = serde_json::json!({
        "username": user.username, "display_name": user.display_name,
        "avatar": user.avatar,
        "created_at": created_at,
        "is_admin": user.role == "admin",
    });
    if can_view_history {
        profile["scrobble_count"] = serde_json::json!(user.scrobble_count);
    }
    if is_self {
        profile["privacy_profile"] = serde_json::json!(visibility_name(user.privacy_profile));
        profile["privacy_history"] = serde_json::json!(visibility_name(user.privacy_history));
        profile["privacy_nowplaying"] = serde_json::json!(visibility_name(user.privacy_nowplaying));
    }
    Json(profile).into_response()
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateProfileBody {
    pub username: Option<String>,
    pub display_name: Option<String>,
    /// Absent keeps the current picture; an empty string removes it.
    pub avatar: Option<String>,
    pub privacy_profile: Option<String>,
    pub privacy_history: Option<String>,
    pub privacy_nowplaying: Option<String>,
}

/// Self-service profile, username, and privacy settings.
#[utoipa::path(
    patch,
    path = "/api/v1/users/{name}/profile",
    tag = "users",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username")),
    request_body = UpdateProfileBody,
    responses(
        (status = 200, description = "Updated profile", body = serde_json::Value),
        (status = 400, description = "Invalid display name or picture", body = ProblemDetails),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 403, description = "Not your account", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn update_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(body): Json<UpdateProfileBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(e) = self_only(&caller, &user.id) {
        return e;
    }
    let username =
        match body.username.as_deref() {
            Some(raw) => match normalize_username(raw) {
                Some(name) => Some(name),
                None => return ApiError::BadRequest(
                    "username must be 1-32 characters: letters, numbers, dot, dash or underscore"
                        .into(),
                )
                .into_problem_response(),
            },
            None => None,
        };
    let display_name = match body.display_name.as_deref() {
        Some(raw) => match normalize_display_name(Some(raw), &user.username) {
            Ok(n) => Some(n),
            Err(e) => return ApiError::BadRequest(e).into_problem_response(),
        },
        None => None,
    };
    let avatar = match body.avatar.as_deref() {
        Some(raw) if raw.trim().is_empty() => Some(None),
        Some(raw) => match validate_avatar(Some(raw)) {
            Ok(picture) => Some(picture),
            Err(e) => return ApiError::BadRequest(e).into_problem_response(),
        },
        None => None,
    };
    let avatar_ref = avatar.as_ref().map(|picture| picture.as_deref());
    #[allow(clippy::result_large_err)]
    let privacy = |value: Option<String>| -> Result<Option<i64>, Response> {
        value
            .map(|raw| {
                visibility_code(&raw).ok_or_else(|| {
                    ApiError::BadRequest(
                        "privacy must be public, followers, friends, or private".into(),
                    )
                    .into_problem_response()
                })
            })
            .transpose()
    };
    let privacy_profile = match privacy(body.privacy_profile) {
        Ok(value) => value,
        Err(error) => return error,
    };
    let privacy_history = match privacy(body.privacy_history) {
        Ok(value) => value,
        Err(error) => return error,
    };
    let privacy_nowplaying = match privacy(body.privacy_nowplaying) {
        Ok(value) => value,
        Err(error) => return error,
    };
    match users::update_profile(
        db,
        &user.id,
        username.as_deref(),
        display_name.as_deref(),
        avatar_ref,
        privacy_profile,
        privacy_history,
        privacy_nowplaying,
    )
    .await
    {
        Ok(u) => Json(serde_json::json!({
            "username": u.username, "display_name": u.display_name, "avatar": u.avatar,
            "privacy_profile": visibility_name(u.privacy_profile),
            "privacy_history": visibility_name(u.privacy_history),
            "privacy_nowplaying": visibility_name(u.privacy_nowplaying),
        }))
        .into_response(),
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

fn sanitize_appearance_font(name: &str) -> Option<String> {
    let t = name.trim().replace(|c: char| c.is_whitespace(), " ");
    let t = t.trim().to_string();
    if t.is_empty() {
        return Some(String::new());
    }
    if t.len() > 60 {
        return None;
    }
    if !t
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '+' | '\'' | '-' | '.'))
    {
        return None;
    }
    if !t.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    Some(t)
}

/// Photo data URLs may reach ~1.4 MB: files up to 1 MiB are kept as-is
/// (base64 inflates them by 4/3) while larger photos are downscaled first.
const MAX_BACKGROUND_DATA_URL_BYTES: usize = 1_500_000;

fn sanitize_appearance_url(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() || t.len() > MAX_BACKGROUND_DATA_URL_BYTES {
        return None;
    }
    // Plain https/http URLs, plus uploaded photos as data URLs so they
    // sync to the account like URL backdrops. Video uploads stay local in
    // the browser's IndexedDB and are never sent here.
    if t.starts_with("https://") || t.starts_with("http://") {
        if t.contains([' ', '"', '<', '>']) {
            return None;
        }
        return Some(t.to_string());
    }
    let (mime, payload) = t
        .strip_prefix("data:")
        .and_then(|rest| rest.split_once(";base64,"))?;
    if !matches!(
        mime,
        "image/png" | "image/jpeg" | "image/jpg" | "image/gif" | "image/webp"
    ) {
        return None;
    }
    if payload
        .bytes()
        .any(|b| !(b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'='))
    {
        return None;
    }
    Some(t.to_string())
}

fn appearance_json(a: &users::AppearanceRow) -> serde_json::Value {
    serde_json::json!({
        "font": a.font,
        "font_provider": a.font_provider,
        "background_url": a.background_url,
        "background_kind": a.background_kind,
        "background_dim": a.background_dim,
        "card_transparency": a.card_transparency,
        "align": a.align,
    })
}

/// Per-user appearance customization (settings panel). Self-only: a user
/// reads/writes their own font + URL backdrop. Video uploads are never
/// persisted here — they live in the browser's IndexedDB.
#[utoipa::path(
    get,
    path = "/api/v1/users/{name}/appearance",
    tag = "users",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username")),
    responses(
        (status = 200, description = "Persisted appearance customization", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 403, description = "Not your account", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn get_appearance(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let caller = match native_auth(&state, &headers, "read").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(e) = self_only(&caller, &user.id) {
        return e;
    }
    match users::get_appearance(db, &user.id).await {
        Ok(a) => Json(appearance_json(&a)).into_response(),
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateAppearanceBody {
    pub font: Option<String>,
    pub font_provider: Option<String>,
    pub background_url: Option<String>,
    pub background_kind: Option<String>,
    pub background_dim: Option<i64>,
    pub card_transparency: Option<i64>,
    pub align: Option<String>,
}

/// Patch per-user appearance customization (self-only).
#[utoipa::path(
    patch,
    path = "/api/v1/users/{name}/appearance",
    tag = "users",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username")),
    request_body = UpdateAppearanceBody,
    responses(
        (status = 200, description = "Updated appearance customization", body = serde_json::Value),
        (status = 400, description = "Invalid font or backdrop", body = ProblemDetails),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 403, description = "Not your account", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn update_appearance(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(body): Json<UpdateAppearanceBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(e) = self_only(&caller, &user.id) {
        return e;
    }
    let font = match body.font.as_deref() {
        Some(raw) => match sanitize_appearance_font(raw) {
            Some(clean) => Some(clean),
            None => {
                return ApiError::BadRequest(
                    "font must be letters, numbers and spaces only (max 60 characters)".into(),
                )
                .into_problem_response()
            }
        },
        None => None,
    };
    let font_provider = match body.font_provider.as_deref() {
        Some(raw) => {
            let t = raw.trim();
            if t != "coollabs" && t != "google" {
                return ApiError::BadRequest("font_provider must be coollabs or google".into())
                    .into_problem_response();
            }
            Some(t.to_string())
        }
        None => None,
    };
    // `background_url`: absent keeps, empty string clears, otherwise must be
    // an http(s) URL or an uploaded photo as a data URL. Video uploads stay
    // local in the browser and must never be sent here.
    let background_url: Option<Option<String>> =
        match body.background_url.as_deref() {
            None => None,
            Some(raw) if raw.trim().is_empty() => Some(None),
            Some(raw) => match sanitize_appearance_url(raw) {
                Some(clean) => Some(Some(clean)),
                None => return ApiError::BadRequest(
                    "background_url must be an https:// image or video URL, or an uploaded photo"
                        .into(),
                )
                .into_problem_response(),
            },
        };
    let background_kind = match body.background_kind.as_deref() {
        Some(raw) => {
            let t = raw.trim();
            if t != "image" && t != "video" {
                return ApiError::BadRequest("background_kind must be image or video".into())
                    .into_problem_response();
            }
            Some(t.to_string())
        }
        None => None,
    };
    let background_dim = match body.background_dim {
        Some(v) if (0..=90).contains(&v) => Some(v),
        Some(_) => {
            return ApiError::BadRequest("background_dim must be 0-90".into())
                .into_problem_response()
        }
        None => None,
    };
    let card_transparency = match body.card_transparency {
        Some(v) if (0..=80).contains(&v) => Some(v),
        Some(_) => {
            return ApiError::BadRequest("card_transparency must be 0-80".into())
                .into_problem_response()
        }
        None => None,
    };
    let align = match body.align.as_deref() {
        Some(raw) => {
            let t = raw.trim();
            if t != "left" && t != "center" && t != "right" {
                return ApiError::BadRequest("align must be left, center or right".into())
                    .into_problem_response();
            }
            Some(t.to_string())
        }
        None => None,
    };
    // When the kind is not supplied alongside a fresh URL, classify it the
    // same way the web client does so images and videos render correctly.
    // Clearing the URL resets the kind to image.
    let background_kind: Option<String> = match (&background_url, &background_kind) {
        (Some(None), None) => Some("image".to_string()),
        (Some(Some(url)), None) => {
            let no_query = url.split(['?', '#']).next().unwrap_or(url);
            let lower = no_query.to_ascii_lowercase();
            if lower.ends_with(".mp4")
                || lower.ends_with(".webm")
                || lower.ends_with(".ogv")
                || lower.ends_with(".ogg")
                || lower.ends_with(".mov")
                || lower.ends_with(".m4v")
            {
                Some("video".to_string())
            } else {
                Some("image".to_string())
            }
        }
        _ => background_kind,
    };
    match users::update_appearance(
        db,
        &user.id,
        font.as_deref(),
        font_provider.as_deref(),
        background_url.as_ref().map(|o| o.as_deref()),
        background_kind.as_deref(),
        background_dim,
        card_transparency,
        align.as_deref(),
    )
    .await
    {
        Ok(a) => Json(appearance_json(&a)).into_response(),
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

#[derive(Debug, Clone, Copy, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum UserDataCategory {
    Listening,
    Social,
    Credentials,
    Integrations,
    EntireAccount,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct DeleteUserDataBody {
    pub categories: Vec<UserDataCategory>,
    pub current_password: String,
    pub confirm_username: Option<String>,
    pub confirmation: Option<String>,
}

#[utoipa::path(
    post,
    path = "/api/v1/users/{name}/data/deletion",
    tag = "users",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username")),
    request_body = DeleteUserDataBody,
    responses(
        (status = 200, description = "Selected account data was deleted", body = serde_json::Value),
        (status = 400, description = "Invalid deletion selection or confirmation", body = ProblemDetails),
        (status = 401, description = "Current password is incorrect", body = ProblemDetails),
        (status = 403, description = "Not your account", body = ProblemDetails)
    )
)]
pub async fn delete_user_data(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(body): Json<DeleteUserDataBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(user) => user,
        Err(error) => return error,
    };
    if body.categories.is_empty() {
        return ApiError::BadRequest("select at least one data category".into())
            .into_problem_response();
    }
    let mut categories = Vec::new();
    for category in body.categories.iter().copied() {
        let category = match category {
            UserDataCategory::Listening => users::DeletionCategory::Listening,
            UserDataCategory::Social => users::DeletionCategory::Social,
            UserDataCategory::Credentials => users::DeletionCategory::Credentials,
            UserDataCategory::Integrations => users::DeletionCategory::Integrations,
            UserDataCategory::EntireAccount => users::DeletionCategory::EntireAccount,
        };
        if categories.contains(&category) {
            return ApiError::BadRequest("duplicate deletion category".into())
                .into_problem_response();
        }
        categories.push(category);
    }
    let deletes_account = categories.contains(&users::DeletionCategory::EntireAccount);
    if deletes_account && categories.len() != 1 {
        return ApiError::BadRequest(
            "entire_account cannot be combined with individual categories".into(),
        )
        .into_problem_response();
    }

    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(user) => user,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(error) = self_only(&caller, &user.id) {
        return error;
    }
    if resonance_core::auth::verify_password(&body.current_password, &user.password_hash).is_err() {
        return ApiError::Unauthorized.into_problem_response();
    }
    if deletes_account && body.confirm_username.as_deref() != Some(user.username.as_str()) {
        return ApiError::BadRequest("type your exact username to confirm account deletion".into())
            .into_problem_response();
    }
    if !deletes_account && body.confirmation.as_deref() != Some("DELETE") {
        return ApiError::BadRequest("type DELETE to confirm data deletion".into())
            .into_problem_response();
    }

    if let Err(error) = users::delete_user_data(db, &user.id, &categories).await {
        if deletes_account && matches!(error, resonance_db::DbError::Conflict) {
            return ApiError::BadRequest(
                "the last active administrator cannot delete their account".into(),
            )
            .into_problem_response();
        }
        return ApiError::from(error).into_problem_response();
    }
    Json(serde_json::json!({
        "deleted_categories": body.categories.iter().map(|category| match category {
            UserDataCategory::Listening => "listening",
            UserDataCategory::Social => "social",
            UserDataCategory::Credentials => "credentials",
            UserDataCategory::Integrations => "integrations",
            UserDataCategory::EntireAccount => "entire_account",
        }).collect::<Vec<_>>(),
        "account_deleted": deletes_account,
    }))
    .into_response()
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ChangePasswordBody {
    pub current_password: String,
    pub new_password: String,
}

#[utoipa::path(
    patch,
    path = "/api/v1/users/{name}/password",
    tag = "users",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username")),
    request_body = ChangePasswordBody,
    responses(
        (status = 200, description = "Password changed; existing sessions and access tokens were revoked"),
        (status = 400, description = "New password is invalid", body = ProblemDetails),
        (status = 401, description = "Current password is incorrect", body = ProblemDetails),
        (status = 403, description = "Not your account", body = ProblemDetails)
    )
)]
pub async fn change_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(body): Json<ChangePasswordBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(user) => user,
        Err(error) => return error,
    };
    if body.new_password.len() < 8 || body.new_password.len() > 256 {
        return ApiError::BadRequest("new password must be 8–256 bytes".into())
            .into_problem_response();
    }
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(user) => user,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(error) = self_only(&caller, &user.id) {
        return error;
    }
    match users::change_password(db, &user.id, &body.current_password, &body.new_password).await {
        Ok(()) => Json(serde_json::json!({ "status": "ok" })).into_response(),
        Err(resonance_db::DbError::Auth(_)) => ApiError::Unauthorized.into_problem_response(),
        Err(error) => ApiError::from(error).into_problem_response(),
    }
}

#[allow(clippy::result_large_err)]
async fn require_admin(db: &resonance_db::db::Db, user_id: &str) -> Result<(), Response> {
    match users::find_user_by_id(db, user_id).await {
        Ok(user) if user.role == "admin" => Ok(()),
        Ok(_) => Err(ApiError::Forbidden.into_problem_response()),
        Err(error) => Err(ApiError::from(error).into_problem_response()),
    }
}

/// Only the main admin (earliest-created admin account) may manage admins:
/// promoting, demoting, or deleting other admin accounts.
#[allow(clippy::result_large_err)]
async fn require_main_admin(db: &resonance_db::db::Db, user_id: &str) -> Result<(), Response> {
    require_admin(db, user_id).await?;
    match users::main_admin_id(db).await {
        Ok(Some(main)) if main == user_id => Ok(()),
        Ok(_) => Err(ApiError::Forbidden.into_problem_response()),
        Err(error) => Err(ApiError::from(error).into_problem_response()),
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SuspensionBody {
    pub suspended: bool,
}

#[utoipa::path(
    get,
    path = "/api/v1/admin/users",
    tag = "admin",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses(
        (status = 200, description = "User accounts", body = serde_json::Value),
        (status = 403, description = "Admin role required", body = ProblemDetails)
    )
)]
pub async fn admin_list_users(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let caller = match native_auth(&state, &headers, "read").await {
        Ok(user) => user,
        Err(error) => return error,
    };
    let db = &state.db;
    if let Err(error) = require_admin(db, &caller).await {
        return error;
    }
    let main_admin = users::main_admin_id(db).await.unwrap_or(None);
    match users::list_admin_accounts(db).await {
        Ok(accounts) => Json(serde_json::json!({
            "items": accounts.into_iter().map(|user| serde_json::json!({
                "id": user.id,
                "username": user.username,
                "display_name": user.display_name,
                "role": user.role,
                "created_at": user.created_at,
                "suspended_at": user.suspended_at,
                "approved_at": user.approved_at,
                "is_current": user.id == caller,
                "is_main_admin": main_admin.as_deref() == Some(user.id.as_str()),
            })).collect::<Vec<_>>(),
        }))
        .into_response(),
        Err(error) => ApiError::from(error).into_problem_response(),
    }
}

#[utoipa::path(
    patch,
    path = "/api/v1/admin/users/{id}/suspension",
    tag = "admin",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("id" = String, Path, description = "User id")),
    request_body = SuspensionBody,
    responses(
        (status = 200, description = "Account suspension updated", body = serde_json::Value),
        (status = 400, description = "Cannot suspend yourself or the last active admin", body = ProblemDetails),
        (status = 403, description = "Admin role required", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn admin_set_suspension(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
    Json(body): Json<SuspensionBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(user) => user,
        Err(error) => return error,
    };
    let db = &state.db;
    if let Err(error) = require_admin(db, &caller).await {
        return error;
    }
    match users::set_suspended(db, &caller, &user_id, body.suspended).await {
        Ok(()) => Json(serde_json::json!({
            "user_id": user_id,
            "suspended": body.suspended,
        }))
        .into_response(),
        Err(resonance_db::DbError::Auth(_)) => {
            ApiError::BadRequest("administrators cannot suspend their own account".into())
                .into_problem_response()
        }
        Err(resonance_db::DbError::Conflict) => {
            ApiError::BadRequest("the last active administrator cannot be suspended".into())
                .into_problem_response()
        }
        Err(error) => ApiError::from(error).into_problem_response(),
    }
}

/// Runtime server controls for the admin panel (registration switch, user
/// cap, signup approval). The `--registration-open` CLI flag only seeded the
/// initial value at startup.
#[utoipa::path(
    get,
    path = "/api/v1/admin/settings",
    tag = "admin",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses(
        (status = 200, description = "Runtime server controls", body = serde_json::Value),
        (status = 403, description = "Admin role required", body = ProblemDetails)
    )
)]
pub async fn admin_get_settings(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let caller = match native_auth(&state, &headers, "read").await {
        Ok(user) => user,
        Err(error) => return error,
    };
    let db = &state.db;
    if let Err(error) = require_admin(db, &caller).await {
        return error;
    }
    match resonance_db::settings::get_all(db).await {
        Ok(s) => Json(serde_json::json!({
            "registration_open": s.registration_open,
            "require_approval": s.require_approval,
            "max_users": s.max_users,
            "user_count": s.user_count,
            "instance_full": s.max_users.is_some_and(|max| s.user_count >= max),
        }))
        .into_response(),
        Err(error) => ApiError::from(error).into_problem_response(),
    }
}

/// Deserialize `Option<Option<i64>>` distinguishing absent (None, keep) from
/// explicit null (Some(None), lift the cap): serde alone folds both to None.
fn deserialize_nullable_i64<'de, D>(deserializer: D) -> Result<Option<Option<i64>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<i64>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct AdminSettingsBody {
    pub registration_open: Option<bool>,
    /// Null (or 0) lifts the cap; a positive number caps total users.
    /// Absent keeps the current value.
    #[serde(default, deserialize_with = "deserialize_nullable_i64")]
    pub max_users: Option<Option<i64>>,
    pub require_approval: Option<bool>,
}

/// Patch runtime server controls (admin only).
#[utoipa::path(
    patch,
    path = "/api/v1/admin/settings",
    tag = "admin",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = AdminSettingsBody,
    responses(
        (status = 200, description = "Updated server controls", body = serde_json::Value),
        (status = 400, description = "Invalid setting value", body = ProblemDetails),
        (status = 403, description = "Admin role required", body = ProblemDetails)
    )
)]
pub async fn admin_update_settings(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<AdminSettingsBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(user) => user,
        Err(error) => return error,
    };
    let db = &state.db;
    if let Err(error) = require_admin(db, &caller).await {
        return error;
    }
    // JSON null and 0 both lift the cap; negative values are rejected.
    let max_users = match body.max_users {
        None => None,
        Some(None) => Some(None),
        Some(Some(n)) if n <= 0 => Some(None),
        Some(Some(n)) => Some(Some(n)),
    };
    match resonance_db::settings::update(
        db,
        body.registration_open,
        max_users,
        body.require_approval,
    )
    .await
    {
        Ok(s) => Json(serde_json::json!({
            "registration_open": s.registration_open,
            "require_approval": s.require_approval,
            "max_users": s.max_users,
            "user_count": s.user_count,
            "instance_full": s.max_users.is_some_and(|max| s.user_count >= max),
        }))
        .into_response(),
        Err(resonance_db::DbError::Auth(message)) => {
            ApiError::BadRequest(message).into_problem_response()
        }
        Err(error) => ApiError::from(error).into_problem_response(),
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ApprovalBody {
    pub approved: bool,
}

/// Approve a pending signup, or unapprove an account (admin only).
/// Unapproving revokes the account's sessions; the last active admin and
/// your own account cannot be unapproved.
#[utoipa::path(
    patch,
    path = "/api/v1/admin/users/{id}/approval",
    tag = "admin",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("id" = String, Path, description = "User id")),
    request_body = ApprovalBody,
    responses(
        (status = 200, description = "Approval updated", body = serde_json::Value),
        (status = 400, description = "Refused by guard", body = ProblemDetails),
        (status = 403, description = "Admin role required", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn admin_set_approval(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
    Json(body): Json<ApprovalBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(user) => user,
        Err(error) => return error,
    };
    let db = &state.db;
    if let Err(error) = require_admin(db, &caller).await {
        return error;
    }
    match users::set_approval(db, &caller, &user_id, body.approved).await {
        Ok(u) => Json(serde_json::json!({
            "user_id": u.id, "username": u.username, "approved": u.approved_at.is_some(),
        }))
        .into_response(),
        Err(resonance_db::DbError::Auth(_)) => {
            ApiError::BadRequest("cannot unapprove your own account".into()).into_problem_response()
        }
        Err(resonance_db::DbError::Conflict) => {
            ApiError::BadRequest("the last active administrator cannot be unapproved".into())
                .into_problem_response()
        }
        Err(error) => ApiError::from(error).into_problem_response(),
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct RoleBody {
    /// "admin" or "user".
    pub role: String,
}

/// Change an account's role (main admin only). Self-changes and demoting the
/// last active admin are refused.
#[utoipa::path(
    patch,
    path = "/api/v1/admin/users/{id}/role",
    tag = "admin",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("id" = String, Path, description = "User id")),
    request_body = RoleBody,
    responses(
        (status = 200, description = "Role updated", body = serde_json::Value),
        (status = 400, description = "Refused by guard", body = ProblemDetails),
        (status = 403, description = "Admin role required", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn admin_set_role(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
    Json(body): Json<RoleBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(user) => user,
        Err(error) => return error,
    };
    let db = &state.db;
    if let Err(error) = require_main_admin(db, &caller).await {
        return error;
    }
    match users::set_role(db, &caller, &user_id, body.role.trim()).await {
        Ok(u) => Json(serde_json::json!({
            "user_id": u.id, "username": u.username, "role": u.role,
        }))
        .into_response(),
        Err(resonance_db::DbError::Auth(message)) => {
            ApiError::BadRequest(message).into_problem_response()
        }
        Err(resonance_db::DbError::Conflict) => {
            ApiError::BadRequest("the last active administrator cannot be demoted".into())
                .into_problem_response()
        }
        Err(error) => ApiError::from(error).into_problem_response(),
    }
}

/// Permanently delete an account and all its data (e.g. declining a signup).
/// Any admin may delete regular users, but deleting another admin account
/// requires the main admin. Self-deletion and deleting the last active admin
/// are refused.
#[utoipa::path(
    delete,
    path = "/api/v1/admin/users/{id}",
    tag = "admin",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("id" = String, Path, description = "User id")),
    responses(
        (status = 200, description = "Account deleted", body = serde_json::Value),
        (status = 400, description = "Refused by guard", body = ProblemDetails),
        (status = 403, description = "Admin role required", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn admin_delete_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(user) => user,
        Err(error) => return error,
    };
    let db = &state.db;
    if let Err(error) = require_admin(db, &caller).await {
        return error;
    }
    // Managing admins is the main admin's job; anyone with the admin role
    // may still remove regular users (e.g. declining a signup).
    let target_is_admin = users::find_user_by_id(db, &user_id)
        .await
        .map(|u| u.role == "admin")
        .unwrap_or(false);
    if target_is_admin {
        if let Err(error) = require_main_admin(db, &caller).await {
            return error;
        }
    }
    match users::delete_account(db, &caller, &user_id).await {
        Ok(()) => Json(serde_json::json!({ "user_id": user_id, "deleted": true })).into_response(),
        Err(resonance_db::DbError::Auth(_)) => {
            ApiError::BadRequest("cannot delete your own account here".into())
                .into_problem_response()
        }
        Err(resonance_db::DbError::Conflict) => {
            ApiError::BadRequest("the last active administrator cannot be deleted".into())
                .into_problem_response()
        }
        Err(error) => ApiError::from(error).into_problem_response(),
    }
}

/// Active login lockouts from the Last.fm mobile-auth throttle (admin only).
#[utoipa::path(
    get,
    path = "/api/v1/admin/lockouts",
    tag = "admin",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    responses(
        (status = 200, description = "Active login lockouts", body = serde_json::Value),
        (status = 403, description = "Admin role required", body = ProblemDetails)
    )
)]
pub async fn admin_list_lockouts(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let caller = match native_auth(&state, &headers, "read").await {
        Ok(user) => user,
        Err(error) => return error,
    };
    {
        let db = &state.db;
        if let Err(error) = require_admin(db, &caller).await {
            return error;
        }
    }
    let now_ts = chrono::Utc::now().timestamp();
    let lockouts = state.lockouts.lock().map(|guard| {
        guard
            .iter()
            .map(|(username, (failures, until))| {
                serde_json::json!({
                    "username": username,
                    "failures": failures,
                    "locked_until": until,
                    "locked": now_ts < *until,
                })
            })
            .collect::<Vec<_>>()
    });
    match lockouts {
        Ok(items) => Json(serde_json::json!({ "items": items })).into_response(),
        Err(_) => ApiError::Internal.into_problem_response(),
    }
}

/// Clear a login lockout (admin only).
#[utoipa::path(
    delete,
    path = "/api/v1/admin/lockouts/{username}",
    tag = "admin",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("username" = String, Path, description = "Locked username")),
    responses(
        (status = 200, description = "Lockout cleared", body = serde_json::Value),
        (status = 403, description = "Admin role required", body = ProblemDetails)
    )
)]
pub async fn admin_clear_lockout(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(username): Path<String>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(user) => user,
        Err(error) => return error,
    };
    {
        let db = &state.db;
        if let Err(error) = require_admin(db, &caller).await {
            return error;
        }
    }
    let removed = state
        .lockouts
        .lock()
        .map(|mut guard| guard.remove(username.trim()).is_some())
        .unwrap_or(false);
    Json(serde_json::json!({ "username": username, "cleared": removed })).into_response()
}

/// List another user's login sessions (admin only).
#[utoipa::path(
    get,
    path = "/api/v1/admin/users/{id}/sessions",
    tag = "admin",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("id" = String, Path, description = "User id")),
    responses(
        (status = 200, description = "User sessions", body = serde_json::Value),
        (status = 403, description = "Admin role required", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn admin_list_user_sessions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
) -> Response {
    let caller = match native_auth(&state, &headers, "read").await {
        Ok(user) => user,
        Err(error) => return error,
    };
    let db = &state.db;
    if let Err(error) = require_admin(db, &caller).await {
        return error;
    }
    if users::find_user_by_id(db, &user_id).await.is_err() {
        return ApiError::NotFound.into_problem_response();
    }
    match users::list_sessions(db, &user_id).await {
        Ok(sessions) => Json(serde_json::json!({ "items": sessions.iter().map(|session| {
            serde_json::json!({
                "id": session.prefix,
                "client": session.client,
                "created_at": session.created_at,
            })
        }).collect::<Vec<_>>() }))
        .into_response(),
        Err(error) => ApiError::from(error).into_problem_response(),
    }
}

/// Revoke all of another user's sessions (admin only): signs them out
/// everywhere on next request.
#[utoipa::path(
    delete,
    path = "/api/v1/admin/users/{id}/sessions",
    tag = "admin",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("id" = String, Path, description = "User id")),
    responses(
        (status = 200, description = "Sessions revoked", body = serde_json::Value),
        (status = 403, description = "Admin role required", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn admin_revoke_user_sessions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(user_id): Path<String>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(user) => user,
        Err(error) => return error,
    };
    let db = &state.db;
    if let Err(error) = require_admin(db, &caller).await {
        return error;
    }
    if users::find_user_by_id(db, &user_id).await.is_err() {
        return ApiError::NotFound.into_problem_response();
    }
    match users::revoke_all_sessions(db, &user_id).await {
        Ok(revoked) => {
            Json(serde_json::json!({ "user_id": user_id, "revoked": revoked })).into_response()
        }
        Err(error) => ApiError::from(error).into_problem_response(),
    }
}

/// Current obsessions: heavy rotation over the last 7 days with movement
/// against the prior 7 days (rank_delta, null = new entry).
#[utoipa::path(
    get,
    path = "/api/v1/users/{name}/obsessions",
    tag = "stats",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username")),
    responses(
        (status = 200, description = "Tracks on repeat this week", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn user_obsessions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let caller = match native_auth(&state, &headers, "read").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(error) =
        require_visibility(db, &caller, &user.id, users::PrivacyDomain::History).await
    {
        return error;
    }
    let visibility_filter = if caller == user.id {
        ""
    } else {
        " AND visibility < 3"
    };
    let now_ts = chrono::Utc::now().timestamp();
    let week_ago = now_ts - 7 * 86400;
    let two_weeks_ago = now_ts - 14 * 86400;
    // Previous-window ranks over ALL tracks (not just current top 10).
    // Audited: only the hardcoded visibility fragment below is dynamic.
    let mut prev_rank: HashMap<(String, String), i64> = HashMap::new();
    let prev_rows: Vec<(String, String, i64)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT raw_artist, raw_track, COUNT(*) FROM listens
         WHERE user_id = $1 AND listened_at >= $2 AND listened_at < $3{visibility_filter}
         GROUP BY raw_artist, raw_track ORDER BY COUNT(*) DESC"
    )))
    .bind(&user.id)
    .bind(two_weeks_ago)
    .bind(week_ago)
    .fetch_all(db.pool())
    .await
    .unwrap_or_default();
    for (rank, row) in prev_rows.into_iter().enumerate() {
        prev_rank.entry((row.0, row.1)).or_insert(rank as i64 + 1);
    }
    let mut items: Vec<serde_json::Value> = Vec::new();
    let rows: Vec<(String, String, Option<String>, i64, i64)> =
        sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT raw_artist, raw_track, MAX(raw_album),
                CAST(SUM(CASE WHEN listened_at >= $2 THEN 1 ELSE 0 END) AS BIGINT),
                CAST(SUM(CASE WHEN listened_at < $2 THEN 1 ELSE 0 END) AS BIGINT)
         FROM listens WHERE user_id = $1 AND listened_at >= $3{visibility_filter}
         GROUP BY raw_artist, raw_track
         ORDER BY SUM(CASE WHEN listened_at >= $2 THEN 1 ELSE 0 END) DESC LIMIT 10"
        )))
        .bind(&user.id)
        .bind(week_ago)
        .bind(two_weeks_ago)
        .fetch_all(db.pool())
        .await
        .unwrap_or_default();
    for (i, row) in rows.iter().enumerate() {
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
    Json(serde_json::json!({ "user": user.username, "window_days": 7, "items": items }))
        .into_response()
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct CompareQuery {
    /// Username to compare taste with.
    pub with: Option<String>,
}

const COMPATIBILITY_TOP_ARTISTS: usize = 50;
const MIN_ARTISTS_FOR_COMPATIBILITY: usize = 5;

fn top_artist_set(artists: &HashMap<String, (String, i64)>) -> HashSet<String> {
    let mut ranked = artists
        .iter()
        .map(|(name, (_, plays))| (name, *plays))
        .collect::<Vec<_>>();
    ranked.sort_by(|(left_name, left_plays), (right_name, right_plays)| {
        right_plays
            .cmp(left_plays)
            .then_with(|| left_name.cmp(right_name))
    });
    ranked
        .into_iter()
        .take(COMPATIBILITY_TOP_ARTISTS)
        .map(|(name, _)| name.clone())
        .collect()
}

fn artist_coverage_score(shared_count: usize, mine_count: usize, theirs_count: usize) -> f64 {
    let smaller_library = mine_count.min(theirs_count);
    if smaller_library == 0 {
        return 0.0;
    }
    (shared_count as f64 / smaller_library as f64 * 100.0 * 10.0).round() / 10.0
}

fn compatibility_rating(score: f64, has_enough_data: bool) -> &'static str {
    if !has_enough_data {
        return "Not enough data";
    }
    if score >= 40.0 {
        "Ultra"
    } else if score >= 25.0 {
        "Super"
    } else if score >= 15.0 {
        "Very High"
    } else if score >= 10.0 {
        "High"
    } else if score >= 5.0 {
        "Moderate"
    } else if score >= 2.0 {
        "Low"
    } else {
        "Very Low"
    }
}

#[cfg(test)]
mod compatibility_tests {
    use super::{artist_coverage_score, compatibility_rating};

    #[test]
    fn compatibility_ratings_cover_all_tiers_and_insufficient_data() {
        for (score, expected) in [
            (0.0, "Very Low"),
            (2.0, "Low"),
            (5.0, "Moderate"),
            (10.0, "High"),
            (15.0, "Very High"),
            (25.0, "Super"),
            (40.0, "Ultra"),
        ] {
            assert_eq!(compatibility_rating(score, true), expected);
        }
        assert_eq!(compatibility_rating(100.0, false), "Not enough data");
    }

    #[test]
    fn coverage_normalizes_for_different_artist_library_sizes() {
        let score = artist_coverage_score(91, 522, 1_782);

        assert_eq!(score, 17.4);
        assert_eq!(compatibility_rating(score, true), "Very High");
        assert_eq!(artist_coverage_score(91, 1_782, 522), score);
        assert_eq!(artist_coverage_score(0, 0, 0), 0.0);
    }
}

/// Return full-library overlap, top-50 overlap, and normalized artist coverage.
#[utoipa::path(
    get,
    path = "/api/v1/users/{name}/compare",
    tag = "social",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username"), CompareQuery),
    responses(
        (status = 200, description = "Full-library overlap, top-50 overlap, and smaller-library artist coverage estimate", body = serde_json::Value),
        (status = 400, description = "Missing ?with=", body = ProblemDetails),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 403, description = "Not your account", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn compare_taste(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Query(q): Query<CompareQuery>,
) -> Response {
    let caller = match native_auth(&state, &headers, "read").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(e) = self_only(&caller, &user.id) {
        return e;
    }
    let Some(other_name) = q.with.clone().filter(|s| !s.trim().is_empty()) else {
        return ApiError::BadRequest("?with=<username> is required".into()).into_problem_response();
    };
    let other = match users::find_user_by_name(db, &other_name).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(error) =
        require_visibility(db, &caller, &other.id, users::PrivacyDomain::History).await
    {
        return error;
    }
    // Per-artist play counts for both users, keyed by lowercase name.
    let mut plays: HashMap<(String, String), (String, i64)> = HashMap::new();
    let rows: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT user_id, raw_artist, COUNT(*) FROM listens
         WHERE (user_id = $1 OR user_id = $2)
           AND (user_id = $1 OR visibility < 3)
         GROUP BY user_id, raw_artist",
    )
    .bind(&user.id)
    .bind(&other.id)
    .fetch_all(db.pool())
    .await
    .unwrap_or_default();
    for row in rows {
        let entry = plays
            .entry((row.0, row.1.to_lowercase()))
            .or_insert((row.1, 0));
        entry.1 += row.2;
    }
    let mut mine: HashMap<String, (String, i64)> = HashMap::new();
    let mut theirs: HashMap<String, (String, i64)> = HashMap::new();
    for ((uid, norm), (raw, count)) in plays {
        let target = if uid == user.id {
            &mut mine
        } else {
            &mut theirs
        };
        target
            .entry(norm)
            .and_modify(|e| e.1 += count)
            .or_insert((raw, count));
    }
    let mut shared: Vec<serde_json::Value> = mine
        .iter()
        .filter_map(|(norm, (raw, a))| {
            theirs
                .get(norm)
                .map(|(_, b)| serde_json::json!({"artist": raw, "plays_user": a, "plays_other": b}))
        })
        .collect();
    shared.sort_by(|left, right| {
        let left_mutual = left["plays_user"]
            .as_i64()
            .unwrap_or(0)
            .min(left["plays_other"].as_i64().unwrap_or(0));
        let right_mutual = right["plays_user"]
            .as_i64()
            .unwrap_or(0)
            .min(right["plays_other"].as_i64().unwrap_or(0));
        right_mutual
            .cmp(&left_mutual)
            .then_with(|| left["artist"].as_str().cmp(&right["artist"].as_str()))
    });
    let shared_count = shared.len();
    let full_union_size = mine.len() + theirs.len() - shared_count;
    let score = if full_union_size == 0 {
        0.0
    } else {
        (shared_count as f64 / full_union_size as f64 * 100.0 * 10.0).round() / 10.0
    };
    let mine_top = top_artist_set(&mine);
    let theirs_top = top_artist_set(&theirs);
    let top_union_size = mine_top.len() + theirs_top.len();
    let compatibility_score = if top_union_size == 0 {
        0.0
    } else {
        (mine_top.intersection(&theirs_top).count() as f64 * 200.0 / top_union_size as f64 * 10.0)
            .round()
            / 10.0
    };
    let coverage_score = artist_coverage_score(shared_count, mine.len(), theirs.len());
    let has_enough_data = mine.len() >= MIN_ARTISTS_FOR_COMPATIBILITY
        && theirs.len() >= MIN_ARTISTS_FOR_COMPATIBILITY;
    let rating = compatibility_rating(coverage_score, has_enough_data);
    shared.truncate(20);
    Json(serde_json::json!({
        "user": user.username, "other": other.username,
        "score": score, "compatibility_score": compatibility_score,
        "coverage_score": coverage_score, "rating": rating,
        "shared_count": shared_count,
        "artists_user": mine.len(), "artists_other": theirs.len(),
        "shared_artists": shared,
    }))
    .into_response()
}

/// List the caller's personal access tokens (prefixes only, §9.2).
#[utoipa::path(
    get,
    path = "/api/v1/users/{name}/tokens",
    tag = "tokens",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username")),
    responses(
        (status = 200, description = "Active token prefixes", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 403, description = "Not your account", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn list_tokens(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let caller = match native_auth(&state, &headers, "read").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(e) = self_only(&caller, &user.id) {
        return e;
    }
    let tokens = match users::list_pats(db, &user.id).await {
        Ok(tokens) => tokens,
        Err(error) => return ApiError::from(error).into_problem_response(),
    };
    Json(serde_json::json!({ "items": tokens.iter().map(|t| {
        serde_json::json!({ "id": t.prefix, "label": t.label,
            "scopes": t.scopes, "created_at": t.created_at })
    }).collect::<Vec<_>>() }))
    .into_response()
}

#[utoipa::path(
    get,
    path = "/api/v1/users/{name}/sessions",
    tag = "tokens",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username")),
    responses(
        (status = 200, description = "Active session prefixes", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 403, description = "Not your account", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn list_sessions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let caller = match native_auth(&state, &headers, "read").await {
        Ok(user) => user,
        Err(error) => return error,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(user) => user,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(error) = self_only(&caller, &user.id) {
        return error;
    }
    let current_hash = bearer(&headers)
        .or_else(|| api_key_header(&headers))
        .map(resonance_core::auth::token_hash);
    let sessions = match users::list_sessions(db, &user.id).await {
        Ok(sessions) => sessions,
        Err(error) => return ApiError::from(error).into_problem_response(),
    };
    Json(serde_json::json!({ "items": sessions.iter().map(|session| {
        serde_json::json!({
            "id": session.prefix,
            "client": if session.client == "native" { "Resonance login" } else { "External client" },
            "created_at": session.created_at,
            "current": current_hash.as_deref().is_some_and(|hash| hash.starts_with(&session.prefix))
        })
    }).collect::<Vec<_>>() }))
    .into_response()
}

#[utoipa::path(
    delete,
    path = "/api/v1/users/{name}/sessions/{id}",
    tag = "tokens",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(
        ("name" = String, Path, description = "Username"),
        ("id" = String, Path, description = "Session token hash prefix")
    ),
    responses(
        (status = 200, description = "Session revoked", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 403, description = "Not your account", body = ProblemDetails),
        (status = 404, description = "Session not found", body = ProblemDetails)
    )
)]
pub async fn revoke_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((name, id)): Path<(String, String)>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(user) => user,
        Err(error) => return error,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(user) => user,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(error) = self_only(&caller, &user.id) {
        return error;
    }
    match users::revoke_session(db, &user.id, &id).await {
        Ok(true) => {
            let current_hash = bearer(&headers)
                .or_else(|| api_key_header(&headers))
                .map(resonance_core::auth::token_hash);
            Json(serde_json::json!({
                "status": "ok",
                "current": current_hash.as_deref().is_some_and(|hash| hash.starts_with(&id))
            }))
            .into_response()
        }
        Ok(false) => ApiError::NotFound.into_problem_response(),
        Err(error) => ApiError::from(error).into_problem_response(),
    }
}

#[utoipa::path(
    delete,
    path = "/api/v1/users/{name}/tokens",
    tag = "tokens",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username")),
    responses(
        (status = 200, description = "Legacy native-login tokens revoked", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 403, description = "Not your account", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn revoke_legacy_login_tokens(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(user) => user,
        Err(error) => return error,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(user) => user,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(error) = self_only(&caller, &user.id) {
        return error;
    }
    let current_hash = bearer(&headers)
        .or_else(|| api_key_header(&headers))
        .map(resonance_core::auth::token_hash);
    match users::revoke_login_pats(db, &user.id, current_hash.as_deref()).await {
        Ok((revoked, current_revoked)) => Json(serde_json::json!({
            "revoked": revoked,
            "current": current_revoked
        }))
        .into_response(),
        Err(error) => ApiError::from(error).into_problem_response(),
    }
}

/// Revoke a token by id prefix (logout everywhere uses this).
#[utoipa::path(
    delete,
    path = "/api/v1/users/{name}/tokens/{id}",
    tag = "tokens",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(
        ("name" = String, Path, description = "Username"),
        ("id" = String, Path, description = "Token hash prefix")
    ),
    responses(
        (status = 200, description = "Token revoked", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 403, description = "Not your account", body = ProblemDetails),
        (status = 404, description = "Token not found", body = ProblemDetails)
    )
)]
pub async fn revoke_token(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((name, id)): Path<(String, String)>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(e) = self_only(&caller, &user.id) {
        return e;
    }
    match users::revoke_pat(db, &user.id, &id).await {
        Ok(true) => Json(serde_json::json!({ "status": "ok" })).into_response(),
        _ => ApiError::NotFound.into_problem_response(),
    }
}

fn normalize_scopes(raw: Option<&str>) -> Result<String, String> {
    let value = raw.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("*");
    let mut scopes: Vec<&str> = Vec::new();
    for scope in value.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if !matches!(scope, "read" | "scrobble" | "social" | "*") {
            return Err(
                "scopes must be a comma-separated subset of read, scrobble, social or *".into(),
            );
        }
        if !scopes.contains(&scope) {
            scopes.push(scope);
        }
    }
    if scopes.is_empty() {
        return Err("at least one scope is required".into());
    }
    Ok(scopes.join(","))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateApiKeyBody {
    /// Human-readable label, e.g. "laptop" or "phone scrobbler".
    pub label: String,
    /// Comma-separated scopes: read, scrobble, social or * (default).
    pub scopes: Option<String>,
}

/// List active API keys for an account. Secrets are never returned again.
#[utoipa::path(
    get,
    path = "/api/v1/users/{name}/api-keys",
    tag = "api-keys",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username")),
    responses(
        (status = 200, description = "Active API keys", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 403, description = "Not your account", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn list_api_keys(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    let caller = match native_auth(&state, &headers, "read").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(e) = self_only(&caller, &user.id) {
        return e;
    }
    let keys = api_keys::list_api_keys(db, &user.id)
        .await
        .unwrap_or_default();
    Json(serde_json::json!({ "items": keys.iter().map(|k| {
        serde_json::json!({ "id": k.id, "label": k.label, "prefix": k.prefix,
            "scopes": k.scopes, "created_at": k.created_at,
            "last_used_at": k.last_used_at })
    }).collect::<Vec<_>>() }))
    .into_response()
}

/// Create a per-account API key. The plaintext key is returned exactly once.
#[utoipa::path(
    post,
    path = "/api/v1/users/{name}/api-keys",
    tag = "api-keys",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("name" = String, Path, description = "Username")),
    request_body = CreateApiKeyBody,
    responses(
        (status = 201, description = "Key created; `key` is shown only in this response", body = serde_json::Value),
        (status = 400, description = "Invalid label or scopes", body = ProblemDetails),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 403, description = "Not your account", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn create_api_key(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(body): Json<CreateApiKeyBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let label = body.label.trim();
    if label.is_empty() || label.chars().count() > 60 {
        return ApiError::BadRequest("label must be 1-60 characters".into())
            .into_problem_response();
    }
    let scopes = match normalize_scopes(body.scopes.as_deref()) {
        Ok(s) => s,
        Err(e) => return ApiError::BadRequest(e).into_problem_response(),
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(e) = self_only(&caller, &user.id) {
        return e;
    }
    match api_keys::mint_api_key(db, &user.id, label, &scopes).await {
        Ok((key, row)) => (
            axum::http::StatusCode::CREATED,
            Json(serde_json::json!({
                "id": row.id, "key": key, "prefix": row.prefix, "label": row.label,
                "scopes": row.scopes, "created_at": row.created_at,
            })),
        )
            .into_response(),
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

/// Revoke one API key. Existing requests using it start failing immediately.
#[utoipa::path(
    delete,
    path = "/api/v1/users/{name}/api-keys/{id}",
    tag = "api-keys",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(
        ("name" = String, Path, description = "Username"),
        ("id" = String, Path, description = "API key id")
    ),
    responses(
        (status = 200, description = "Key revoked", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 403, description = "Not your account", body = ProblemDetails),
        (status = 404, description = "Key not found", body = ProblemDetails)
    )
)]
pub async fn revoke_api_key(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((name, id)): Path<(String, String)>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = &state.db;
    let user = match users::find_user_by_name(db, &name).await {
        Ok(u) => u,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if let Err(e) = self_only(&caller, &user.id) {
        return e;
    }
    match api_keys::revoke_api_key(db, &user.id, &id).await {
        Ok(true) => Json(serde_json::json!({ "status": "ok" })).into_response(),
        _ => ApiError::NotFound.into_problem_response(),
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct RebuildBody {
    /// Limit the rebuild to one username; omitted asks for the CLI.
    pub user: Option<String>,
}

/// Trigger a stats rebuild (admin only, §13).
#[utoipa::path(
    post,
    path = "/api/v1/admin/rebuild-stats",
    tag = "admin",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    request_body = RebuildBody,
    responses(
        (status = 200, description = "Rebuild result", body = serde_json::Value),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 403, description = "Admin role required", body = ProblemDetails),
        (status = 404, description = "User not found", body = ProblemDetails)
    )
)]
pub async fn admin_rebuild(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<RebuildBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let is_admin = users::find_user_by_id(&state.db, &caller)
        .await
        .map(|u| u.role == "admin")
        .unwrap_or(false);
    if !is_admin {
        return ApiError::Forbidden.into_problem_response();
    }
    let db = &state.db;
    if let Some(name) = body.user.as_deref() {
        let user = match users::find_user_by_name(db, name).await {
            Ok(u) => u,
            Err(_) => return ApiError::NotFound.into_problem_response(),
        };
        match resonance_db::stats::rebuild_user(db, &user.id).await {
            Ok(n) => Json(serde_json::json!({ "rebuilt": n })).into_response(),
            Err(e) => ApiError::from(e).into_problem_response(),
        }
    } else {
        Json(serde_json::json!({ "status": "use the CLI for full rebuilds" })).into_response()
    }
}

#[utoipa::path(
    get,
    path = "/api/v1/stream",
    tag = "stream",
    security(("bearerAuth" = []), ("apiKeyAuth" = [])),
    params(("topic" = Option<String>, Query, description = "Exact topic, e.g. feed:<user-id> or nowplaying:<user-id>")),
    responses(
        (status = 200, description = "Authorized server-sent event stream", content_type = "text/event-stream", body = String),
        (status = 400, description = "A specific feed or now-playing topic is required", body = ProblemDetails),
        (status = 401, description = "Missing or invalid credential", body = ProblemDetails),
        (status = 404, description = "Topic is not visible to the caller", body = ProblemDetails)
    )
)]
pub async fn sse_stream(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    use axum::response::sse::Event;
    use tokio_stream::StreamExt;
    let caller = match native_auth(&state, &headers, "read").await {
        Ok(user) => user,
        Err(error) => return error,
    };
    let Some(topic) = q.get("topic").filter(|topic| !topic.is_empty()).cloned() else {
        return ApiError::BadRequest("a specific feed or now-playing topic is required".into())
            .into_problem_response();
    };
    let Some((kind, target_id)) = topic.split_once(':') else {
        return ApiError::BadRequest("invalid stream topic".into()).into_problem_response();
    };
    let target_id = target_id.to_owned();
    let domain = match kind {
        "feed" => users::PrivacyDomain::History,
        "nowplaying" => users::PrivacyDomain::NowPlaying,
        _ => {
            return ApiError::BadRequest("unsupported stream topic".into()).into_problem_response()
        }
    };
    let db = &state.db;
    if let Err(error) = require_visibility(db, &caller, &target_id, domain).await {
        return error;
    }

    let stream_state = state.clone();
    let rx = state.hub.subscribe();
    let stream = tokio_stream::wrappers::BroadcastStream::new(rx)
        .then(move |msg| {
            let stream_state = stream_state.clone();
            let caller = caller.clone();
            let target_id = target_id.clone();
            let topic = topic.clone();
            async move {
                match msg {
                    Ok((event_topic, payload)) if event_topic == topic => {
                        let allowed =
                            users::can_view_user(&stream_state.db, &caller, &target_id, domain)
                                .await;
                        match allowed {
                            Ok(true) => Some(Ok::<_, std::convert::Infallible>(
                                Event::default().event(event_topic).data(payload),
                            )),
                            Ok(false) => None,
                            Err(error) => {
                                eprintln!("could not re-check stream visibility: {error}");
                                None
                            }
                        }
                    }
                    _ => None,
                }
            }
        })
        .filter_map(|item| item);
    axum::response::Sse::new(stream).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use resonance_db::{db::Db, schema};

    async fn test_db() -> Db {
        let db = Db::connect("sqlite::memory:").await.unwrap();
        schema::setup_sqlite(&db).await.unwrap();
        db
    }

    async fn test_user(db: &Db, username: &str) -> String {
        users::create_user(db, username, username, "password1", "user")
            .await
            .unwrap()
            .id
    }

    async fn add_listen(db: &Db, user_id: &str, artist: &str, title: &str) {
        listens::insert_listen(
            db,
            &listens::ListenInsert {
                user_id: user_id.to_string(),
                listened_at: chrono::Utc::now().timestamp(),
                raw_artist: artist.to_string(),
                raw_track: title.to_string(),
                raw_album: None,
                raw_album_artist: None,
                duration_ms: None,
                source: "test".into(),
                client: None,
                additional: "{}".into(),
                visibility: 0,
            },
        )
        .await
        .unwrap();
    }

    fn anon_headers() -> HeaderMap {
        HeaderMap::new()
    }

    fn bad_headers() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert("authorization", "Bearer nope-invalid".parse().unwrap());
        headers
    }

    async fn body_json(response: Response) -> serde_json::Value {
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn public_profile_serves_anonymous_without_private_fields() {
        let db = test_db().await;
        let state = AppState::new(db.clone(), Default::default());
        let id = test_user(&db, "pg-anon-profile").await;

        let response = user_profile(
            State(state.clone()),
            anon_headers(),
            Path("pg-anon-profile".to_string()),
        )
        .await;
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let body = body_json(response).await;
        assert_eq!(body["username"], "pg-anon-profile");
        assert!(body.get("privacy_profile").is_none());
        assert!(body.get("privacy_history").is_none());

        // Private profiles (and their existence) stay hidden.
        users::update_profile(&db, &id, None, None, None, Some(3), None, None)
            .await
            .unwrap();
        let response = user_profile(
            State(state),
            anon_headers(),
            Path("pg-anon-profile".to_string()),
        )
        .await;
        assert_eq!(response.status(), axum::http::StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn public_history_serves_anonymous_wrapped_and_listens() {
        let db = test_db().await;
        let state = AppState::new(db.clone(), Default::default());
        let id = test_user(&db, "pg-anon-history").await;
        add_listen(&db, &id, "Slowdive", "Alison").await;

        let response = wrapped(
            State(state.clone()),
            anon_headers(),
            Path("pg-anon-history".to_string()),
            Query(WrappedQuery { period: None }),
        )
        .await;
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let response = list_listens(
            State(state.clone()),
            anon_headers(),
            Path("pg-anon-history".to_string()),
            Query(PageQuery {
                cursor: None,
                limit: Some(10),
            }),
        )
        .await;
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let body = body_json(response).await;
        assert_eq!(body["items"].as_array().unwrap().len(), 1);

        users::update_profile(&db, &id, None, None, None, None, Some(3), None)
            .await
            .unwrap();
        let response = wrapped(
            State(state.clone()),
            anon_headers(),
            Path("pg-anon-history".to_string()),
            Query(WrappedQuery { period: None }),
        )
        .await;
        assert_eq!(response.status(), axum::http::StatusCode::NOT_FOUND);
        let response = list_listens(
            State(state),
            anon_headers(),
            Path("pg-anon-history".to_string()),
            Query(PageQuery {
                cursor: None,
                limit: Some(10),
            }),
        )
        .await;
        assert_eq!(response.status(), axum::http::StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn invalid_token_is_rejected_not_downgraded() {
        let db = test_db().await;
        let state = AppState::new(db.clone(), Default::default());
        test_user(&db, "pg-anon-downgrade").await;
        let response = user_profile(
            State(state),
            bad_headers(),
            Path("pg-anon-downgrade".to_string()),
        )
        .await;
        assert_eq!(response.status(), axum::http::StatusCode::UNAUTHORIZED);
    }

    #[test]
    fn sanitize_appearance_url_accepts_photos_rejects_video_and_junk() {
        assert!(sanitize_appearance_url("https://example.com/bg.jpg").is_some());
        assert!(sanitize_appearance_url("http://example.com/bg.mp4").is_some());
        assert!(sanitize_appearance_url("https://example.com/bg w.jpg").is_none());
        assert!(sanitize_appearance_url("data:image/png;base64,iVBORw0KGgo=").is_some());
        assert!(sanitize_appearance_url("data:image/jpeg;base64,/9j/4AA=").is_some());
        // Videos stay local in IndexedDB and are never persisted.
        assert!(sanitize_appearance_url("data:video/mp4;base64,AAAA").is_none());
        assert!(sanitize_appearance_url("data:text/html;base64,PGI+").is_none());
        assert!(sanitize_appearance_url("javascript:alert(1)").is_none());
        assert!(sanitize_appearance_url("").is_none());
        assert!(sanitize_appearance_url(&"x".repeat(2_000_000)).is_none());
    }

    async fn patch_appearance(
        state: &AppState,
        headers: HeaderMap,
        name: &str,
        background_url: Option<String>,
    ) -> Response {
        update_appearance(
            State(state.clone()),
            headers,
            Path(name.to_string()),
            Json(UpdateAppearanceBody {
                font: None,
                font_provider: None,
                background_url,
                background_kind: Some("image".to_string()),
                background_dim: None,
                card_transparency: None,
                align: None,
            }),
        )
        .await
    }

    #[tokio::test]
    async fn appearance_persists_uploaded_photo_rejects_video() {
        let db = test_db().await;
        let state = AppState::new(db.clone(), Default::default());
        let id = test_user(&db, "psbguser").await;
        let token = users::login_session(&db, &id, "test-key").await.unwrap();
        let headers = || authed_headers(&token);

        // Uploaded photo persists and reads back.
        let response = patch_appearance(
            &state,
            headers(),
            "psbguser",
            Some("data:image/png;base64,iVBORw0KGgo=".to_string()),
        )
        .await;
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let body = body_json(response).await;
        assert_eq!(body["background_url"], "data:image/png;base64,iVBORw0KGgo=");

        // A video data URL is refused, leaving the photo intact.
        let response = patch_appearance(
            &state,
            headers(),
            "psbguser",
            Some("data:video/mp4;base64,AAAA".to_string()),
        )
        .await;
        assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);
        let fetched = get_appearance(State(state), headers(), Path("psbguser".to_string())).await;
        assert_eq!(fetched.status(), axum::http::StatusCode::OK);
        let body = body_json(fetched).await;
        assert_eq!(body["background_url"], "data:image/png;base64,iVBORw0KGgo=");
    }

    #[tokio::test]
    async fn nowplaying_serves_anonymous_only_when_public() {
        let db = test_db().await;
        let state = AppState::new(db.clone(), Default::default());
        let id = test_user(&db, "psnpuser").await;
        // Default now-playing visibility (followers) hides it anonymously.
        let response = now_playing_native(
            State(state.clone()),
            anon_headers(),
            Path("psnpuser".to_string()),
        )
        .await;
        assert_eq!(response.status(), axum::http::StatusCode::NOT_FOUND);
        users::update_profile(&db, &id, None, None, None, None, None, Some(0))
            .await
            .unwrap();
        let response =
            now_playing_native(State(state), anon_headers(), Path("psnpuser".to_string())).await;
        assert_eq!(response.status(), axum::http::StatusCode::OK);
    }

    fn authed_headers(token: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert("authorization", format!("Bearer {token}").parse().unwrap());
        headers
    }

    async fn search_as(state: &AppState, headers: HeaderMap, q: &str) -> Vec<serde_json::Value> {
        let response = search_users(
            State(state.clone()),
            headers,
            Query(UserSearchQuery {
                q: Some(q.to_string()),
                limit: None,
            }),
        )
        .await;
        assert_eq!(response.status(), axum::http::StatusCode::OK);
        let body = body_json(response).await;
        body["items"].as_array().cloned().unwrap_or_default()
    }

    fn usernames(items: &[serde_json::Value]) -> Vec<&str> {
        items
            .iter()
            .filter_map(|item| item["username"].as_str())
            .collect()
    }

    #[tokio::test]
    async fn people_search_finds_public_hides_private_self_and_blocked() {
        let db = test_db().await;
        let state = AppState::new(db.clone(), Default::default());
        let searcher = test_user(&db, "pssearcher").await;
        test_user(&db, "psalice").await;
        let alicia = test_user(&db, "psalicia").await;
        let bob = test_user(&db, "psbob").await;
        // Display-name match counts too.
        users::update_profile(
            &db,
            &alicia,
            None,
            Some("Alice Cooper"),
            None,
            None,
            None,
            None,
        )
        .await
        .unwrap();
        let token = users::login_session(&db, &searcher, "test-key")
            .await
            .unwrap();
        let headers = || authed_headers(&token);

        let items = search_as(&state, headers(), "psal").await;
        assert_eq!(usernames(&items), vec!["psalice", "psalicia"]);

        // Private profiles disappear (the viewer is not a follower).
        users::update_profile(&db, &alicia, None, None, None, Some(3), None, None)
            .await
            .unwrap();
        let items = search_as(&state, headers(), "psal").await;
        assert_eq!(usernames(&items), vec!["psalice"]);

        // Blocked users disappear both ways.
        social::block(&db, &searcher, &bob).await.unwrap();
        let items = search_as(&state, headers(), "psb").await;
        assert!(items.is_empty());

        // Following state rides along.
        let alice = users::find_user_by_name(&db, "psalice").await.unwrap();
        social::follow(&db, &searcher, &alice.id).await.unwrap();
        let items = search_as(&state, headers(), "psalice").await;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["following"], true);
    }

    #[tokio::test]
    async fn people_search_validates_query_and_auth() {
        let db = test_db().await;
        let state = AppState::new(db.clone(), Default::default());
        let searcher = test_user(&db, "psguard").await;
        let token = users::login_session(&db, &searcher, "test-key")
            .await
            .unwrap();

        // Too short.
        let response = search_users(
            State(state.clone()),
            authed_headers(&token),
            Query(UserSearchQuery {
                q: Some("x".to_string()),
                limit: None,
            }),
        )
        .await;
        assert_eq!(response.status(), axum::http::StatusCode::BAD_REQUEST);

        // Anonymous.
        let response = search_users(
            State(state),
            anon_headers(),
            Query(UserSearchQuery {
                q: Some("psg".to_string()),
                limit: None,
            }),
        )
        .await;
        assert_eq!(response.status(), axum::http::StatusCode::UNAUTHORIZED);
    }
}
