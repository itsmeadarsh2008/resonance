//! OAuth2 for third-party apps: code + PKCE (SPEC §9.2, §11.7).
//!
//! Apps register for a `client_id`/`client_secret`, send the user to
//! `GET /oauth/authorize?…&approve=true` (machine-friendly approval with the
//! user's Bearer token; browser UI approves the same way), then exchange the
//! single-use code for a scoped access token at `POST /oauth/token`.

use axum::{
    extract::{Query, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
    Json,
};
use resonance_db::{oauth, users};
use serde::Deserialize;
use std::collections::HashMap;

use crate::{errors::ApiError, native::native_auth, state::AppState};

#[derive(Debug, Deserialize)]
pub struct RegisterAppBody {
    pub name: String,
    pub redirect_uris: Vec<String>,
}

pub async fn register_app(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<RegisterAppBody>,
) -> Response {
    let owner = match native_auth(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    if body.name.trim().is_empty() || body.redirect_uris.is_empty() {
        return ApiError::BadRequest("name and redirect_uris are required".into())
            .into_problem_response();
    }
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    match oauth::register_client(&db, &owner, &body.name, &body.redirect_uris) {
        Ok((client_id, secret)) => (
            axum::http::StatusCode::CREATED,
            Json(serde_json::json!({ "client_id": client_id, "client_secret": secret })),
        )
            .into_response(),
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}

pub async fn authorize(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let user_id = match native_auth(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let client_id = q.get("client_id").cloned().unwrap_or_default();
    let redirect_uri = q.get("redirect_uri").cloned().unwrap_or_default();
    let scope = q.get("scope").cloned().unwrap_or_else(|| "scrobble".into());
    let challenge = q.get("code_challenge").cloned();
    let client = match oauth::find_client(&db, &client_id) {
        Ok(c) => c,
        Err(_) => return ApiError::NotFound.into_problem_response(),
    };
    if !client.redirect_uris.iter().any(|u| u == &redirect_uri) {
        return ApiError::BadRequest("redirect_uri not registered".into()).into_problem_response();
    }
    if q.get("approve").map(|a| a == "true").unwrap_or(false) {
        match oauth::mint_code(
            &db,
            &client_id,
            &user_id,
            &redirect_uri,
            challenge.as_deref(),
            &scope,
        ) {
            Ok(code) => Json(serde_json::json!({ "code": code })).into_response(),
            Err(e) => ApiError::from(e).into_problem_response(),
        }
    } else {
        // Browser clients render their own approval UI from this payload.
        Json(serde_json::json!({
            "client": client.name,
            "scope": scope,
            "approve": "repeat with approve=true",
        }))
        .into_response()
    }
}

#[derive(Debug, Deserialize)]
pub struct TokenBody {
    pub grant_type: String,
    pub code: String,
    pub redirect_uri: String,
    pub client_id: String,
    pub client_secret: Option<String>,
    pub code_verifier: Option<String>,
}

pub async fn token(State(state): State<AppState>, Json(body): Json<TokenBody>) -> Response {
    if body.grant_type != "authorization_code" {
        return ApiError::BadRequest("unsupported grant_type".into()).into_problem_response();
    }
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let client = match oauth::find_client(&db, &body.client_id) {
        Ok(c) => c,
        Err(_) => return ApiError::Unauthorized.into_problem_response(),
    };
    // Confidential clients authenticate; PKCE-only public clients skip it.
    if let Some(secret) = &body.client_secret {
        if oauth::verify_client_secret(&db, &body.client_id, secret).is_err() {
            return ApiError::Unauthorized.into_problem_response();
        }
    }
    let _ = client;
    let grant = match oauth::consume_code(&db, &body.code, &body.redirect_uri) {
        Ok(g) => g,
        Err(_) => return ApiError::BadRequest("invalid grant".into()).into_problem_response(),
    };
    if grant.client_id != body.client_id {
        return ApiError::BadRequest("client mismatch".into()).into_problem_response();
    }
    if let Some(challenge) = grant.challenge {
        match body.code_verifier {
            Some(v) if oauth::verify_pkce(&v, &challenge) => {}
            _ => {
                return ApiError::BadRequest("PKCE verification failed".into())
                    .into_problem_response()
            }
        }
    }
    match users::mint_pat(&db, &grant.user_id, "oauth", &grant.scopes) {
        Ok(token) => Json(serde_json::json!({
            "access_token": token,
            "token_type": "Bearer",
            "scope": grant.scopes,
        }))
        .into_response(),
        Err(e) => ApiError::from(e).into_problem_response(),
    }
}
