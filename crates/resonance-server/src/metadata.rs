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
    providers_gated::{CatalogCreds, Tidal},
    providers_musicbrainz::MusicBrainz,
    providers_public::{Deezer, Itunes, ReccoBeats},
    resolver, MetadataProvider,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

use crate::{errors::ApiError, native::native_auth, native::optional_auth, state::AppState};

async fn is_admin(state: &AppState, user_id: &str) -> bool {
    resonance_db::users::find_user_by_id(&state.db, user_id)
        .await
        .map(|u| u.role == "admin")
        .unwrap_or(false)
}

const DEFAULT_PROVIDER_ORDER: [&str; 5] =
    ["musicbrainz", "tidal", "itunes", "deezer", "reccobeats"];
const PUBLIC_PROVIDER_IDS: [&str; 4] = ["musicbrainz", "itunes", "deezer", "reccobeats"];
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

async fn read_plugin_row(db: &resonance_db::db::Db, plugin_id: &str) -> Option<(bool, Value)> {
    let row: Option<(i64, String)> =
        sqlx::query_as("SELECT enabled, config FROM plugin_installs WHERE plugin_id = $1")
            .bind(plugin_id)
            .fetch_optional(db.pool())
            .await
            .ok()?;
    let (enabled, config) = row?;
    serde_json::from_str(&config)
        .ok()
        .map(|value| (enabled != 0, value))
}

async fn read_plugin_config(db: &resonance_db::db::Db, id: &str) -> Option<Value> {
    read_plugin_row(db, id)
        .await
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

async fn custom_provider_ids(db: &resonance_db::db::Db) -> Vec<String> {
    let pattern = format!("{CUSTOM_PLUGIN_PREFIX}%");
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT plugin_id FROM plugin_installs
         WHERE plugin_id LIKE $1
         ORDER BY installed_at, plugin_id",
    )
    .bind(pattern)
    .fetch_all(db.pool())
    .await
    .unwrap_or_default();
    rows.into_iter()
        .filter_map(|plugin_id| {
            plugin_id
                .strip_prefix(CUSTOM_PLUGIN_PREFIX)
                .map(str::to_string)
        })
        .collect()
}

async fn custom_config(db: &resonance_db::db::Db, id: &str) -> Option<CustomProviderConfig> {
    read_plugin_row(db, &custom_plugin_id(id))
        .await
        .and_then(|(_, value)| serde_json::from_value(value).ok())
}

async fn known_provider_ids(db: &resonance_db::db::Db) -> Vec<String> {
    let mut ids: Vec<String> = DEFAULT_PROVIDER_ORDER
        .iter()
        .map(|id| id.to_string())
        .collect();
    ids.extend(custom_provider_ids(db).await);
    ids
}

async fn provider_order(db: &resonance_db::db::Db) -> Vec<String> {
    let known = known_provider_ids(db).await;
    let saved = read_plugin_config(db, PRIORITY_PLUGIN_ID)
        .await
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
async fn provider_configured(db: &resonance_db::db::Db, id: &str) -> bool {
    if !is_builtin(id) {
        return custom_config(db, id)
            .await
            .and_then(|config| DeclarativeProvider::from_manifest(&config.manifest).ok())
            .is_some();
    }
    let Some((_, config)) = read_plugin_row(db, &builtin_plugin_id(id)).await else {
        return is_public(id);
    };
    let Ok(credentials) = serde_json::from_value::<CatalogCreds>(config) else {
        return false;
    };
    match id {
        "tidal" => credentials.tidal_configured(),
        _ => true,
    }
}

/// Effective state: explicitly enabled (public providers default on) and usable.
async fn provider_enabled(db: &resonance_db::db::Db, id: &str) -> bool {
    let stored_enabled = match read_plugin_row(db, &plugin_id_for(id)).await {
        Some((enabled, _)) => enabled,
        None => is_public(id),
    };
    stored_enabled && provider_configured(db, id).await
}

async fn custom_provider_name(db: &resonance_db::db::Db, id: &str) -> Option<String> {
    custom_config(db, id).await.and_then(|config| {
        config
            .name
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty())
    })
}

async fn upsert_plugin(
    db: &resonance_db::db::Db,
    plugin_id: &str,
    enabled: bool,
    config: &Value,
) -> Result<(), resonance_db::DbError> {
    sqlx::query(
        "INSERT INTO plugin_installs (plugin_id, enabled, config, installed_at)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT(plugin_id) DO UPDATE SET enabled = excluded.enabled, config = excluded.config",
    )
    .bind(plugin_id)
    .bind(i64::from(enabled))
    .bind(config.to_string())
    .bind(chrono::Utc::now().timestamp())
    .execute(db.pool())
    .await?;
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
async fn provider_chain(db: &resonance_db::db::Db) -> Vec<Box<dyn MetadataProvider>> {
    let mut chain = Vec::new();
    for id in provider_order(db).await {
        if !provider_enabled(db, &id).await {
            continue;
        }
        if let Some(provider) = provider_by_id(db, &id).await {
            chain.push(provider);
        }
    }
    chain
}

async fn provider_by_id(db: &resonance_db::db::Db, id: &str) -> Option<Box<dyn MetadataProvider>> {
    match id {
        "musicbrainz" => Some(Box::new(MusicBrainz::default())),
        "tidal" => {
            let creds = read_plugin_row(db, &builtin_plugin_id(id))
                .await
                .and_then(|(_, value)| serde_json::from_value::<CatalogCreds>(value).ok())?;
            creds
                .tidal_configured()
                .then(|| Box::new(Tidal { creds: Some(creds) }) as Box<dyn MetadataProvider>)
        }
        "itunes" => Some(Box::new(Itunes)),
        "deezer" => Some(Box::new(Deezer)),
        "reccobeats" => Some(Box::new(ReccoBeats)),
        custom => {
            let config = custom_config(db, custom).await?;
            let mut provider = DeclarativeProvider::from_manifest(&config.manifest).ok()?;
            // The registry id is the stable identifier used in provenance and
            // the priority list; the YAML id is informational.
            provider.id = custom.to_string();
            Some(Box::new(provider))
        }
    }
}

async fn providers_for_query(
    db: &resonance_db::db::Db,
    provider: Option<&str>,
) -> Vec<Box<dyn MetadataProvider>> {
    match provider {
        Some(id) if provider_enabled(db, id).await => {
            provider_by_id(db, id).await.into_iter().collect()
        }
        Some(_) => Vec::new(),
        None => provider_chain(db).await,
    }
}

pub async fn list_providers(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let caller = match native_auth(&state, &headers, "read").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let admin = is_admin(&state, &caller).await;
    let db = &state.db;
    let mut providers = Vec::new();
    for id in provider_order(db).await {
        let custom = !is_builtin(&id);
        let name = if custom {
            custom_provider_name(db, &id)
                .await
                .unwrap_or_else(|| id.clone())
        } else {
            id.clone()
        };
        let mut entry = serde_json::json!({
            "id": id,
            "name": name,
            "enabled": provider_enabled(db, &id).await,
            "configured": provider_configured(db, &id).await,
            "internal_only": !is_public(&id),
            "custom": custom,
        });
        // Admins can round-trip the manifest when editing; regular
        // readers only see that the provider exists.
        if custom && admin {
            if let Some(config) = custom_config(db, &id).await {
                entry["manifest"] = serde_json::json!(config.manifest);
            }
        }
        providers.push(entry);
    }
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
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    if !is_admin(&state, &caller).await {
        return ApiError::Forbidden.into_problem_response();
    }
    if body.order.is_empty() {
        return ApiError::BadRequest("order must not be empty".into()).into_problem_response();
    }
    let db = &state.db;
    let known = known_provider_ids(db).await;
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
    if let Err(e) = sqlx::query(
        "INSERT INTO plugin_installs (plugin_id, enabled, config, installed_at)
         VALUES ($1, 1, $2, $3)
         ON CONFLICT(plugin_id) DO UPDATE SET enabled = 1, config = excluded.config",
    )
    .bind(PRIORITY_PLUGIN_ID)
    .bind(&config)
    .bind(chrono::Utc::now().timestamp())
    .execute(db.pool())
    .await
    {
        return ApiError::from(resonance_db::DbError::Sqlx(e)).into_problem_response();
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
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    if !is_admin(&state, &caller).await {
        return ApiError::Forbidden.into_problem_response();
    }
    let id = id.trim().to_string();
    let db = &state.db;

    if !is_builtin(&id) {
        let Some((stored_enabled, stored_config)) =
            read_plugin_row(db, &custom_plugin_id(&id)).await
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
        if let Err(e) = upsert_plugin(db, &custom_plugin_id(&id), enabled, &config_value).await {
            return ApiError::from(e).into_problem_response();
        }
        return Json(serde_json::json!({
            "status": "ok",
            "id": id,
            "enabled": provider_enabled(db, &id).await,
        }))
        .into_response();
    }

    let plugin_id = builtin_plugin_id(&id);
    let enabled = body.enabled.unwrap_or(true);
    let config_value = match body.config {
        Some(cfg) => cfg,
        None => read_plugin_row(db, &plugin_id)
            .await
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
    if let Err(e) = upsert_plugin(db, &plugin_id, enabled, &config_value).await {
        return ApiError::from(e).into_problem_response();
    }
    Json(serde_json::json!({
        "status": "ok",
        "id": id,
        "enabled": provider_enabled(db, &id).await,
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
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    if !is_admin(&state, &caller).await {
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
    let db = &state.db;
    // Re-saving a manifest keeps an existing provider's disabled state.
    let enabled = match body.enabled {
        Some(e) => e,
        None => read_plugin_row(db, &custom_plugin_id(&id))
            .await
            .map(|(enabled, _)| enabled)
            .unwrap_or(true),
    };
    if let Err(e) = upsert_plugin(db, &custom_plugin_id(&id), enabled, &config_value).await {
        return ApiError::from(e).into_problem_response();
    }
    Json(serde_json::json!({
        "status": "ok",
        "id": id,
        "enabled": provider_enabled(db, &id).await,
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
    let caller = match native_auth(&state, &headers, "scrobble").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    if !is_admin(&state, &caller).await {
        return ApiError::Forbidden.into_problem_response();
    }
    let id = id.trim().to_string();
    if is_builtin(&id) {
        return ApiError::BadRequest(
            "built-in metadata providers cannot be deleted; disable them instead".into(),
        )
        .into_problem_response();
    }
    let db = &state.db;
    match sqlx::query("DELETE FROM plugin_installs WHERE plugin_id = $1")
        .bind(custom_plugin_id(&id))
        .execute(db.pool())
        .await
    {
        Ok(done) if done.rows_affected() == 0 => ApiError::NotFound.into_problem_response(),
        Ok(_) => {
            // Drop the id from the saved priority order as well, so a later
            // re-creation starts at the end of the chain.
            if let Some(mut config) = read_plugin_config(db, PRIORITY_PLUGIN_ID).await {
                if let Some(order) = config.get_mut("order").and_then(Value::as_array_mut) {
                    order.retain(|entry| entry.as_str() != Some(id.as_str()));
                    let _ =
                        sqlx::query("UPDATE plugin_installs SET config = $1 WHERE plugin_id = $2")
                            .bind(config.to_string())
                            .bind(PRIORITY_PLUGIN_ID)
                            .execute(db.pool())
                            .await;
                }
            }
            Json(serde_json::json!({ "status": "ok", "id": id })).into_response()
        }
        Err(e) => ApiError::from(resonance_db::DbError::Sqlx(e)).into_problem_response(),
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
    let _ = match native_auth(&state, &headers, "read").await {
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
    let providers: Vec<Box<dyn MetadataProvider>> =
        providers_for_query(&state.db, explicit_provider.as_deref()).await;
    let candidates = if explicit_provider.is_some() {
        let Some(provider) = providers.first() else {
            return Json(serde_json::json!({ "merged": null, "candidates": [] })).into_response();
        };
        // An explicitly pinned provider is an authoritative-source lookup:
        // match the work, not the tag copy. Scrobbled "title - romaji"
        // packaging ("ひとひら - Hitohira") halves title similarity
        // against the catalog form ("ひとひら"), so search and score the
        // shortest form.
        let track_query = resonance_plugin::short_title(&track);
        // The " - ..." tail is not only packaging: catalogs also spell
        // titles in romaji ("Hitohira"), so search and score both the
        // stripped work title and the tail spelling.
        let mut title_variants = vec![track_query.clone()];
        if let Some(tail) = track
            .split_once(" - ")
            .map(|(_, tail)| tail.trim().to_string())
            .filter(|tail| !tail.is_empty() && *tail != track_query)
        {
            title_variants.push(tail);
        }
        // Cross-script identity: catalogs credit Japanese domestic artists
        // in kanji ("秦 基博") while scrobbles use romaji ("Motohiro
        // Hata"). The alias set (Wikidata labels, cached a day) feeds both
        // a native-script formulation and alias-aware scoring — without it
        // neither the search nor the 0.5 gate can bridge scripts. Bounded
        // so a slow alias service never stalls the panel.
        let names = tokio::time::timeout(
            std::time::Duration::from_secs(4),
            resolver::artist_names(&artist),
        )
        .await
        .unwrap_or_default();
        let aliases = &names.all;
        // Extra formulations from the entity's own labels (both
        // directions): the Japanese label finds kanji-credited catalog
        // entries for romaji scrobbles, the English label the reverse.
        // Labels only — never free-form aliases like concert names.
        let mut formulations = vec![(artist.clone(), title_variants[0].clone())];
        for alt in names.ja_label.iter().chain(names.en_label.iter()) {
            let same = alt.trim().to_lowercase() == artist.trim().to_lowercase()
                || resolver::cjk_artist_match(alt, &artist);
            if same || formulations.iter().any(|(a, _)| a == alt) {
                continue;
            }
            // The kanji label pairs with every known title spelling; the
            // romaji artist already went out with the stripped title, and
            // suffix-aware scoring below covers a fully-romaji entry
            // surfacing under it.
            formulations.push((alt.clone(), title_variants[0].clone()));
            if resolver::has_cjk(alt) {
                for title in title_variants.iter().skip(1) {
                    formulations.push((alt.clone(), title.clone()));
                }
            }
        }
        let mut scored: Vec<resonance_plugin::Candidate> = Vec::new();
        let mut last_error = None;
        // Search in two phases: artist-qualified formulations first, then
        // title-only as a last resort. Full-text recall on CJK terms is
        // brittle across scripts — romaji artist terms never match
        // kanji-indexed credits and vice versa — while the bare title
        // still ranks the work. Scoring stays strict in both phases:
        // the artist must match the credit or a known alias.
        let mut phases: Vec<Vec<(String, String)>> = vec![formulations];
        phases.push(
            title_variants
                .iter()
                .map(|title| (String::new(), title.clone()))
                .collect(),
        );
        for (phase, formulations) in phases.into_iter().enumerate() {
            for (who, what) in formulations {
                let query = resonance_plugin::SearchQuery {
                    artist: who,
                    track: what,
                    album: album.clone(),
                    limit: 5,
                };
                match provider.search(&query).await {
                    Ok(hits) => {
                        scored.extend(hits.into_iter().filter_map(|mut c| {
                            // Score every known title spelling; the
                            // catalog may carry the romaji tail as the
                            // work title.
                            c.confidence = title_variants
                                .iter()
                                .map(|title| {
                                    resolver::confidence_with_aliases(
                                        &artist,
                                        aliases,
                                        title,
                                        album.as_deref(),
                                        None,
                                        &c,
                                    )
                                })
                                .fold(0.0f64, f64::max);
                            (c.confidence >= resolver::RESOLVE_THRESHOLD).then_some(c)
                        }));
                    }
                    Err(err) => last_error = Some(err),
                }
            }
            // A confident hit ends the hunt; the title-only fallback only
            // fires when qualified search found nothing passable.
            if !scored.is_empty() || phase > 0 {
                break;
            }
        }
        if scored.is_empty() {
            if let Some(err) = last_error {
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
            return Json(serde_json::json!({ "merged": null, "candidates": [] })).into_response();
        }
        scored.sort_by(|a, b| {
            b.confidence
                .partial_cmp(&a.confidence)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        scored.dedup_by(|a, b| {
            a.provider == b.provider && a.title == b.title && a.artist == b.artist
        });
        scored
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
    // No user data passes through here (provider pixels only), so
    // anonymous readers are welcome; present-but-invalid credentials
    // still fail rather than silently downgrading.
    if let Err(e) = optional_auth(&state, &headers, "read").await {
        return e;
    }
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
    let _ = match native_auth(&state, &headers, "read").await {
        Ok(u) => u,
        Err(e) => return e,
    };
    let Some(isrc) = q.get("isrc").cloned() else {
        return ApiError::BadRequest("isrc is required".into()).into_problem_response();
    };
    let chain: Vec<Box<dyn MetadataProvider>> =
        providers_for_query(&state.db, q.get("provider").map(String::as_str)).await;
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

    async fn test_db() -> resonance_db::db::Db {
        let db = resonance_db::db::Db::connect("sqlite::memory:")
            .await
            .unwrap();
        resonance_db::schema::setup_sqlite(&db).await.unwrap();
        db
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

    #[tokio::test]
    async fn provider_order_places_custom_ids_and_ignores_unknown_saved_ids() {
        let db = test_db().await;
        let config = serde_json::json!({ "manifest": MANIFEST, "name": "Example" });
        upsert_plugin(&db, &custom_plugin_id("acme"), true, &config)
            .await
            .unwrap();
        let priority = serde_json::json!({ "order": ["unknown", "deezer", "acme"] });
        upsert_plugin(&db, PRIORITY_PLUGIN_ID, true, &priority)
            .await
            .unwrap();

        let order = provider_order(&db).await;
        assert_eq!(order[0], "deezer");
        assert_eq!(order[1], "acme");
        assert!(!order.contains(&"unknown".to_string()));
        assert_eq!(order.len(), DEFAULT_PROVIDER_ORDER.len() + 1);
    }

    #[tokio::test]
    async fn public_providers_default_on_and_can_be_disabled() {
        let db = test_db().await;
        assert!(provider_enabled(&db, "deezer").await);
        assert!(!provider_enabled(&db, "tidal").await);
        upsert_plugin(
            &db,
            &builtin_plugin_id("deezer"),
            false,
            &serde_json::json!({}),
        )
        .await
        .unwrap();
        assert!(!provider_enabled(&db, "deezer").await);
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

    #[tokio::test]
    async fn custom_provider_enabled_state_tracks_the_stored_row() {
        let db = test_db().await;
        let config = serde_json::json!({ "manifest": MANIFEST, "name": "Example" });
        upsert_plugin(&db, &custom_plugin_id("acme"), true, &config)
            .await
            .unwrap();
        assert!(provider_configured(&db, "acme").await);
        assert!(provider_enabled(&db, "acme").await);
        upsert_plugin(&db, &custom_plugin_id("acme"), false, &config)
            .await
            .unwrap();
        assert!(!provider_enabled(&db, "acme").await);
    }
}
