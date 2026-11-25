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
    // iTunes search is fuzzy: try the full title first, then once more with
    // a trailing "(...)" / "[...]" suffix stripped ("Silver (2001 Remaster)"
    // otherwise matches everyone else's remasters and fails the artist check).
    let mut attempts = vec![track.to_string()];
    if let Some(stripped) = strip_trailing_suffix(track) {
        attempts.push(stripped);
    }
    let it = Itunes;
    for attempt in attempts {
        if let Ok(hits) = it
            .search(&SearchQuery {
                artist: artist.into(),
                track: attempt,
                album: album.map(|s| s.into()),
                limit: 5,
            })
            .await
        {
            // Same artist-match rule as the Deezer branch: a cover from the
            // wrong artist is worse than no cover (iTunes search is fuzzy and
            // the first hit is often unrelated, e.g. "Ride Silver" -> Morcheeba).
            let al = artist.to_lowercase();
            let hit = hits.into_iter().find(|c| {
                c.artist.to_lowercase().contains(&al) || al.contains(&c.artist.to_lowercase())
            });
            if let Some(c) = hit {
                if let Some(url) = c.cover_url {
                    return Some(Artwork {
                        url: url.replace("100x100", "600x600"),
                        source: "itunes".into(),
                        attribution: None,
                    });
                }
            }
        }
    }
    // Last resort: MusicBrainz identity + Cover Art Archive pixels. Covers
    // the regional and ranking gaps iTunes leaves (e.g. Indian catalog,
    // short generic titles drowned by other artists).
    caa_cover(artist, Some(track), album).await
}

/// Strip one trailing " (...)" or " [...]" suffix, if present.
/// Returns None when there is nothing to strip.
fn strip_trailing_suffix(track: &str) -> Option<String> {
    let t = track.trim_end();
    let open = if t.ends_with(')') {
        '('
    } else if t.ends_with(']') {
        '['
    } else {
        return None;
    };
    let pos = t.rfind(open)?;
    let stripped = t[..pos].trim_end();
    if stripped.is_empty() {
        return None;
    }
    Some(stripped.to_string())
}

/// Album cover when no track is known (entity=album lookup, iTunes only;
/// Deezer album search is unreliable from most networks).
async fn album_cover(artist: &str, album: &str) -> Option<Artwork> {
    #[derive(Deserialize)]
    struct AlbumHit {
        #[serde(rename = "artistName")]
        artist: Option<String>,
        #[serde(rename = "collectionName")]
        title: Option<String>,
        #[serde(rename = "artworkUrl100")]
        art: Option<String>,
    }
    #[derive(Deserialize)]
    struct AlbumSearch {
        results: Vec<AlbumHit>,
    }
    async fn fetch(url: &str) -> Option<AlbumSearch> {
        super::provider::http_client()
            .get(url)
            .send()
            .await
            .ok()?
            .json()
            .await
            .ok()
    }
    // Prefer the artist's own album list (attribute=artistTerm) with a local
    // title match: generic search ranks badly on short titles and the first
    // hit is often another artist entirely.
    let al = artist.to_lowercase();
    let want = album.to_lowercase();
    let title_hit = |r: &AlbumHit| {
        r.title.as_deref().is_some_and(|t| {
            let t = t.to_lowercase();
            t.contains(&want) || want.contains(&t)
        })
    };
    let artist_hit = |r: &AlbumHit| {
        r.artist.as_deref().is_some_and(|a| {
            a.to_lowercase().contains(&al) || al.contains(&a.to_lowercase())
        })
    };
    let scoped = format!(
        "https://itunes.apple.com/search?term={}&entity=album&attribute=artistTerm&limit=25",
        urlencode(artist.to_string())
    );
    if let Some(body) = fetch(&scoped).await {
        if let Some(hit) = body.results.iter().find(|r| artist_hit(r) && title_hit(r)) {
            if let Some(url) = hit.art.clone() {
                return Some(Artwork {
                    url: url.replace("100x100", "600x600"),
                    source: "itunes".into(),
                    attribution: None,
                });
            }
        }
    }
    // Fallback: generic search, artist match required.
    let term = urlencode(format!("{artist} {album}"));
    let url = format!("https://itunes.apple.com/search?term={term}&entity=album&limit=5");
    if let Some(body) = fetch(&url).await {
        if let Some(hit) = body.results.iter().find(|r| artist_hit(r) && title_hit(r)) {
            if let Some(url) = hit.art.clone() {
                return Some(Artwork {
                    url: url.replace("100x100", "600x600"),
                    source: "itunes".into(),
                    attribution: None,
                });
            }
        }
    }
    // Last resort: MusicBrainz identity + Cover Art Archive pixels.
    caa_cover(artist, None, Some(album)).await
}

static MB_GATE: OnceLock<tokio::sync::Mutex<std::time::Instant>> = OnceLock::new();

/// MusicBrainz courtesy gate: at most one search per ~1.1s per process.
async fn mb_search(url: &str) -> Option<serde_json::Value> {
    let gate = MB_GATE.get_or_init(|| {
        tokio::sync::Mutex::new(std::time::Instant::now() - Duration::from_secs(2))
    });
    {
        let mut last = gate.lock().await;
        if let Some(wait) = Duration::from_millis(1100).checked_sub(last.elapsed()) {
            tokio::time::sleep(wait).await;
        }
        *last = std::time::Instant::now();
    }
    super::provider::http_client()
        .get(url)
        .send()
        .await
        .ok()?
        .json()
        .await
        .ok()
}

/// Cover Art Archive front image for a MusicBrainz release, verified live.
/// Identity comes from MB (recording → release, or release directly when the
/// album is known); only a 200 image/* response yields a URL, so the UI
/// never renders a broken tile.
async fn caa_cover(artist: &str, track: Option<&str>, album: Option<&str>) -> Option<Artwork> {
    let clean_album = album
        .map(|a| strip_trailing_suffix(a).unwrap_or_else(|| a.to_string()))
        .filter(|a| !a.is_empty());
    // Prefer the album-scoped release lookup; fall back to the recording's
    // first release. Suffixes are stripped: MB titles rarely carry them.
    let release_id = if let Some(al) = clean_album.as_deref() {
        let q = urlencode(format!("release:\"{al}\" AND artist:\"{artist}\""));
        mb_release_from_search(&format!(
            "https://musicbrainz.org/ws/2/release?query={q}&fmt=json&limit=5"
        ))
        .await
    } else if let Some(t) = track {
        let title = strip_trailing_suffix(t).unwrap_or_else(|| t.to_string());
        let q = urlencode(format!("recording:\"{title}\" AND artist:\"{artist}\""));
        mb_release_from_search(&format!(
            "https://musicbrainz.org/ws/2/recording?query={q}&fmt=json&limit=5&inc=releases"
        ))
        .await
    } else {
        None
    };
    let mbid = release_id?;
    let url = format!("https://coverartarchive.org/release/{mbid}/front-500");
    let ok = super::provider::http_client()
        .get(&url)
        .send()
        .await
        .ok()
        .filter(|r| r.status().is_success())
        .map(|r| {
            r.headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .starts_with("image/")
        })
        .unwrap_or(false);
    if !ok {
        return None;
    }
    Some(Artwork {
        url,
        source: "coverartarchive".into(),
        attribution: Some("Cover art from the Cover Art Archive".into()),
    })
}

/// First release MBID in a release- or recording-search response.
async fn mb_release_from_search(url: &str) -> Option<String> {
    let body = mb_search(url).await?;
    // Release search: data.releases[]. Recording search: data.recordings[].releases[].
    if let Some(id) = body
        .get("releases")
        .and_then(|r| r.as_array())
        .and_then(|a| a.first())
        .and_then(|r| r.get("id"))
        .and_then(|i| i.as_str())
    {
        return Some(id.to_string());
    }
    body.get("recordings")?.as_array()?.iter().find_map(|rec| {
        rec.get("releases")?
            .as_array()?
            .first()?
            .get("id")?
            .as_str()
            .map(|s| s.to_string())
    })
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
            match (track, album) {
                (Some(t), _) => track_cover(artist, t, album).await,
                (None, Some(al)) => album_cover(artist, al).await,
                (None, None) => None,
            }
        },
        deezer_artist_picture(artist),
    );
    let result = ArtworkResult { cover_url, artist_image };
    // Don't cache cover misses: a slow provider or a transient MB 503 must
    // not pin a null for 24h. Artist-only lookups always cache.
    let cover_requested = track.is_some() || album.is_some();
    if result.cover_url.is_some() || !cover_requested {
        cache_put(&key, &result);
    }
    result
}

#[cfg(test)]
mod artwork_tests {
    use super::strip_trailing_suffix;

    #[test]
    fn strips_remaster_suffix() {
        assert_eq!(
            strip_trailing_suffix("Silver (2001 Remaster)").as_deref(),
            Some("Silver")
        );
        assert_eq!(
            strip_trailing_suffix("Today [Remastered]").as_deref(),
            Some("Today")
        );
        assert_eq!(strip_trailing_suffix("Alison"), None);
        assert_eq!(strip_trailing_suffix("(Intro)"), None);
    }
}
