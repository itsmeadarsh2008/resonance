//! MusicBrainz provider: canonical IDs (SPEC §8.5).
//!
//! Public server ≈1 req/s with a descriptive User-Agent; busy instances
//! should point at a local mirror via `base_url`.

use std::collections::HashMap;

use async_trait::async_trait;

use super::provider::{
    bounded, http_client, Candidate, MetadataProvider, ProviderError, SearchQuery,
};

pub struct MusicBrainz {
    pub base_url: String,
}

impl Default for MusicBrainz {
    fn default() -> Self {
        Self {
            base_url: "https://musicbrainz.org".into(),
        }
    }
}

impl MusicBrainz {
    fn parse(provider: &str, value: &serde_json::Value) -> Vec<Candidate> {
        let mut out = Vec::new();
        let recs = value.get("recordings").and_then(|r| r.as_array());
        for rec in recs.into_iter().flatten().take(10) {
            let title = rec
                .get("title")
                .and_then(|t| t.as_str())
                .unwrap_or("")
                .to_string();
            let artist = rec
                .get("artist-credit")
                .and_then(|c| c.as_array())
                .and_then(|c| c.first())
                .and_then(|c| c.get("name"))
                .and_then(|n| n.as_str())
                .unwrap_or("")
                .to_string();
            let album = rec
                .get("releases")
                .and_then(|r| r.as_array())
                .and_then(|r| r.first())
                .and_then(|r| r.get("title"))
                .and_then(|t| t.as_str())
                .map(|s| s.to_string());
            let length = rec.get("length");
            let duration_ms = length
                .and_then(|l| l.as_u64())
                .or_else(|| length.and_then(|l| l.as_str()).and_then(|l| l.parse().ok()));
            let mbid = rec
                .get("id")
                .and_then(|i| i.as_str())
                .unwrap_or("")
                .to_string();
            let release_year = rec
                .get("first-release-date")
                .and_then(|v| v.as_str())
                .and_then(|date| date.get(..4))
                .and_then(|year| year.parse().ok());
            let genres = rec
                .get("tags")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
                .filter_map(|tag| tag.get("name").and_then(|v| v.as_str()))
                .map(str::to_lowercase)
                .collect();
            if title.is_empty() {
                continue;
            }
            let mut ids = HashMap::new();
            if !mbid.is_empty() {
                ids.insert("mbid".to_string(), mbid);
            }
            out.push(Candidate {
                provider: provider.to_string(),
                title,
                artist,
                album,
                duration_ms,
                release_year,
                genres,
                ids,
                attribution: Some("Data from MusicBrainz".to_string()),
                ..Default::default()
            });
        }
        out
    }
}

#[async_trait]
impl MetadataProvider for MusicBrainz {
    fn id(&self) -> &str {
        "musicbrainz"
    }

    async fn search(&self, query: &SearchQuery) -> Result<Vec<Candidate>, ProviderError> {
        let q = format!(
            "recording:{} AND artist:{}",
            query.track.replace('"', ""),
            query.artist.replace('"', "")
        );
        let url = format!(
            "{}/ws/2/recording?query={}&limit={}&fmt=json&inc=tags",
            self.base_url,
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
        Ok(Self::parse(
            self.id(),
            &bounded(body).map_err(|_| ProviderError::Parse(self.id().into()))?,
        ))
    }
}

fn urlencoding(s: String) -> String {
    // Minimal percent-encoding for query values (no extra crate).
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b' ' => {
                out.push(if b == b' ' { '+' } else { b as char })
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mb_fixture() {
        let v: serde_json::Value = serde_json::from_str(
            r#"{"recordings": [{"id": "mbid-1", "title": "Alison", "length": "200000",
                "artist-credit": [{"name": "Slowdive"}],
                "releases": [{"title": "Souvlaki"}]}]}"#,
        )
        .unwrap();
        let out = MusicBrainz::parse("musicbrainz", &v);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].ids.get("mbid").unwrap(), "mbid-1");
        assert_eq!(out[0].duration_ms, Some(200000));
        assert_eq!(out[0].album.as_deref(), Some("Souvlaki"));
    }

    #[test]
    fn url_encodes_queries() {
        assert_eq!(urlencoding("a b&c".into()), "a+b%26c");
    }
}
