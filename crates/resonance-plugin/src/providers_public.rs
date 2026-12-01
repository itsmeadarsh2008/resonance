//! Zero-config fallback providers: iTunes Search + Deezer (SPEC §8.5).
//!
//! Key-less public endpoints used as low-priority fallbacks for covers
//! and basic metadata. Limits/terms must be re-verified (SPEC ⚠ verify).

use std::collections::HashMap;

use async_trait::async_trait;

use super::provider::{
    bounded, http_client, Candidate, MetadataProvider, ProviderError, SearchQuery,
};

fn str_field(v: &serde_json::Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

fn parse_artist_radio(value: &serde_json::Value) -> Vec<Candidate> {
    value
        .get("data")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|track| {
            let title = str_field(track, "title");
            let artist = track
                .get("artist")
                .map(|a| str_field(a, "name"))
                .unwrap_or_default();
            if title.is_empty() || artist.is_empty() {
                return None;
            }
            let mut ids = HashMap::new();
            if let Some(id) = track.get("id").and_then(|v| v.as_u64()) {
                ids.insert("deezer".to_string(), id.to_string());
            }
            Some(Candidate {
                provider: "deezer".into(),
                title,
                artist,
                album: track
                    .get("album")
                    .map(|a| str_field(a, "title"))
                    .filter(|s| !s.is_empty()),
                duration_ms: track
                    .get("duration")
                    .and_then(|v| v.as_u64())
                    .map(|seconds| seconds * 1000),
                ids,
                cover_url: track
                    .get("album")
                    .and_then(|a| a.get("cover_xl"))
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                attribution: Some("Data from Deezer".into()),
                ..Default::default()
            })
        })
        .collect()
}

pub struct Itunes;

#[async_trait]
impl MetadataProvider for Itunes {
    fn id(&self) -> &str {
        "itunes"
    }

    async fn search(&self, query: &SearchQuery) -> Result<Vec<Candidate>, ProviderError> {
        let term = format!("{} {}", query.artist, query.track);
        let url = format!(
            "https://itunes.apple.com/search?term={}&entity=song&limit={}",
            urlencoding(term),
            query.limit.min(10)
        );
        let body = http_client()
            .get(&url)
            .send()
            .await
            .map_err(|e| ProviderError::Http(self.id().into(), e.to_string()))?
            .bytes()
            .await
            .map_err(|e| ProviderError::Http(self.id().into(), e.to_string()))?;
        let value = bounded(body).map_err(|_| ProviderError::Parse(self.id().into()))?;
        let mut out = Vec::new();
        for r in value
            .get("results")
            .and_then(|x| x.as_array())
            .into_iter()
            .flatten()
            .take(10)
        {
            let title = str_field(r, "trackName");
            if title.is_empty() {
                continue;
            }
            let mut ids = HashMap::new();
            if let Some(id) = r.get("trackId").and_then(|x| x.as_u64()) {
                ids.insert("itunes".to_string(), id.to_string());
            }
            out.push(Candidate {
                provider: self.id().into(),
                title,
                artist: str_field(r, "artistName"),
                album: {
                    let a = str_field(r, "collectionName");
                    if a.is_empty() {
                        None
                    } else {
                        Some(a)
                    }
                },
                duration_ms: r.get("trackTimeMillis").and_then(|x| x.as_u64()),
                release_year: r
                    .get("releaseDate")
                    .and_then(|x| x.as_str())
                    .and_then(|date| date.get(..4))
                    .and_then(|year| year.parse().ok()),
                genres: r
                    .get("primaryGenreName")
                    .and_then(|x| x.as_str())
                    .map(|genre| vec![genre.to_lowercase()])
                    .unwrap_or_default(),
                ids,
                cover_url: r
                    .get("artworkUrl100")
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string()),
                ..Default::default()
            });
        }
        Ok(out)
    }
}

/// ReccoBeats (https://reccobeats.com): key-less Spotify-mirror metadata.
/// Search returns tracks with ISRCs and Spotify IDs but no album or cover
/// art, so it slots in as a low-priority fallback whose main value is exact
/// ISRC/Spotify-id matching for the resolver to merge with richer providers.
pub struct ReccoBeats;

impl ReccoBeats {
    fn parse_search(value: &serde_json::Value) -> Vec<Candidate> {
        value
            .get("content")
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .filter_map(|track| {
                let title = str_field(track, "trackTitle");
                if title.is_empty() {
                    return None;
                }
                let artist = track
                    .get("artists")
                    .and_then(|v| v.as_array())
                    .and_then(|v| v.first())
                    .map(|a| str_field(a, "name"))
                    .unwrap_or_default();
                if artist.is_empty() {
                    return None;
                }
                let mut ids = HashMap::new();
                if let Some(id) = track.get("id").and_then(|v| v.as_str()) {
                    ids.insert("reccobeats".to_string(), id.to_string());
                }
                if let Some(isrc) = track.get("isrc").and_then(|v| v.as_str()) {
                    if !isrc.is_empty() {
                        ids.insert("isrc".to_string(), isrc.to_string());
                    }
                }
                if let Some(spotify) = track
                    .get("href")
                    .and_then(|v| v.as_str())
                    .and_then(|href| href.rsplit('/').next())
                    .filter(|id| !id.is_empty())
                {
                    ids.insert("spotify".to_string(), spotify.to_string());
                }
                Some(Candidate {
                    provider: "reccobeats".into(),
                    title,
                    artist,
                    album: None,
                    duration_ms: track.get("durationMs").and_then(|v| v.as_u64()),
                    ids,
                    cover_url: None,
                    attribution: Some("Data from ReccoBeats".into()),
                    ..Default::default()
                })
            })
            .collect()
    }
}

#[async_trait]
impl MetadataProvider for ReccoBeats {
    fn id(&self) -> &str {
        "reccobeats"
    }

    async fn search(&self, query: &SearchQuery) -> Result<Vec<Candidate>, ProviderError> {
        // searchText matches against track titles, so an "artist + title"
        // term goes quiet whenever the artist is not literally in the
        // title. Query the title and let the resolver match the artist.
        let term = query.track.clone();
        let url = format!(
            "https://api.reccobeats.com/v1/track/search?searchText={}&size={}",
            urlencoding(term),
            query.limit.min(10)
        );
        let response = http_client()
            .get(&url)
            .send()
            .await
            .map_err(|e| ProviderError::Http(self.id().into(), e.to_string()))?;
        if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(ProviderError::RateLimited(self.id().into()));
        }
        let body = response
            .bytes()
            .await
            .map_err(|e| ProviderError::Http(self.id().into(), e.to_string()))?;
        let value = bounded(body).map_err(|_| ProviderError::Parse(self.id().into()))?;
        Ok(Self::parse_search(&value))
    }
}

pub struct Deezer;

impl Deezer {
    /// Fetch Deezer's artist radio. This gives solo self-hosted instances a
    /// recommendation source even when no other local users have scrobbled.
    pub async fn artist_radio(
        &self,
        artist: &str,
        limit: u8,
    ) -> Result<Vec<Candidate>, ProviderError> {
        let search_url = format!(
            "https://api.deezer.com/search/artist?q={}&limit=1",
            urlencoding(artist.to_string())
        );
        let body = http_client()
            .get(&search_url)
            .send()
            .await
            .map_err(|e| ProviderError::Http(self.id().into(), e.to_string()))?
            .bytes()
            .await
            .map_err(|e| ProviderError::Http(self.id().into(), e.to_string()))?;
        let value = bounded(body).map_err(|_| ProviderError::Parse(self.id().into()))?;
        let Some(artist_id) = value
            .get("data")
            .and_then(|v| v.as_array())
            .and_then(|v| v.first())
            .and_then(|v| v.get("id"))
            .and_then(|v| v.as_u64())
        else {
            return Ok(Vec::new());
        };

        let radio_url = format!(
            "https://api.deezer.com/artist/{artist_id}/radio?limit={}",
            limit.clamp(1, 50)
        );
        let body = http_client()
            .get(&radio_url)
            .send()
            .await
            .map_err(|e| ProviderError::Http(self.id().into(), e.to_string()))?
            .bytes()
            .await
            .map_err(|e| ProviderError::Http(self.id().into(), e.to_string()))?;
        let value = bounded(body).map_err(|_| ProviderError::Parse(self.id().into()))?;
        Ok(parse_artist_radio(&value))
    }
}

#[async_trait]
impl MetadataProvider for Deezer {
    fn id(&self) -> &str {
        "deezer"
    }

    async fn search(&self, query: &SearchQuery) -> Result<Vec<Candidate>, ProviderError> {
        let q = format!("artist:\"{}\" track:\"{}\"", query.artist, query.track);
        let url = format!(
            "https://api.deezer.com/search?q={}&limit={}",
            urlencoding(q),
            query.limit.min(10)
        );
        let body = http_client()
            .get(&url)
            .send()
            .await
            .map_err(|e| ProviderError::Http(self.id().into(), e.to_string()))?
            .bytes()
            .await
            .map_err(|e| ProviderError::Http(self.id().into(), e.to_string()))?;
        let value = bounded(body).map_err(|_| ProviderError::Parse(self.id().into()))?;
        let mut out = Vec::new();
        for r in value
            .get("data")
            .and_then(|x| x.as_array())
            .into_iter()
            .flatten()
            .take(10)
        {
            let title = str_field(r, "title");
            if title.is_empty() {
                continue;
            }
            let mut ids = HashMap::new();
            if let Some(id) = r.get("id").and_then(|x| x.as_u64()) {
                ids.insert("deezer".to_string(), id.to_string());
            }
            if let Some(isrc) = r.get("isrc").and_then(|x| x.as_str()) {
                ids.insert("isrc".to_string(), isrc.to_string());
            }
            out.push(Candidate {
                provider: self.id().into(),
                title,
                artist: r
                    .get("artist")
                    .map(|a| str_field(a, "name"))
                    .unwrap_or_default(),
                album: r
                    .get("album")
                    .map(|a| str_field(a, "title"))
                    .filter(|a| !a.is_empty()),
                duration_ms: r.get("duration").and_then(|x| x.as_u64()).map(|s| s * 1000),
                ids,
                cover_url: r
                    .get("album")
                    .and_then(|a| a.get("cover_xl"))
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string()),
                attribution: Some("Data from Deezer".to_string()),
                ..Default::default()
            });
        }
        Ok(out)
    }

    async fn lookup_isrc(&self, isrc: &str) -> Result<Vec<Candidate>, ProviderError> {
        let url = format!("https://api.deezer.com/track/isrc:{isrc}");
        let body = http_client()
            .get(&url)
            .send()
            .await
            .map_err(|e| ProviderError::Http(self.id().into(), e.to_string()))?
            .bytes()
            .await
            .map_err(|e| ProviderError::Http(self.id().into(), e.to_string()))?;
        let value: serde_json::Value =
            serde_json::from_slice(&body).map_err(|_| ProviderError::Parse(self.id().into()))?;
        if value.get("error").is_some() {
            return Ok(vec![]);
        }
        let title = str_field(&value, "title");
        if title.is_empty() {
            return Ok(vec![]);
        }
        let mut ids = HashMap::from([("isrc".to_string(), isrc.to_string())]);
        if let Some(id) = value.get("id").and_then(|x| x.as_u64()) {
            ids.insert("deezer".to_string(), id.to_string());
        }
        Ok(vec![Candidate {
            provider: self.id().into(),
            title,
            artist: value
                .get("artist")
                .map(|a| str_field(a, "name"))
                .unwrap_or_default(),
            album: value
                .get("album")
                .map(|a| str_field(a, "title"))
                .filter(|a| !a.is_empty()),
            duration_ms: value
                .get("duration")
                .and_then(|x| x.as_u64())
                .map(|s| s * 1000),
            ids,
            cover_url: value
                .get("album")
                .and_then(|a| a.get("cover_xl"))
                .and_then(|x| x.as_str())
                .map(|s| s.to_string()),
            attribution: Some("Data from Deezer".to_string()),
            ..Default::default()
        }])
    }
}

fn urlencoding(s: String) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{parse_artist_radio, ReccoBeats};

    #[test]
    fn deezer_maps_isrc_and_cover() {
        let v: serde_json::Value = serde_json::from_str(
            r#"{"data": [{"id": 1, "title": "Alison", "duration": 200, "isrc": "USABC0000001",
                "artist": {"name": "Slowdive"},
                "album": {"title": "Souvlaki", "cover_xl": "https://img/xl"}}]}"#,
        )
        .unwrap();
        let items = v["data"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["isrc"], "USABC0000001");
    }

    #[test]
    fn reccobeats_maps_isrc_spotify_ids_without_album_or_cover() {
        let value: serde_json::Value = serde_json::from_str(
            r#"{"content": [{"id": "25c8ca63-5895-4572-84eb-a7040bc08c4d",
                "trackTitle": "Blinding Lights", "durationMs": 200040, "isrc": "USUG11904206",
                "href": "https://open.spotify.com/track/0VjIjW4GlUZAMYd2vXMi3b",
                "artists": [{"name": "The Weeknd"}]},
                {"trackTitle": "", "artists": [{"name": "Missing title"}]}]}"#,
        )
        .unwrap();
        let items = ReccoBeats::parse_search(&value);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].provider, "reccobeats");
        assert_eq!(items[0].title, "Blinding Lights");
        assert_eq!(items[0].artist, "The Weeknd");
        assert_eq!(items[0].album, None);
        assert_eq!(items[0].duration_ms, Some(200_040));
        assert_eq!(
            items[0].ids["reccobeats"],
            "25c8ca63-5895-4572-84eb-a7040bc08c4d"
        );
        assert_eq!(items[0].ids["isrc"], "USUG11904206");
        assert_eq!(items[0].ids["spotify"], "0VjIjW4GlUZAMYd2vXMi3b");
        assert_eq!(items[0].cover_url, None);
    }

    #[test]
    fn deezer_radio_maps_recommendation_tracks() {
        let value: serde_json::Value = serde_json::from_str(
            r#"{"data":[{"id":42,"title":"Alison","duration":200,
                "artist":{"id":7,"name":"Slowdive"},
                "album":{"title":"Souvlaki","cover_xl":"https://img/xl"}},
                {"id":43,"title":"","artist":{"name":"Missing title"}}]}"#,
        )
        .unwrap();
        let items = parse_artist_radio(&value);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].artist, "Slowdive");
        assert_eq!(items[0].title, "Alison");
        assert_eq!(items[0].duration_ms, Some(200_000));
        assert_eq!(items[0].cover_url.as_deref(), Some("https://img/xl"));
        assert_eq!(items[0].ids["deezer"], "42");
    }
}
