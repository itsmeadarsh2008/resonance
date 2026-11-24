//! Public metadata API (SPEC §8.6) + provider configuration (SPEC §7.6).
//!
//! Chain: local alias/cache → ordered providers (instance config + user
//! prefs) with exact-ID lookup first. License enforcement: every result
//! carries provenance + attribution; redistribution-sensitive providers are
//! instance-internal (all endpoints require auth) and disabled by default.

use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
    Json,
};
use resonance_plugin::{
    providers_gated::{AppleMusic, CatalogCreds, Qobuz, Tidal},
    providers_musicbrainz::MusicBrainz,
    providers_public::{Deezer, Itunes},
    resolver, MetadataProvider,
};
use std::collections::HashMap;

use crate::{errors::ApiError, native::native_auth, state::AppState};

fn is_admin(state: &AppState, user_id: &str) -> bool {
    state
        .lock_db()
        .ok()
        .and_then(|db| resonance_db::users::find_user_by_id(&db, user_id).ok())
        .map(|u| u.role == "admin")
        .unwrap_or(false)
}

fn read_plugin_config(conn: &rusqlite::Connection, id: &str) -> Option<serde_json::Value> {
    conn.query_row(
        "SELECT config FROM plugin_installs WHERE plugin_id = ?1 AND enabled != 0",
        rusqlite::params![id],
        |r| r.get::<_, String>(0),
    )
    .ok()
    .and_then(|s| serde_json::from_str(&s).ok())
}

/// Assemble the ordered provider chain: MusicBrainz backbone, configured
/// catalog providers, zero-config fallbacks last (§8.1, §8.5).
fn provider_chain(conn: &rusqlite::Connection) -> Vec<Box<dyn MetadataProvider>> {
    let mut chain: Vec<Box<dyn MetadataProvider>> = vec![Box::new(MusicBrainz::default())];
    if let Some(cfg) = read_plugin_config(conn, "dev.resonance.metadata.tidal") {
        let creds: CatalogCreds = serde_json::from_value(cfg).unwrap_or_default();
        if creds.client_id.is_some() {
            chain.push(Box::new(Tidal { creds: Some(creds) }));
        }
    }
    if let Some(cfg) = read_plugin_config(conn, "dev.resonance.metadata.qobuz") {
        let creds: CatalogCreds = serde_json::from_value(cfg).unwrap_or_default();
        if creds.api_token.is_some() {
            chain.push(Box::new(Qobuz { creds: Some(creds) }));
        }
    }
    if let Some(cfg) = read_plugin_config(conn, "dev.resonance.metadata.apple") {
        let creds: CatalogCreds = serde_json::from_value(cfg).unwrap_or_default();
        let storefront = "us".to_string();
        if creds.api_token.is_some() {
            chain.push(Box::new(AppleMusic { creds: Some(creds), storefront }));
        }
    }
    chain.push(Box::new(Itunes));
    chain.push(Box::new(Deezer));
    chain
}

pub async fn list_providers(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let _ = match native_auth(&state, &headers, "read") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let chain = provider_chain(&db);
    Json(serde_json::json!({ "providers": chain.iter().map(|p| {
        let id = p.id();
        let enabled = id == "musicbrainz" || id == "itunes" || id == "deezer"
            || read_plugin_config(&db, &format!("dev.resonance.metadata.{id}")).is_some();
        serde_json::json!({ "id": id, "enabled": enabled,
            "internal_only": !["musicbrainz", "itunes", "deezer"].contains(&id) })
    }).collect::<Vec<_>>() }))
    .into_response()
}

#[derive(Debug, serde::Deserialize)]
pub struct ProviderConfigBody {
    pub enabled: Option<bool>,
    pub config: Option<serde_json::Value>,
}

pub async fn configure_provider(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(body): Json<ProviderConfigBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    if !is_admin(&state, &caller) {
        return ApiError::Forbidden.into_problem_response();
    }
    let plugin_id = format!("dev.resonance.metadata.{id}");
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let config = body.config.unwrap_or(serde_json::json!({})).to_string();
    db.execute(
        "INSERT INTO plugin_installs (plugin_id, enabled, config, installed_at)
         VALUES (?1,?2,?3,?4)
         ON CONFLICT(plugin_id) DO UPDATE SET enabled=excluded.enabled, config=excluded.config",
        rusqlite::params![plugin_id, body.enabled.unwrap_or(true) as i64, config, chrono::Utc::now().timestamp()],
    )
    .ok();
    Json(serde_json::json!({ "status": "ok", "id": id })).into_response()
}

fn candidate_json(c: &resonance_plugin::Candidate) -> serde_json::Value {
    serde_json::json!({
        "provider": c.provider,
        "title": c.title,
        "artist": c.artist,
        "album": c.album,
        "duration_ms": c.duration_ms,
        "ids": c.ids,
        "cover_url": c.cover_url,
        "confidence": c.confidence,
        "attribution": c.attribution,
    })
}

pub async fn metadata_search(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let _ = match native_auth(&state, &headers, "read") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let query = q.get("q").cloned().unwrap_or_default();
    let (artist, track) = match (q.get("artist"), q.get("track")) {
        (Some(a), Some(t)) => (a.clone(), t.clone()),
        _ => match query.split_once(" - ") {
            Some((a, t)) => (a.to_string(), t.to_string()),
            None => (query.clone(), String::new()),
        },
    };
    if track.is_empty() {
        return ApiError::BadRequest("track (or q=artist - track) is required".into())
            .into_problem_response();
    }
    let album = q.get("album").cloned();
    // Build the chain under the lock, then release it: provider calls are
    // network I/O and the SQLite guard is !Send.
    let providers: Vec<Box<dyn MetadataProvider>> = {
        let db = match state.lock_db() {
            Ok(db) => db,
            Err(e) => return e.into_problem_response(),
        };
        provider_chain(&db)
    };
    let candidates = resolver::resolve(&providers, &artist, &track, album.as_deref(), None, None).await;
    let merged = resolver::merge(candidates.clone());
    Json(serde_json::json!({
        "merged": merged.map(|m| serde_json::json!({
            "title": m.title, "artist": m.artist, "album": m.album,
            "duration_ms": m.duration_ms, "ids": m.ids,
            "provenance": m.provenance, "confidence": m.confidence,
        })),
        "candidates": candidates.iter().map(candidate_json).collect::<Vec<_>>(),
    }))
    .into_response()
}

/// Artwork for one entity: album cover + artist profile image (§11, Koito-style).
/// Cached server-side; missing art yields nulls, never errors.
pub async fn metadata_artwork(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let _ = match native_auth(&state, &headers, "read") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let Some(artist) = q.get("artist").cloned().filter(|a| !a.is_empty()) else {
        return ApiError::BadRequest("artist is required".into()).into_problem_response();
    };
    let art = resonance_plugin::artwork_for(
        &artist,
        q.get("track").map(|s| s.as_str()),
        q.get("album").map(|s| s.as_str()),
    )
    .await;
    Json(serde_json::json!({
        "cover": art.cover_url,
        "artist_image": art.artist_image,
    }))
    .into_response()
}

pub async fn metadata_lookup(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let _ = match native_auth(&state, &headers, "read") {
        Ok(u) => u,
        Err(e) => return e,
    };
    let Some(isrc) = q.get("isrc").cloned() else {
        return ApiError::BadRequest("isrc is required".into()).into_problem_response();
    };
    let chain: Vec<Box<dyn MetadataProvider>> = {
        let db = match state.lock_db() {
            Ok(db) => db,
            Err(e) => return e.into_problem_response(),
        };
        provider_chain(&db)
    };
    let candidates = resolver::resolve(&chain, "", "", None, None, Some(&isrc)).await;
    let merged = resolver::merge(candidates.clone());
    Json(serde_json::json!({
        "merged": merged.map(|m| serde_json::json!({
            "title": m.title, "artist": m.artist, "album": m.album,
            "duration_ms": m.duration_ms, "ids": m.ids,
            "provenance": m.provenance, "confidence": m.confidence,
        })),
        "candidates": candidates.iter().map(candidate_json).collect::<Vec<_>>(),
    }))
    .into_response()
}
