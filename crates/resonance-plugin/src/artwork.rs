//! Artwork enrichment: album covers + artist profile images.
//!
//! Keyless sources only: Deezer (cover_xl, artist picture_xl) with iTunes
//! Search as the fallback (artworkUrl100 upgraded to 600px). Results are
//! cached in-process for a day; failures degrade to `None` so pages render
//! without art instead of erroring.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::provider::{MetadataProvider, SearchQuery};
use super::providers_public::{Deezer, Itunes};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Artwork {
    pub url: String,
    pub source: String,
    pub attribution: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ArtworkResult {
    pub cover_url: Option<Artwork>,
    pub artist_image: Option<Artwork>,
}

static CACHE: OnceLock<Mutex<HashMap<String, (Instant, ArtworkResult)>>> = OnceLock::new();
const TTL: Duration = Duration::from_secs(24 * 3600);

fn cache_get(key: &str) -> Option<ArtworkResult> {
    let map = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let guard = map.lock().ok()?;
    let (at, val) = guard.get(key)?;
    if at.elapsed() > TTL {
        return None;
    }
    Some(val.clone())
}

fn cache_put(key: &str, val: &ArtworkResult) {
    let map = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut guard) = map.lock() {
        if guard.len() > 2000 {
            guard.clear();
        }
        guard.insert(key.to_string(), (Instant::now(), val.clone()));
    }
}

async fn deezer_artist_picture(artist: &str) -> Option<Artwork> {
    #[derive(Deserialize)]
    struct ArtistHit {
        id: u64,
    }
    #[derive(Deserialize)]
    struct ArtistSearch {
        data: Vec<ArtistHit>,
    }
    #[derive(Deserialize)]
    struct ArtistDetail {
        picture_xl: Option<String>,
    }
    let q = urlencode(artist.to_string());
    let found: ArtistSearch = super::provider::http_client()
        .get(format!("https://api.deezer.com/search/artist?q={q}&limit=5"))
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;
    let hit = found.data.into_iter().next()?;
    let detail: ArtistDetail = super::provider::http_client()
        .get(format!("https://api.deezer.com/artist/{}", hit.id))
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()?;
    detail.picture_xl.map(|url| Artwork {
        url,
        source: "deezer".into(),
        attribution: Some("Image from Deezer".into()),
    })
}

async fn track_cover(artist: &str, track: &str, album: Option<&str>) -> Option<Artwork> {
    let dz = Deezer;
    if let Ok(hits) = dz
        .search(&SearchQuery {
            artist: artist.into(),
            track: track.into(),
            album: album.map(|s| s.into()),
            limit: 5,
        })
        .await
    {
        let al = artist.to_lowercase();
        let hit = hits.into_iter().find(|c| {
            c.artist.to_lowercase().contains(&al) || al.contains(&c.artist.to_lowercase())
        });
        if let Some(c) = hit {
            if let Some(url) = c.cover_url {
                return Some(Artwork {
                    url,
                    source: "deezer".into(),
                    attribution: c.attribution,
                });
            }
        }
    }
    let it = Itunes;
    if let Ok(hits) = it
        .search(&SearchQuery {
            artist: artist.into(),
            track: track.into(),
            album: album.map(|s| s.into()),
            limit: 5,
        })
        .await
    {
        if let Some(c) = hits.into_iter().next() {
            if let Some(url) = c.cover_url {
                return Some(Artwork {
                    url: url.replace("100x100", "600x600"),
                    source: "itunes".into(),
                    attribution: None,
                });
            }
        }
    }
    None
}

fn urlencode(s: String) -> String {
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

/// Covers + artist image for one entity, cached. Never errors.
pub async fn artwork_for(artist: &str, track: Option<&str>, album: Option<&str>) -> ArtworkResult {
    let key = format!(
        "{}|{}|{}",
        artist.to_lowercase(),
        track.unwrap_or("").to_lowercase(),
        album.unwrap_or("").to_lowercase()
    );
    if let Some(hit) = cache_get(&key) {
        return hit;
    }
    let (cover_url, artist_image) = tokio::join!(
        async {
            match track {
                Some(t) => track_cover(artist, t, album).await,
                None => None,
            }
        },
        deezer_artist_picture(artist),
    );
    let result = ArtworkResult { cover_url, artist_image };
    cache_put(&key, &result);
    result
}
