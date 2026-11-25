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
    // Deezer first with the full credit, then the headliner alone
    // (verbatim multi-artist credits match nothing on most providers),
    // finally the headliner with the tag-stripped title.
    let primary = primary_artist(artist);
    let short = short_title(track);
    let dz = Deezer;
    let mut queries = vec![
        (artist.to_string(), track.to_string()),
        (primary.clone(), track.to_string()),
    ];
    if short != track {
        queries.push((primary.clone(), short.clone()));
    }
    queries.dedup();
    for (who, what) in queries {
        if let Ok(hits) = dz
            .search(&SearchQuery {
                artist: who,
                track: what,
                album: album.map(|s| s.into()),
                limit: 5,
            })
            .await
        {
            let hit = hits
                .into_iter()
                .find(|c| same_artist(artist, &c.artist));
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
    }
    // iTunes search is fuzzy: full credit first, then progressively
    // shorter title/headliner combinations. The artist-match guard below
    // still rejects wrong-artist hits, so extra attempts only add recall.
    let mut attempts = vec![(artist.to_string(), track.to_string())];
    if short != track {
        attempts.push((artist.to_string(), short.clone()));
    }
    if primary != artist {
        attempts.push((primary.clone(), track.to_string()));
        if short != track {
            attempts.push((primary, short.clone()));
        }
    }
    attempts.dedup();
    let it = Itunes;
    for (who, attempt) in attempts {
        if let Ok(hits) = it
            .search(&SearchQuery {
                artist: who,
                track: attempt,
                album: album.map(|s| s.into()),
                limit: 5,
            })
            .await
        {
            // Same artist-match rule as the Deezer branch: a cover from the
            // wrong artist is worse than no cover (iTunes search is fuzzy and
            // the first hit is often unrelated, e.g. "Ride Silver" -> Morcheeba).
            let hit = hits.into_iter().find(|c| same_artist(artist, &c.artist));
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

/// Lowercase + diacritic-folded, for comparing provider spellings against
/// scrobbled ones ("Elley Duhé" vs "elley duhe"). Hand-rolled Latin map so
/// this crate gains no new dependency for one comparison.
fn norm(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
            'ç' | 'ć' | 'č' | 'ĉ' | 'ċ' => 'c',
            'ď' | 'đ' => 'd',
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
            'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
            'ĥ' | 'ħ' => 'h',
            'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => 'i',
            'ĵ' => 'j',
            'ķ' => 'k',
            'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => 'l',
            'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => 'o',
            'ŕ' | 'ŗ' | 'ř' => 'r',
            'ś' | 'ŝ' | 'ş' | 'š' | 'ș' | 'ß' => 's',
            'ţ' | 'ť' | 'ŧ' | 'ț' => 't',
            'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
            'ŵ' => 'w',
            'ý' | 'ÿ' | 'ŷ' => 'y',
            'ź' | 'ż' | 'ž' => 'z',
            'æ' => 'a',
            'œ' => 'o',
            c => c,
        })
        .collect()
}

/// Same-artist check with normalization: a cover from the wrong artist is
/// worse than no cover, but "Elley Duhé" and "elley duhe" are the same.
fn same_artist(credit: &str, candidate: &str) -> bool {
    let a = norm(credit);
    let b = norm(candidate);
    b.contains(&*a) || a.contains(&*b)
}

/// First/primary artist of a multi-artist credit ("A, B & C" -> "A").
/// Providers match the headliner far better than the full credit string.
fn primary_artist(artist: &str) -> String {
    let lower = artist.to_lowercase();
    let mut cut = artist.len();
    for sep in [",", "&", "/", ";"] {
        if let Some(i) = artist.find(sep) {
            cut = cut.min(i);
        }
    }
    for word in [" feat", " ft ", " vs ", " with ", " pres"] {
        if let Some(i) = lower.find(word) {
            cut = cut.min(i);
        }
    }
    let head = artist[..cut].trim();
    if head.is_empty() {
        artist.trim().to_string()
    } else {
        head.to_string()
    }
}

/// Strip a trailing " - ..." version tag ("Song - GTA Online Tape" ->
/// "Song"). Only used as a last-resort query variant; the guard still
/// rejects wrong-artist hits.
fn strip_hyphen_suffix(track: &str) -> Option<String> {
    let (head, _) = track.split_once(" - ")?;
    let head = head.trim_end();
    if head.is_empty() { None } else { Some(head.to_string()) }
}

/// Shortest query-safe form: paren/bracket suffix off, then " - ..." tag.
fn short_title(track: &str) -> String {
    let t = strip_trailing_suffix(track).unwrap_or_else(|| track.to_string());
    strip_hyphen_suffix(&t).unwrap_or(t)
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
    // first release. Suffixes are stripped and the headliner is used: MB
    // titles rarely carry remaster tags or full multi-artist credits.
    let headliner = primary_artist(artist);
    let release_id = if let Some(al) = clean_album.as_deref() {
        let q = urlencode(format!("release:\"{al}\" AND artist:\"{headliner}\""));
        mb_release_from_search(&format!(
            "https://musicbrainz.org/ws/2/release?query={q}&fmt=json&limit=5"
        ))
        .await
    } else if let Some(t) = track {
        let title = short_title(t);
        let q = urlencode(format!("recording:\"{title}\" AND artist:\"{headliner}\""));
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
    fn headliner_splits_credits() {
        use super::primary_artist;
        assert_eq!(
            primary_artist("The Independeners, S. Janaki & Ilaiyaraaja"),
            "The Independeners"
        );
        assert_eq!(primary_artist("milet & MAN WITH A MISSION"), "milet");
        assert_eq!(primary_artist("Ride"), "Ride");
        assert_eq!(primary_artist("Artist feat. Someone"), "Artist");
    }

    #[test]
    fn short_title_strips_tags() {
        use super::short_title;
        assert_eq!(
            short_title("MIDDLE OF THE NIGHT - GTA Online: Arena War Tape"),
            "MIDDLE OF THE NIGHT"
        );
        assert_eq!(
            short_title("REACH OUT (From \"eFootball\")"),
            "REACH OUT"
        );
        assert_eq!(short_title("Alison"), "Alison");
    }

    #[test]
    fn artist_match_ignores_diacritics() {
        use super::same_artist;
        assert!(same_artist("Elley Duhe, Whethan", "Elley Duhé"));
        assert!(same_artist("Beyonce", "Beyoncé"));
        assert!(!same_artist("Ride", "Morcheeba"));
        assert!(!same_artist("Top Dawg Entertainment", "FLIXTERR"));
    }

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
