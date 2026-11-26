//! Bring-your-own-key streaming catalog providers (SPEC §8.5).
//!
//! All three ship **disabled**: the operator supplies their own partner /
//! developer credentials via plugin config. We never bundle extracted app
//! secrets. Calls follow the operators' documented endpoints; exact filter
//! syntax must be re-verified against live docs (SPEC ⚠ verify).

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, sync::OnceLock, time::Duration};

use super::provider::{http_client, Candidate, MetadataProvider, ProviderError, SearchQuery};

type TidalCacheKey = (String, String, String);

static TIDAL_TOKEN_CACHE: OnceLock<
    tokio::sync::Mutex<HashMap<TidalCacheKey, (String, tokio::time::Instant)>>,
> = OnceLock::new();
static TIDAL_CATALOG_REQUEST: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();

/// Operator-supplied credentials live in plugin config (never in code).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CatalogCreds {
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub client_secret: Option<String>,
    /// TIDAL catalog access typically requires a token minted by the user
    /// authorization flow. Optional for integrations that use client credentials.
    #[serde(default)]
    pub refresh_token: Option<String>,
    /// Optional ISO-3166-1 alpha-2 storefront country code for TIDAL (defaults to `US`).
    #[serde(default)]
    pub country_code: Option<String>,
    /// Pre-generated Apple developer token (MusicKit JWT) or Qobuz app_id.
    #[serde(default)]
    pub api_token: Option<String>,
    #[serde(default)]
    pub app_secret: Option<String>,
}

impl CatalogCreds {
    fn tidal_parts(&self) -> Option<(&str, &str, Option<&str>, &str)> {
        let client_id = self
            .client_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        let client_secret = self
            .client_secret
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        let refresh_token = self
            .refresh_token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let country_code = self
            .country_code
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("US");
        Some((client_id, client_secret, refresh_token, country_code))
    }

    /// Whether the minimum TIDAL OAuth client credentials are present.
    pub fn tidal_configured(&self) -> bool {
        self.tidal_parts().is_some()
    }
}

fn disabled(name: &str) -> ProviderError {
    ProviderError::Disabled(
        name.into(),
        "operator credentials required; see plugin config".into(),
    )
}

fn tidal_cache_key(
    client_id: &str,
    client_secret: &str,
    refresh_token: Option<&str>,
) -> TidalCacheKey {
    (
        client_id.to_owned(),
        client_secret.to_owned(),
        refresh_token.unwrap_or_default().to_owned(),
    )
}

async fn invalidate_tidal_token(creds: &CatalogCreds) {
    let Some((client_id, client_secret, refresh_token, _)) = creds.tidal_parts() else {
        return;
    };
    let cache = TIDAL_TOKEN_CACHE.get_or_init(|| tokio::sync::Mutex::new(HashMap::new()));
    cache
        .lock()
        .await
        .remove(&tidal_cache_key(client_id, client_secret, refresh_token));
}

async fn tidal_access_token(creds: &CatalogCreds) -> Result<String, ProviderError> {
    let Some((client_id, client_secret, refresh_token, _)) = creds.tidal_parts() else {
        return Err(disabled("tidal"));
    };
    let key = tidal_cache_key(client_id, client_secret, refresh_token);
    let cache = TIDAL_TOKEN_CACHE.get_or_init(|| tokio::sync::Mutex::new(HashMap::new()));
    let mut cache = cache.lock().await;
    if let Some((token, expires_at)) = cache.get(&key) {
        if *expires_at > tokio::time::Instant::now() {
            return Ok(token.clone());
        }
    }
    let client = http_client();
    let request = client
        .post("https://auth.tidal.com/v1/oauth2/token")
        .basic_auth(client_id, Some(client_secret));
    let response = (if let Some(refresh_token) = refresh_token {
        request
            .form(&[
                ("client_id", client_id),
                ("refresh_token", refresh_token),
                ("grant_type", "refresh_token"),
                ("scope", "r_usr+w_usr+w_sub"),
            ])
            .send()
            .await
    } else {
        request
            .form(&[("grant_type", "client_credentials")])
            .send()
            .await
    })
    .map_err(|error| ProviderError::Http("tidal".into(), error.to_string()))?;
    if !response.status().is_success() {
        return Err(ProviderError::Http(
            "tidal".into(),
            format!("token request returned {}", response.status()),
        ));
    }
    let body: serde_json::Value = response
        .json()
        .await
        .map_err(|_| ProviderError::Parse("tidal".into()))?;
    let token = body
        .get("access_token")
        .and_then(|token| token.as_str())
        .map(str::to_owned)
        .ok_or_else(|| ProviderError::Parse("tidal".into()))?;
    let expires_in = body
        .get("expires_in")
        .and_then(|expires| expires.as_u64())
        .unwrap_or(3600)
        .saturating_sub(60)
        .max(1);
    cache.insert(
        key,
        (
            token.clone(),
            tokio::time::Instant::now() + Duration::from_secs(expires_in),
        ),
    );
    Ok(token)
}

fn is_json_api_resource(value: &serde_json::Value) -> bool {
    value.get("attributes").is_some() || value.get("type").and_then(|kind| kind.as_str()).is_some()
}

fn tidal_track_candidates(body: &serde_json::Value) -> Vec<Candidate> {
    let list_items = body
        .pointer("/data/items")
        .or_else(|| body.get("items"))
        .or_else(|| {
            body.get("data")
                .filter(|data| data.is_array())
                .filter(|data| {
                    data.as_array()
                        .and_then(|arr| arr.first())
                        .is_some_and(|first| !is_json_api_resource(first))
                })
        });
    if let Some(items) = list_items.and_then(|items| items.as_array()) {
        return items.iter().filter_map(tidal_v1_track_candidate).collect();
    }

    let included = body
        .get("included")
        .and_then(|value| value.as_array())
        .cloned()
        .unwrap_or_default();
    let data_tracks: Vec<&serde_json::Value> = match body.get("data") {
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .filter(|resource| {
                resource
                    .get("type")
                    .and_then(|kind| kind.as_str())
                    .is_none_or(|kind| kind.eq_ignore_ascii_case("tracks"))
                    && resource.get("attributes").is_some()
            })
            .collect(),
        Some(item)
            if item
                .get("type")
                .and_then(|kind| kind.as_str())
                .is_some_and(|kind| kind.eq_ignore_ascii_case("tracks"))
                && item.get("attributes").is_some() =>
        {
            vec![item]
        }
        _ => Vec::new(),
    };
    let tracks: Vec<&serde_json::Value> = if !data_tracks.is_empty() {
        data_tracks
    } else {
        included
            .iter()
            .filter(|resource| {
                resource
                    .get("type")
                    .and_then(|kind| kind.as_str())
                    .is_some_and(|kind| kind.eq_ignore_ascii_case("tracks"))
            })
            .collect()
    };
    let resources: std::collections::HashMap<(String, &str), &serde_json::Value> = included
        .iter()
        .filter_map(|resource| {
            let kind = resource.get("type")?.as_str()?.to_ascii_lowercase();
            let id = resource.get("id")?.as_str()?;
            Some(((kind, id), resource))
        })
        .collect();
    tracks
        .into_iter()
        .filter_map(|track| {
            let attributes = track.get("attributes")?;
            let title = attributes.get("title")?.as_str()?.trim();
            if title.is_empty() {
                return None;
            }
            let related_name = |relationship: &str| {
                let rel_item = track.pointer(&format!("/relationships/{relationship}/data/0"))?;
                let id = rel_item.get("id")?.as_str()?;
                let kind = rel_item
                    .get("type")
                    .and_then(|t| t.as_str())
                    .unwrap_or(relationship)
                    .to_ascii_lowercase();
                resources
                    .get(&(kind, id))
                    .and_then(|resource| {
                        resource
                            .pointer("/attributes/name")
                            .or_else(|| resource.pointer("/attributes/title"))
                    })
                    .and_then(|name| name.as_str())
                    .map(str::to_owned)
            };
            let mut ids = std::collections::HashMap::new();
            if let Some(isrc) = attributes.get("isrc").and_then(|value| value.as_str()) {
                if !isrc.is_empty() {
                    ids.insert("isrc".into(), isrc.to_owned());
                }
            }
            if let Some(id) = track.get("id").and_then(|value| value.as_str()) {
                ids.insert("tidal".into(), id.to_owned());
            }
            let duration_ms = attributes
                .get("duration")
                .and_then(|value| value.as_u64())
                .map(|seconds| seconds * 1000)
                .or_else(|| {
                    attributes
                        .get("duration")
                        .and_then(|value| value.as_str())
                        .and_then(parse_iso_duration_ms)
                });
            Some(Candidate {
                provider: "tidal".into(),
                title: title.to_owned(),
                artist: related_name("artists").unwrap_or_default(),
                album: related_name("albums"),
                duration_ms,
                ids,
                attribution: Some("Metadata from TIDAL".into()),
                ..Default::default()
            })
        })
        .collect()
}

fn tidal_v1_track_candidate(track: &serde_json::Value) -> Option<Candidate> {
    let title = track.get("title")?.as_str()?.trim();
    if title.is_empty() {
        return None;
    }
    let artist = track
        .pointer("/artist/name")
        .and_then(|value| value.as_str())
        .or_else(|| {
            track
                .pointer("/artists/0/name")
                .and_then(|value| value.as_str())
        })
        .unwrap_or_default()
        .to_owned();
    let mut ids = std::collections::HashMap::new();
    if let Some(isrc) = track
        .get("isrc")
        .and_then(|value| value.as_str())
        .filter(|isrc| !isrc.is_empty())
    {
        ids.insert("isrc".into(), isrc.to_owned());
    }
    if let Some(id) = track.get("id") {
        if let Some(id) = id.as_str() {
            ids.insert("tidal".into(), id.to_owned());
        } else if id.is_number() {
            ids.insert("tidal".into(), id.to_string());
        }
    }
    Some(Candidate {
        provider: "tidal".into(),
        title: title.to_owned(),
        artist,
        album: track
            .pointer("/album/title")
            .and_then(|value| value.as_str())
            .map(str::to_owned),
        duration_ms: track
            .get("duration")
            .and_then(|value| value.as_u64())
            .map(|seconds| seconds.saturating_mul(1000)),
        ids,
        attribution: Some("Metadata from TIDAL".into()),
        ..Default::default()
    })
}

fn parse_iso_duration_ms(value: &str) -> Option<u64> {
    let value = value.strip_prefix("PT")?;
    let mut number = String::new();
    let mut seconds = 0.0;
    for character in value.chars() {
        if character.is_ascii_digit() || character == '.' {
            number.push(character);
            continue;
        }
        let amount: f64 = number.parse().ok()?;
        match character {
            'H' => seconds += amount * 3600.0,
            'M' => seconds += amount * 60.0,
            'S' => seconds += amount,
            _ => return None,
        }
        number.clear();
    }
    if number.is_empty() {
        Some((seconds * 1000.0).round() as u64)
    } else {
        None
    }
}

/// TIDAL catalog metadata via its official v2 JSON:API (`openapi.tidal.com/v2`)
/// and v1 catalog endpoints (`api.tidal.com/v1`).
pub struct Tidal {
    pub creds: Option<CatalogCreds>,
}

async fn tidal_get_json(
    creds: &CatalogCreds,
    url: reqwest::Url,
    query: &[(&str, &str)],
    accept: Option<&str>,
) -> Result<serde_json::Value, ProviderError> {
    let mut retried = false;
    loop {
        let token = tidal_access_token(creds).await?;
        let _request_guard = TIDAL_CATALOG_REQUEST
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let mut req = http_client()
            .get(url.clone())
            .query(query)
            .bearer_auth(token);
        if let Some(accept) = accept {
            req = req.header(reqwest::header::ACCEPT, accept);
        }
        let response = req
            .send()
            .await
            .map_err(|error| ProviderError::Http("tidal".into(), error.to_string()))?;
        if response.status() == reqwest::StatusCode::UNAUTHORIZED && !retried {
            retried = true;
            drop(_request_guard);
            invalidate_tidal_token(creds).await;
            continue;
        }
        if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(ProviderError::RateLimited("tidal".into()));
        }
        if !response.status().is_success() {
            return Err(ProviderError::Http(
                "tidal".into(),
                format!("{} returned {}", url.path(), response.status()),
            ));
        }
        return response
            .json()
            .await
            .map_err(|_| ProviderError::Parse("tidal".into()));
    }
}

#[async_trait]
impl MetadataProvider for Tidal {
    fn id(&self) -> &str {
        "tidal"
    }

    async fn search(&self, query: &SearchQuery) -> Result<Vec<Candidate>, ProviderError> {
        let Some(creds) = self.creds.as_ref() else {
            return Err(disabled(self.id()));
        };
        let Some((_, _, refresh_token, country_code)) = creds.tidal_parts() else {
            return Err(disabled(self.id()));
        };
        let search_term = format!("{} {}", query.artist.trim(), query.track.trim())
            .trim()
            .to_string();
        if search_term.is_empty() {
            return Ok(Vec::new());
        }

        let v2_search_url = reqwest::Url::parse("https://openapi.tidal.com/v2/searchResults")
            .map_err(|e| ProviderError::Http(self.id().into(), e.to_string()))?;
        let v1_url = reqwest::Url::parse("https://api.tidal.com/v1/search/tracks")
            .map_err(|e| ProviderError::Http(self.id().into(), e.to_string()))?;

        let run_v2 = || async {
            let body = match tidal_get_json(
                creds,
                v2_search_url.clone(),
                &[
                    ("filter[query]", search_term.as_str()),
                    ("countryCode", country_code),
                    ("include", "tracks"),
                    ("include", "tracks.artists"),
                    ("include", "tracks.albums"),
                ],
                Some("application/vnd.api+json"),
            )
            .await
            {
                Ok(body) => body,
                Err(_) => {
                    tidal_get_json(
                        creds,
                        v2_search_url.clone(),
                        &[
                            ("filter[query]", search_term.as_str()),
                            ("countryCode", country_code),
                            ("include", "tracks"),
                        ],
                        Some("application/vnd.api+json"),
                    )
                    .await?
                }
            };
            let mut candidates = tidal_track_candidates(&body);
            let needs_enrichment = candidates
                .iter()
                .any(|c| c.artist.is_empty() || !c.ids.contains_key("isrc"));
            if needs_enrichment {
                let ids: Vec<String> = candidates
                    .iter()
                    .filter_map(|c| c.ids.get("tidal").cloned())
                    .take(20)
                    .collect();
                if !ids.is_empty() {
                    if let Ok(tracks_url) =
                        reqwest::Url::parse("https://openapi.tidal.com/v2/tracks")
                    {
                        let mut params: Vec<(&str, &str)> =
                            ids.iter().map(|id| ("filter[id]", id.as_str())).collect();
                        params.push(("countryCode", country_code));
                        params.push(("include", "artists"));
                        params.push(("include", "albums"));
                        if let Ok(enriched_body) = tidal_get_json(
                            creds,
                            tracks_url,
                            &params,
                            Some("application/vnd.api+json"),
                        )
                        .await
                        {
                            let enriched = tidal_track_candidates(&enriched_body);
                            if !enriched.is_empty() {
                                candidates = enriched;
                            }
                        }
                    }
                }
            }
            Ok::<_, ProviderError>(candidates)
        };
        let run_v1 = || async {
            let body = tidal_get_json(
                creds,
                v1_url.clone(),
                &[
                    ("query", search_term.as_str()),
                    ("countryCode", country_code),
                    ("limit", "10"),
                    ("offset", "0"),
                ],
                None,
            )
            .await?;
            Ok::<_, ProviderError>(tidal_track_candidates(&body))
        };

        if refresh_token.is_some() {
            match run_v1().await {
                Ok(hits) => Ok(hits),
                Err(_) => run_v2().await,
            }
        } else {
            run_v2().await
        }
    }

    async fn lookup_isrc(&self, isrc: &str) -> Result<Vec<Candidate>, ProviderError> {
        let Some(creds) = self.creds.as_ref() else {
            return Err(disabled(self.id()));
        };
        let Some((_, _, refresh_token, country_code)) = creds.tidal_parts() else {
            return Err(disabled(self.id()));
        };
        let isrc = isrc.trim().to_ascii_uppercase();
        if isrc.is_empty() {
            return Ok(Vec::new());
        }

        let v2_url = reqwest::Url::parse("https://openapi.tidal.com/v2/tracks")
            .map_err(|e| ProviderError::Http(self.id().into(), e.to_string()))?;
        let v1_url = reqwest::Url::parse("https://api.tidal.com/v1/tracks")
            .map_err(|e| ProviderError::Http(self.id().into(), e.to_string()))?;

        let run_v2 = || async {
            let body = tidal_get_json(
                creds,
                v2_url.clone(),
                &[
                    ("filter[isrc]", isrc.as_str()),
                    ("countryCode", country_code),
                    ("include", "artists"),
                    ("include", "albums"),
                ],
                Some("application/vnd.api+json"),
            )
            .await?;
            Ok::<_, ProviderError>(tidal_track_candidates(&body))
        };
        let run_v1 = || async {
            let body = tidal_get_json(
                creds,
                v1_url.clone(),
                &[
                    ("isrc", isrc.as_str()),
                    ("countryCode", country_code),
                    ("limit", "10"),
                    ("offset", "0"),
                ],
                None,
            )
            .await?;
            Ok::<_, ProviderError>(tidal_track_candidates(&body))
        };

        if refresh_token.is_some() {
            match run_v1().await {
                Ok(hits) => Ok(hits),
                Err(_) => run_v2().await,
            }
        } else {
            run_v2().await
        }
    }
}

/// Qobuz REST API v0.2 (partner-only: apply to Qobuz for app_id/secret).
pub struct Qobuz {
    pub creds: Option<CatalogCreds>,
}

#[async_trait]
impl MetadataProvider for Qobuz {
    fn id(&self) -> &str {
        "qobuz"
    }

    async fn search(&self, _query: &SearchQuery) -> Result<Vec<Candidate>, ProviderError> {
        let Some(_creds) = self.creds.as_ref().filter(|c| c.api_token.is_some()) else {
            return Err(disabled(self.id()));
        };
        Err(ProviderError::Parse(
            "qobuz search shape unverified against live docs; provider stays passive".into(),
        ))
    }
}

/// Apple Music catalog (storefront-scoped; operator developer token).
pub struct AppleMusic {
    pub creds: Option<CatalogCreds>,
    pub storefront: String,
}

#[async_trait]
impl MetadataProvider for AppleMusic {
    fn id(&self) -> &str {
        "apple"
    }

    async fn search(&self, query: &SearchQuery) -> Result<Vec<Candidate>, ProviderError> {
        let Some(creds) = self.creds.as_ref().filter(|c| c.api_token.is_some()) else {
            return Err(disabled(self.id()));
        };
        let token = creds.api_token.as_deref().unwrap_or("");
        let term = format!("{} {}", query.artist, query.track);
        let url = format!(
            "https://amp-api.music.apple.com/v1/catalog/{}/search?term={}&types=songs&limit={}",
            self.storefront,
            term.replace(' ', "+"),
            query.limit.min(10)
        );
        let body: serde_json::Value = http_client()
            .get(&url)
            .bearer_auth(token)
            .header("Origin", "https://resonance.local")
            .send()
            .await
            .map_err(|e| ProviderError::Http(self.id().into(), e.to_string()))?
            .json()
            .await
            .map_err(|_| ProviderError::Parse(self.id().into()))?;
        let mut out = Vec::new();
        let songs = body
            .pointer("/results/songs/data")
            .and_then(|d| d.as_array());
        for s in songs.into_iter().flatten().take(10) {
            let attr = match s.get("attributes") {
                Some(a) => a,
                None => continue,
            };
            let title = attr
                .get("name")
                .and_then(|n| n.as_str())
                .unwrap_or("")
                .to_string();
            if title.is_empty() {
                continue;
            }
            out.push(Candidate {
                provider: self.id().into(),
                title,
                artist: attr
                    .get("artistName")
                    .and_then(|n| n.as_str())
                    .unwrap_or("")
                    .to_string(),
                album: attr
                    .get("albumName")
                    .and_then(|n| n.as_str())
                    .map(|x| x.to_string()),
                duration_ms: attr.get("durationInMillis").and_then(|d| d.as_u64()),
                ids: s
                    .get("id")
                    .and_then(|i| i.as_str())
                    .map(|i| {
                        std::collections::HashMap::from([("apple".to_string(), i.to_string())])
                    })
                    .unwrap_or_default(),
                attribution: Some("Data from Apple Music".to_string()),
                ..Default::default()
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tidal_search_results_include_isrc_and_related_names() {
        let value = serde_json::json!({
            "included": [
                {
                    "id": "track-1",
                    "type": "tracks",
                    "attributes": { "title": "Example", "isrc": "USABC1234567", "duration": "PT3M12S" },
                    "relationships": {
                        "artists": { "data": [{ "id": "artist-1" }] },
                        "albums": { "data": [{ "id": "album-1" }] }
                    }
                },
                { "id": "artist-1", "type": "artists", "attributes": { "name": "Example Artist" } },
                { "id": "album-1", "type": "albums", "attributes": { "name": "Example Album" } }
            ]
        });
        let tracks = tidal_track_candidates(&value);

        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].artist, "Example Artist");
        assert_eq!(tracks[0].album.as_deref(), Some("Example Album"));
        assert_eq!(
            tracks[0].ids.get("isrc").map(String::as_str),
            Some("USABC1234567")
        );
        assert_eq!(tracks[0].duration_ms, Some(192_000));
    }

    #[test]
    fn tidal_v1_catalog_items_parse_isrc_and_details() {
        let value = serde_json::json!({
            "limit": 25,
            "offset": 0,
            "totalNumberOfItems": 1,
            "items": [{
                "id": 427520487,
                "title": "Azizam",
                "duration": 162,
                "isrc": "GBAHS2500081",
                "artist": { "id": 3995478, "name": "Ed Sheeran" },
                "album": { "id": 427520486, "title": "Azizam" }
            }]
        });
        let tracks = tidal_track_candidates(&value);

        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].title, "Azizam");
        assert_eq!(tracks[0].artist, "Ed Sheeran");
        assert_eq!(tracks[0].album.as_deref(), Some("Azizam"));
        assert_eq!(tracks[0].duration_ms, Some(162_000));
        assert_eq!(
            tracks[0].ids.get("isrc").map(String::as_str),
            Some("GBAHS2500081")
        );
        assert_eq!(
            tracks[0].ids.get("tidal").map(String::as_str),
            Some("427520487")
        );
    }

    #[test]
    fn tidal_v2_data_array_with_included_artists_and_albums() {
        let value = serde_json::json!({
            "data": [{
                "id": "999",
                "type": "tracks",
                "attributes": { "title": "Midnight", "isrc": "USXYZ9876543", "duration": "PT2M30S" },
                "relationships": {
                    "artists": { "data": [{ "id": "42", "type": "artists" }] },
                    "albums": { "data": [{ "id": "42", "type": "albums" }] }
                }
            }],
            "included": [
                { "id": "42", "type": "artists", "attributes": { "name": "The Artist" } },
                { "id": "42", "type": "albums", "attributes": { "title": "The Album" } }
            ]
        });
        let tracks = tidal_track_candidates(&value);

        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].title, "Midnight");
        assert_eq!(tracks[0].artist, "The Artist");
        assert_eq!(tracks[0].album.as_deref(), Some("The Album"));
        assert_eq!(tracks[0].duration_ms, Some(150_000));
        assert_eq!(
            tracks[0].ids.get("isrc").map(String::as_str),
            Some("USXYZ9876543")
        );
        assert_eq!(tracks[0].ids.get("tidal").map(String::as_str), Some("999"));
    }

    #[test]
    fn tidal_configured_rejects_empty_and_whitespace_creds() {
        let empty = CatalogCreds {
            client_id: Some("  ".into()),
            client_secret: Some("secret".into()),
            ..Default::default()
        };
        assert!(!empty.tidal_configured());

        let valid = CatalogCreds {
            client_id: Some("cid".into()),
            client_secret: Some("csec".into()),
            ..Default::default()
        };
        assert!(valid.tidal_configured());
    }

    #[test]
    fn tidal_iso_duration_parser_handles_minutes_and_seconds() {
        assert_eq!(parse_iso_duration_ms("PT4M5.5S"), Some(245_500));
        assert_eq!(parse_iso_duration_ms("invalid"), None);
    }

    #[tokio::test]
    async fn gated_providers_are_disabled_without_creds() {
        let q = SearchQuery {
            artist: "a".into(),
            track: "t".into(),
            album: None,
            limit: 5,
        };
        assert!(matches!(
            Tidal { creds: None }.search(&q).await,
            Err(ProviderError::Disabled(..))
        ));
        assert!(matches!(
            Qobuz { creds: None }.search(&q).await,
            Err(ProviderError::Disabled(..))
        ));
        assert!(matches!(
            AppleMusic {
                creds: None,
                storefront: "us".into()
            }
            .search(&q)
            .await,
            Err(ProviderError::Disabled(..))
        ));
    }
}
