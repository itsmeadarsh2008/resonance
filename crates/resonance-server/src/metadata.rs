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

fn provider_configured(conn: &rusqlite::Connection, id: &str) -> bool {
    let Some(config) = read_plugin_config(conn, &format!("dev.resonance.metadata.{id}")) else {
        return false;
    };
    let Ok(credentials) = serde_json::from_value::<CatalogCreds>(config) else {
        return false;
    };
    match id {
        "tidal" => credentials.tidal_configured(),
        "qobuz" => credentials.api_token.is_some(),
        "apple" => credentials.api_token.is_some(),
        _ => true,
    }
}

const DEFAULT_PROVIDER_ORDER: [&str; 6] =
    ["musicbrainz", "tidal", "qobuz", "apple", "itunes", "deezer"];
const PRIORITY_PLUGIN_ID: &str = "dev.resonance.metadata.priority";

fn provider_order(conn: &rusqlite::Connection) -> Vec<String> {
    let saved = read_plugin_config(conn, PRIORITY_PLUGIN_ID)
        .and_then(|v| v.get("order").cloned())
        .and_then(|v| serde_json::from_value::<Vec<String>>(v).ok())
        .unwrap_or_default();
    let mut order = Vec::with_capacity(DEFAULT_PROVIDER_ORDER.len());
    for id in saved {
        if DEFAULT_PROVIDER_ORDER.contains(&id.as_str()) && !order.contains(&id) {
            order.push(id);
        }
    }
    for id in DEFAULT_PROVIDER_ORDER {
        if !order.iter().any(|existing| existing == id) {
            order.push(id.to_string());
        }
    }
    order
}

/// Assemble the ordered provider chain according to configured priority (§8.1, §8.5).
fn provider_chain(conn: &rusqlite::Connection) -> Vec<Box<dyn MetadataProvider>> {
    let mut chain: Vec<Box<dyn MetadataProvider>> = Vec::new();
    for id in provider_order(conn) {
        match id.as_str() {
            "musicbrainz" => chain.push(Box::new(MusicBrainz::default())),
            "tidal" => {
                if let Some(cfg) = read_plugin_config(conn, "dev.resonance.metadata.tidal") {
                    let creds: CatalogCreds = serde_json::from_value(cfg).unwrap_or_default();
                    if creds.tidal_configured() {
                        chain.push(Box::new(Tidal { creds: Some(creds) }));
                    }
                }
            }
            "qobuz" => {
                if let Some(cfg) = read_plugin_config(conn, "dev.resonance.metadata.qobuz") {
                    let creds: CatalogCreds = serde_json::from_value(cfg).unwrap_or_default();
                    if creds.api_token.is_some() {
                        chain.push(Box::new(Qobuz { creds: Some(creds) }));
                    }
                }
            }
            "apple" => {
                if let Some(cfg) = read_plugin_config(conn, "dev.resonance.metadata.apple") {
                    let creds: CatalogCreds = serde_json::from_value(cfg).unwrap_or_default();
                    let storefront = "us".to_string();
                    if creds.api_token.is_some() {
                        chain.push(Box::new(AppleMusic {
                            creds: Some(creds),
                            storefront,
                        }));
                    }
                }
            }
            "itunes" => chain.push(Box::new(Itunes)),
            "deezer" => chain.push(Box::new(Deezer)),
            _ => {}
        }
    }
    chain
}

fn providers_for_query(
    conn: &rusqlite::Connection,
    provider: Option<&str>,
) -> Vec<Box<dyn MetadataProvider>> {
    if provider == Some("tidal") {
        read_plugin_config(conn, "dev.resonance.metadata.tidal")
            .and_then(|config| serde_json::from_value::<CatalogCreds>(config).ok())
            .filter(CatalogCreds::tidal_configured)
            .map(|creds| vec![Box::new(Tidal { creds: Some(creds) }) as Box<dyn MetadataProvider>])
            .unwrap_or_default()
    } else {
        provider_chain(conn)
    }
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
    let order = provider_order(&db);
    Json(serde_json::json!({ "providers": order.iter().map(|id| {
        let public = matches!(id.as_str(), "musicbrainz" | "itunes" | "deezer");
        let enabled = public || provider_configured(&db, id);
        serde_json::json!({ "id": id, "enabled": enabled, "internal_only": !public })
    }).collect::<Vec<_>>() }))
    .into_response()
}

#[derive(Debug, serde::Deserialize)]
pub struct ProviderPriorityBody {
    pub order: Vec<String>,
}

pub async fn set_provider_priority(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<ProviderPriorityBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    if !is_admin(&state, &caller) {
        return ApiError::Forbidden.into_problem_response();
    }
    if body.order.is_empty() {
        return ApiError::BadRequest("order must not be empty".into()).into_problem_response();
    }
    let mut normalized = Vec::with_capacity(DEFAULT_PROVIDER_ORDER.len());
    for id in &body.order {
        if !DEFAULT_PROVIDER_ORDER.contains(&id.as_str()) {
            return ApiError::BadRequest(format!("unknown metadata provider: {id}"))
                .into_problem_response();
        }
        if !normalized.contains(id) {
            normalized.push(id.clone());
        }
    }
    for id in DEFAULT_PROVIDER_ORDER {
        if !normalized.iter().any(|existing| existing == id) {
            normalized.push(id.to_string());
        }
    }
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let config = serde_json::json!({ "order": normalized }).to_string();
    if let Err(e) = db.execute(
        "INSERT INTO plugin_installs (plugin_id, enabled, config, installed_at)
         VALUES (?1, 1, ?2, ?3)
         ON CONFLICT(plugin_id) DO UPDATE SET enabled=1, config=excluded.config",
        rusqlite::params![PRIORITY_PLUGIN_ID, config, chrono::Utc::now().timestamp()],
    ) {
        return ApiError::from(e).into_problem_response();
    }
    Json(serde_json::json!({ "status": "ok", "order": normalized })).into_response()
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
    let enabled = body.enabled.unwrap_or(true);
    let config_value = match body.config {
        Some(cfg) => cfg,
        None => db
            .query_row(
                "SELECT config FROM plugin_installs WHERE plugin_id = ?1",
                rusqlite::params![plugin_id],
                |r| r.get::<_, String>(0),
            )
            .ok()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            .unwrap_or_else(|| serde_json::json!({})),
    };
    if id == "tidal" && enabled {
        let creds: CatalogCreds = serde_json::from_value(config_value.clone()).unwrap_or_default();
        if !creds.tidal_configured() {
            return ApiError::BadRequest(
                "TIDAL requires non-empty client_id and client_secret".into(),
            )
            .into_problem_response();
        }
    }
    if let Err(e) = db.execute(
        "INSERT INTO plugin_installs (plugin_id, enabled, config, installed_at)
         VALUES (?1,?2,?3,?4)
         ON CONFLICT(plugin_id) DO UPDATE SET enabled=excluded.enabled, config=excluded.config",
        rusqlite::params![
            plugin_id,
            enabled as i64,
            config_value.to_string(),
            chrono::Utc::now().timestamp()
        ],
    ) {
        return ApiError::from(e).into_problem_response();
    }
    Json(serde_json::json!({
        "status": "ok",
        "id": id,
        "enabled": enabled && provider_configured(&db, &id),
    }))
    .into_response()
}

fn candidate_json(c: &resonance_plugin::Candidate) -> serde_json::Value {
    serde_json::json!({
        "provider": c.provider,
        "title": c.title,
        "artist": c.artist,
        "album": c.album,
        "duration_ms": c.duration_ms,
        "release_year": c.release_year,
        "genres": c.genres,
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
    // Track detail panels can request `provider=tidal` to use TIDAL as the
    // authoritative ISRC source without waiting on the full fallback chain.
    let explicit_tidal = q.get("provider").is_some_and(|p| p == "tidal");
    let providers: Vec<Box<dyn MetadataProvider>> = {
        let db = match state.lock_db() {
            Ok(db) => db,
            Err(e) => return e.into_problem_response(),
        };
        providers_for_query(&db, q.get("provider").map(String::as_str))
    };
    let candidates = if explicit_tidal {
        let Some(provider) = providers.first() else {
            return Json(serde_json::json!({ "merged": null, "candidates": [] })).into_response();
        };
        let query = resonance_plugin::SearchQuery {
            artist: artist.clone(),
            track: track.clone(),
            album: album.clone(),
            limit: 5,
        };
        match provider.search(&query).await {
            Ok(hits) => {
                let mut scored: Vec<resonance_plugin::Candidate> = hits
                    .into_iter()
                    .filter_map(|mut c| {
                        c.confidence =
                            resolver::confidence(&artist, &track, album.as_deref(), None, &c);
                        (c.confidence >= resolver::RESOLVE_THRESHOLD).then_some(c)
                    })
                    .collect();
                scored.sort_by(|a, b| {
                    b.confidence
                        .partial_cmp(&a.confidence)
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
                scored.dedup_by(|a, b| {
                    a.provider == b.provider && a.title == b.title && a.artist == b.artist
                });
                scored
            }
            Err(err) => {
                return (
                    axum::http::StatusCode::BAD_GATEWAY,
                    Json(serde_json::json!({
                        "type": "about:blank",
                        "title": "TIDAL lookup failed",
                        "status": 502,
                        "detail": err.to_string(),
                    })),
                )
                    .into_response();
            }
        }
    } else {
        resolver::resolve(&providers, &artist, &track, album.as_deref(), None, None).await
    };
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
        providers_for_query(&db, q.get("provider").map(String::as_str))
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
