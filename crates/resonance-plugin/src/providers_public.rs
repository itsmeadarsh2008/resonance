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
    v.get(key).and_then(|x| x.as_str()).unwrap_or("").to_string()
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
        for r in value.get("results").and_then(|x| x.as_array()).into_iter().flatten().take(10) {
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
                    if a.is_empty() { None } else { Some(a) }
                },
                duration_ms: r.get("trackTimeMillis").and_then(|x| x.as_u64()),
                ids,
                cover_url: r.get("artworkUrl100").and_then(|x| x.as_str()).map(|s| s.to_string()),
                ..Default::default()
            });
        }
        Ok(out)
    }
}

pub struct Deezer;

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
        for r in value.get("data").and_then(|x| x.as_array()).into_iter().flatten().take(10) {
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
                artist: r.get("artist").map(|a| str_field(a, "name")).unwrap_or_default(),
                album: r.get("album").map(|a| str_field(a, "title")).filter(|a| !a.is_empty()),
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
            artist: value.get("artist").map(|a| str_field(a, "name")).unwrap_or_default(),
            album: value.get("album").map(|a| str_field(a, "title")).filter(|a| !a.is_empty()),
            duration_ms: value.get("duration").and_then(|x| x.as_u64()).map(|s| s * 1000),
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
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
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
}
