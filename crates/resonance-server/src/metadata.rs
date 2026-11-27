//! Public metadata API (SPEC §8.6) + provider configuration (SPEC §7.6).
//!
//! Chain: local alias/cache → ordered providers (instance config + user
//! prefs) with exact-ID lookup first. License enforcement: every result
//! carries provenance + attribution; redistribution-sensitive providers are
//! instance-internal (all endpoints require auth) and disabled by default.
//!
//! Operators can enable or disable any provider, and register their own
//! declarative (YAML) providers at runtime. Custom providers live in
//! `plugin_installs` under the `dev.resonance.metadata.custom.` namespace.

use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
    Json,
};
use resonance_plugin::{
    declarative::DeclarativeProvider,
    providers_gated::{AppleMusic, CatalogCreds, Qobuz, Tidal},
    providers_musicbrainz::MusicBrainz,
    providers_public::{Deezer, Itunes},
    resolver, MetadataProvider,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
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

const DEFAULT_PROVIDER_ORDER: [&str; 6] =
    ["musicbrainz", "tidal", "qobuz", "apple", "itunes", "deezer"];
const PUBLIC_PROVIDER_IDS: [&str; 3] = ["musicbrainz", "itunes", "deezer"];
const PRIORITY_PLUGIN_ID: &str = "dev.resonance.metadata.priority";
const CUSTOM_PLUGIN_PREFIX: &str = "dev.resonance.metadata.custom.";
const MAX_CUSTOM_ID_LEN: usize = 64;
const MAX_MANIFEST_BYTES: usize = 64 * 1024;

fn builtin_plugin_id(id: &str) -> String {
    format!("dev.resonance.metadata.{id}")
}

fn custom_plugin_id(id: &str) -> String {
    format!("{CUSTOM_PLUGIN_PREFIX}{id}")
}

fn is_builtin(id: &str) -> bool {
    DEFAULT_PROVIDER_ORDER.contains(&id)
}

fn is_public(id: &str) -> bool {
    PUBLIC_PROVIDER_IDS.contains(&id)
}

fn read_plugin_row(conn: &rusqlite::Connection, plugin_id: &str) -> Option<(bool, Value)> {
    conn.query_row(
        "SELECT enabled, config FROM plugin_installs WHERE plugin_id = ?1",
        rusqlite::params![plugin_id],
        |r| Ok((r.get::<_, i64>(0)? != 0, r.get::<_, String>(1)?)),
    )
    .ok()
    .and_then(|(enabled, config)| {
        serde_json::from_str(&config)
            .ok()
            .map(|value| (enabled, value))
    })
}

fn read_plugin_config(conn: &rusqlite::Connection, id: &str) -> Option<Value> {
    read_plugin_row(conn, id)
        .filter(|(enabled, _)| *enabled)
        .map(|(_, value)| value)
}

/// Stored configuration for a user-defined declarative provider.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct CustomProviderConfig {
    #[serde(default)]
    manifest: String,
    #[serde(default)]
    name: Option<String>,
}

fn custom_provider_ids(conn: &rusqlite::Connection) -> Vec<String> {
    let Ok(mut statement) = conn.prepare(
        "SELECT plugin_id FROM plugin_installs
         WHERE plugin_id LIKE ?1
         ORDER BY installed_at, plugin_id",
    ) else {
        return Vec::new();
    };
    let pattern = format!("{CUSTOM_PLUGIN_PREFIX}%");
    statement
        .query_map(rusqlite::params![pattern], |row| row.get::<_, String>(0))
        .map(|rows| {
            rows.flatten()
                .filter_map(|plugin_id| {
                    plugin_id
                        .strip_prefix(CUSTOM_PLUGIN_PREFIX)
                        .map(str::to_string)
                })
                .collect()
        })
        .unwrap_or_default()
}

fn custom_config(conn: &rusqlite::Connection, id: &str) -> Option<CustomProviderConfig> {
    read_plugin_row(conn, &custom_plugin_id(id))
        .and_then(|(_, value)| serde_json::from_value(value).ok())
}

fn known_provider_ids(conn: &rusqlite::Connection) -> Vec<String> {
    let mut ids: Vec<String> = DEFAULT_PROVIDER_ORDER
        .iter()
        .map(|id| id.to_string())
        .collect();
    ids.extend(custom_provider_ids(conn));
    ids
}

fn provider_order(conn: &rusqlite::Connection) -> Vec<String> {
    let known = known_provider_ids(conn);
    let saved = read_plugin_config(conn, PRIORITY_PLUGIN_ID)
        .and_then(|v| v.get("order").cloned())
        .and_then(|v| serde_json::from_value::<Vec<String>>(v).ok())
        .unwrap_or_default();
    let mut order = Vec::with_capacity(known.len());
    for id in saved {
        if known.contains(&id) && !order.contains(&id) {
            order.push(id);
        }
    }
    for id in known {
        if !order.contains(&id) {
            order.push(id);
        }
    }
    order
}

fn plugin_id_for(id: &str) -> String {
    if is_builtin(id) {
        builtin_plugin_id(id)
    } else {
        custom_plugin_id(id)
    }
}

/// Whether a provider is usable: it has what it needs (credentials or a valid
/// declarative manifest). Built-in public providers need nothing.
fn provider_configured(conn: &rusqlite::Connection, id: &str) -> bool {
    if !is_builtin(id) {
        return custom_config(conn, id)
            .and_then(|config| DeclarativeProvider::from_manifest(&config.manifest).ok())
            .is_some();
    }
    let Some((_, config)) = read_plugin_row(conn, &builtin_plugin_id(id)) else {
        return is_public(id);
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

/// Effective state: explicitly enabled (public providers default on) and usable.
fn provider_enabled(conn: &rusqlite::Connection, id: &str) -> bool {
    let stored_enabled = match read_plugin_row(conn, &plugin_id_for(id)) {
        Some((enabled, _)) => enabled,
        None => is_public(id),
    };
    stored_enabled && provider_configured(conn, id)
}

fn custom_provider_name(conn: &rusqlite::Connection, id: &str) -> Option<String> {
    custom_config(conn, id).and_then(|config| {
        config
            .name
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty())
    })
}

fn upsert_plugin(
    conn: &rusqlite::Connection,
    plugin_id: &str,
    enabled: bool,
    config: &Value,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO plugin_installs (plugin_id, enabled, config, installed_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(plugin_id) DO UPDATE SET enabled=excluded.enabled, config=excluded.config",
        rusqlite::params![
            plugin_id,
            enabled as i64,
            config.to_string(),
            chrono::Utc::now().timestamp()
        ],
    )?;
    Ok(())
}

fn validate_custom_provider_id(id: &str) -> Result<(), String> {
    if id.is_empty() || id.len() > MAX_CUSTOM_ID_LEN {
        return Err(format!(
            "provider id must be 1–{MAX_CUSTOM_ID_LEN} characters"
        ));
    }
    if !id
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    {
        return Err("provider id must start with a lowercase letter or digit".into());
    }
    if !id
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.'))
    {
        return Err(
            "provider id may only contain lowercase letters, digits, '.', '-' and '_'".into(),
        );
    }
    if is_builtin(id) {
        return Err(format!("{id} is a built-in provider id"));
    }
    if id == "priority" {
        return Err("priority is a reserved provider id".into());
    }
    Ok(())
}

fn validate_custom_manifest(manifest: &str) -> Result<(), String> {
    if manifest.len() > MAX_MANIFEST_BYTES {
        return Err(format!(
            "manifest must be at most {} KiB",
            MAX_MANIFEST_BYTES / 1024
        ));
    }
    let provider = DeclarativeProvider::from_manifest(manifest)?;
    if provider.allowed_hosts.is_empty() {
        return Err("manifest must allow at least one host in permissions.network".into());
    }
    Ok(())
}

/// Assemble the ordered provider chain according to configured priority (§8.1, §8.5).
fn provider_chain(conn: &rusqlite::Connection) -> Vec<Box<dyn MetadataProvider>> {
    provider_order(conn)
        .into_iter()
        .filter(|id| provider_enabled(conn, id))
        .filter_map(|id| provider_by_id(conn, &id))
        .collect()
}

fn provider_by_id(conn: &rusqlite::Connection, id: &str) -> Option<Box<dyn MetadataProvider>> {
    match id {
        "musicbrainz" => Some(Box::new(MusicBrainz::default())),
        "tidal" => {
            let creds = read_plugin_row(conn, &builtin_plugin_id(id))
                .and_then(|(_, value)| serde_json::from_value::<CatalogCreds>(value).ok())?;
            creds
                .tidal_configured()
                .then(|| Box::new(Tidal { creds: Some(creds) }) as Box<dyn MetadataProvider>)
        }
        "qobuz" => {
            let creds = read_plugin_row(conn, &builtin_plugin_id(id))
                .and_then(|(_, value)| serde_json::from_value::<CatalogCreds>(value).ok())?;
            creds
                .api_token
                .is_some()
                .then(|| Box::new(Qobuz { creds: Some(creds) }) as Box<dyn MetadataProvider>)
        }
        "apple" => {
            let creds = read_plugin_row(conn, &builtin_plugin_id(id))
                .and_then(|(_, value)| serde_json::from_value::<CatalogCreds>(value).ok())?;
            creds.api_token.is_some().then(|| {
                Box::new(AppleMusic {
                    creds: Some(creds),
                    storefront: "us".to_string(),
                }) as Box<dyn MetadataProvider>
            })
        }
        "itunes" => Some(Box::new(Itunes)),
        "deezer" => Some(Box::new(Deezer)),
        custom => {
            let config = custom_config(conn, custom)?;
            let mut provider = DeclarativeProvider::from_manifest(&config.manifest).ok()?;
            // The registry id is the stable identifier used in provenance and
            // the priority list; the YAML id is informational.
            provider.id = custom.to_string();
            Some(Box::new(provider))
        }
    }
}

fn providers_for_query(
    conn: &rusqlite::Connection,
    provider: Option<&str>,
) -> Vec<Box<dyn MetadataProvider>> {
    match provider {
        Some(id) if provider_enabled(conn, id) => provider_by_id(conn, id).into_iter().collect(),
        Some(_) => Vec::new(),
        None => provider_chain(conn),
    }
}

pub async fn list_providers(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let caller = match native_auth(&state, &headers, "read") {
        Ok(u) => u,
        Err(e) => return e,
    };
    // Check the role before taking the DB guard: `is_admin` locks it too.
    let admin = is_admin(&state, &caller);
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let providers = provider_order(&db)
        .into_iter()
        .map(|id| {
            let custom = !is_builtin(&id);
            let name = if custom {
                custom_provider_name(&db, &id).unwrap_or_else(|| id.clone())
            } else {
                id.clone()
            };
            let mut entry = serde_json::json!({
                "id": id,
                "name": name,
                "enabled": provider_enabled(&db, &id),
                "configured": provider_configured(&db, &id),
                "internal_only": !is_public(&id),
                "custom": custom,
            });
            // Admins can round-trip the manifest when editing; regular
            // readers only see that the provider exists.
            if custom && admin {
                if let Some(config) = custom_config(&db, &id) {
                    entry["manifest"] = serde_json::json!(config.manifest);
                }
            }
            entry
        })
        .collect::<Vec<_>>();
    Json(serde_json::json!({ "providers": providers })).into_response()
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
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    let known = known_provider_ids(&db);
    let mut normalized = Vec::with_capacity(known.len());
    for id in &body.order {
        if !known.contains(id) {
            return ApiError::BadRequest(format!("unknown metadata provider: {id}"))
                .into_problem_response();
        }
        if !normalized.contains(id) {
            normalized.push(id.clone());
        }
    }
    for id in known {
        if !normalized.contains(&id) {
            normalized.push(id);
        }
    }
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
    pub config: Option<Value>,
    /// New YAML for a custom provider (ignored for built-ins).
    pub manifest: Option<String>,
    /// Display name for a custom provider.
    pub name: Option<String>,
}

/// `POST /api/v1/metadata/providers/{id}` — enable/disable a provider and,
/// for built-ins, update credentials. Custom providers can also have their
/// manifest and name replaced here.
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
    let id = id.trim().to_string();
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };

    if !is_builtin(&id) {
        let Some((stored_enabled, stored_config)) = read_plugin_row(&db, &custom_plugin_id(&id))
        else {
            return ApiError::BadRequest(format!("unknown metadata provider: {id}"))
                .into_problem_response();
        };
        let mut config: CustomProviderConfig =
            serde_json::from_value(stored_config).unwrap_or_default();
        if let Some(manifest) = body.manifest {
            if let Err(error) = validate_custom_manifest(&manifest) {
                return ApiError::BadRequest(error).into_problem_response();
            }
            config.manifest = manifest;
        }
        if config.manifest.is_empty() {
            return ApiError::BadRequest("manifest is required for custom providers".into())
                .into_problem_response();
        }
        if let Some(name) = body.name {
            let name = name.trim();
            config.name = (!name.is_empty()).then(|| name.to_string());
        }
        let enabled = body.enabled.unwrap_or(stored_enabled);
        let config_value = serde_json::to_value(&config).unwrap_or_else(|_| serde_json::json!({}));
        if let Err(e) = upsert_plugin(&db, &custom_plugin_id(&id), enabled, &config_value) {
            return ApiError::from(e).into_problem_response();
        }
        return Json(serde_json::json!({
            "status": "ok",
            "id": id,
            "enabled": provider_enabled(&db, &id),
        }))
        .into_response();
    }

    let plugin_id = builtin_plugin_id(&id);
    let enabled = body.enabled.unwrap_or(true);
    let config_value = match body.config {
        Some(cfg) => cfg,
        None => read_plugin_row(&db, &plugin_id)
            .map(|(_, value)| value)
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
    if let Err(e) = upsert_plugin(&db, &plugin_id, enabled, &config_value) {
        return ApiError::from(e).into_problem_response();
    }
    Json(serde_json::json!({
        "status": "ok",
        "id": id,
        "enabled": provider_enabled(&db, &id),
    }))
    .into_response()
}

#[derive(Debug, serde::Deserialize)]
pub struct CreateProviderBody {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    pub manifest: String,
    #[serde(default)]
    pub enabled: Option<bool>,
}

/// `POST /api/v1/metadata/providers` — register (or replace) a custom
/// declarative provider. Admin only.
pub async fn create_custom_provider(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<CreateProviderBody>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    if !is_admin(&state, &caller) {
        return ApiError::Forbidden.into_problem_response();
    }
    let id = body.id.trim().to_string();
    if let Err(error) = validate_custom_provider_id(&id) {
        return ApiError::BadRequest(error).into_problem_response();
    }
    if let Err(error) = validate_custom_manifest(&body.manifest) {
        return ApiError::BadRequest(error).into_problem_response();
    }
    let config = CustomProviderConfig {
        manifest: body.manifest,
        name: body
            .name
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty()),
    };
    let config_value = serde_json::to_value(&config).unwrap_or_else(|_| serde_json::json!({}));
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    // Re-saving a manifest keeps an existing provider's disabled state.
    let enabled = body.enabled.unwrap_or_else(|| {
        read_plugin_row(&db, &custom_plugin_id(&id))
            .map(|(enabled, _)| enabled)
            .unwrap_or(true)
    });
    if let Err(e) = upsert_plugin(&db, &custom_plugin_id(&id), enabled, &config_value) {
        return ApiError::from(e).into_problem_response();
    }
    Json(serde_json::json!({
        "status": "ok",
        "id": id,
        "enabled": provider_enabled(&db, &id),
        "custom": true,
    }))
    .into_response()
}

/// `DELETE /api/v1/metadata/providers/{id}` — remove a custom provider.
/// Built-ins are disabled instead of deleted so their credentials survive.
pub async fn delete_custom_provider(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let caller = match native_auth(&state, &headers, "scrobble") {
        Ok(u) => u,
        Err(e) => return e,
    };
    if !is_admin(&state, &caller) {
        return ApiError::Forbidden.into_problem_response();
    }
    let id = id.trim().to_string();
    if is_builtin(&id) {
        return ApiError::BadRequest(
            "built-in metadata providers cannot be deleted; disable them instead".into(),
        )
        .into_problem_response();
    }
    let db = match state.lock_db() {
        Ok(db) => db,
        Err(e) => return e.into_problem_response(),
    };
    match db.execute(
        "DELETE FROM plugin_installs WHERE plugin_id = ?1",
        rusqlite::params![custom_plugin_id(&id)],
    ) {
        Ok(0) => ApiError::NotFound.into_problem_response(),
        Ok(_) => {
            // Drop the id from the saved priority order as well, so a later
            // re-creation starts at the end of the chain.
            if let Some(mut config) = read_plugin_config(&db, PRIORITY_PLUGIN_ID) {
                if let Some(order) = config.get_mut("order").and_then(Value::as_array_mut) {
                    order.retain(|entry| entry.as_str() != Some(id.as_str()));
                    let _ = db.execute(
                        "UPDATE plugin_installs SET config = ?1 WHERE plugin_id = ?2",
                        rusqlite::params![config.to_string(), PRIORITY_PLUGIN_ID],
                    );
                }
            }
            Json(serde_json::json!({ "status": "ok", "id": id })).into_response()
        }
        Err(e) => ApiError::from(e).into_problem_response(),
    }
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
    // Track detail panels can pin a single provider (e.g. `provider=tidal`)
    // to use it as the authoritative ISRC source without waiting on the full
    // fallback chain. Custom providers can be pinned the same way.
    let explicit_provider = q.get("provider").cloned();
    let providers: Vec<Box<dyn MetadataProvider>> = {
        let db = match state.lock_db() {
            Ok(db) => db,
            Err(e) => return e.into_problem_response(),
        };
        providers_for_query(&db, explicit_provider.as_deref())
    };
    let candidates = if explicit_provider.is_some() {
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
                        "title": "Metadata provider lookup failed",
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

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> rusqlite::Connection {
        resonance_db::open(":memory:").unwrap()
    }

    const MANIFEST: &str = r#"
permissions: { network: [api.example.invalid] }
endpoints:
  search_recording:
    request: { method: GET, url: "https://api.example.invalid/search?q={{track}}" }
    map:
      items: "$.results[*]"
      fields: { title: "$.title", artist: "$.artist" }
"#;

    #[test]
    fn custom_id_validation_accepts_slugs_and_rejects_reserved_ids() {
        assert!(validate_custom_provider_id("acme").is_ok());
        assert!(validate_custom_provider_id("acme.music-2").is_ok());
        assert!(validate_custom_provider_id("").is_err());
        assert!(validate_custom_provider_id("Acme").is_err());
        assert!(validate_custom_provider_id("-acme").is_err());
        assert!(validate_custom_provider_id("acme/evil").is_err());
        assert!(validate_custom_provider_id("tidal").is_err());
        assert!(validate_custom_provider_id("priority").is_err());
        assert!(validate_custom_provider_id(&"x".repeat(MAX_CUSTOM_ID_LEN + 1)).is_err());
    }

    #[test]
    fn provider_order_places_custom_ids_and_ignores_unknown_saved_ids() {
        let conn = conn();
        let config = serde_json::json!({ "manifest": MANIFEST, "name": "Example" });
        upsert_plugin(&conn, &custom_plugin_id("acme"), true, &config).unwrap();
        let priority = serde_json::json!({ "order": ["unknown", "deezer", "acme"] });
        upsert_plugin(&conn, PRIORITY_PLUGIN_ID, true, &priority).unwrap();

        let order = provider_order(&conn);
        assert_eq!(order[0], "deezer");
        assert_eq!(order[1], "acme");
        assert!(!order.contains(&"unknown".to_string()));
        assert_eq!(order.len(), DEFAULT_PROVIDER_ORDER.len() + 1);
    }

    #[test]
    fn public_providers_default_on_and_can_be_disabled() {
        let conn = conn();
        assert!(provider_enabled(&conn, "deezer"));
        assert!(!provider_enabled(&conn, "tidal"));
        upsert_plugin(
            &conn,
            &builtin_plugin_id("deezer"),
            false,
            &serde_json::json!({}),
        )
        .unwrap();
        assert!(!provider_enabled(&conn, "deezer"));
    }

    #[test]
    fn custom_provider_requires_a_valid_manifest_and_network_allow_list() {
        assert!(validate_custom_manifest("id: broken").is_err());
        assert!(validate_custom_manifest(MANIFEST).is_ok());
        let no_hosts = MANIFEST.replace(
            "permissions: { network: [api.example.invalid] }",
            "permissions: {}",
        );
        assert!(validate_custom_manifest(&no_hosts).is_err());
    }

    #[test]
    fn custom_provider_enabled_state_tracks_the_stored_row() {
        let conn = conn();
        let config = serde_json::json!({ "manifest": MANIFEST, "name": "Example" });
        upsert_plugin(&conn, &custom_plugin_id("acme"), true, &config).unwrap();
        assert!(provider_configured(&conn, "acme"));
        assert!(provider_enabled(&conn, "acme"));
        upsert_plugin(&conn, &custom_plugin_id("acme"), false, &config).unwrap();
        assert!(!provider_enabled(&conn, "acme"));
    }
}
