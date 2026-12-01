//! Artwork enrichment: album covers + artist profile images.
//!
//! Keyless sources only: Deezer (cover_xl, artist picture_xl), iTunes
//! Search (artworkUrl100 upgraded to 600px), MusicBrainz identity + Cover
//! Art Archive pixels, and YouTube video thumbnails via the InnerTube
//! search API as the final fallback (title + channel guards still apply,
//! so an unrelated viral video can never become a cover).
//!
//! Results are cached in-process: hits for a day, misses for 30 minutes
//! (a slow provider or transient MB 503 must not pin a null for 24h, but
//! re-hammering MusicBrainz on every page load is worse). Failures degrade
//! to `None` so pages render without art instead of erroring.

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

static CACHE: OnceLock<Mutex<HashMap<String, CacheEntry>>> = OnceLock::new();
/// Hit TTL: covers change rarely.
const HIT_TTL: Duration = Duration::from_secs(24 * 3600);
/// Miss TTL: long enough to survive a page of tiles, short enough that a
/// transient provider outage or a fresh catalog entry recovers quickly.
const MISS_TTL: Duration = Duration::from_secs(30 * 60);
const CACHE_CAP: usize = 2000;

#[derive(Debug, Clone)]
struct CacheEntry {
    at: Instant,
    ttl: Duration,
    value: ArtworkResult,
}

/// Normalized cache key: case, padding and inner-whitespace insensitive so
/// "Slowdive / Alison" and "slowdive / alison" share one entry.
fn cache_key(artist: &str, track: Option<&str>, album: Option<&str>) -> String {
    fn part(s: &str) -> String {
        s.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    }
    format!(
        "{}|{}|{}",
        part(artist),
        track.map(part).unwrap_or_default(),
        album.map(part).unwrap_or_default()
    )
}

fn cache_get(key: &str) -> Option<ArtworkResult> {
    let map = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock().ok()?;
    let entry = guard.get(key)?;
    if entry.at.elapsed() > entry.ttl {
        guard.remove(key);
        return None;
    }
    Some(entry.value.clone())
}

/// Drop expired entries, then the oldest, down to 3/4 cap. Split out so
/// tests can exercise eviction on a local map without touching the global
/// cache other tests share.
fn evict_if_needed(guard: &mut HashMap<String, CacheEntry>) {
    if guard.len() <= CACHE_CAP {
        return;
    }
    guard.retain(|_, e| e.at.elapsed() <= e.ttl);
    if guard.len() > CACHE_CAP {
        let mut oldest: Vec<(String, Instant)> =
            guard.iter().map(|(k, e)| (k.clone(), e.at)).collect();
        oldest.sort_by_key(|(_, at)| *at);
        for (k, _) in oldest.into_iter().take(guard.len() - CACHE_CAP * 3 / 4) {
            guard.remove(&k);
        }
    }
}

fn cache_put(key: &str, val: &ArtworkResult, ttl: Duration) {
    let map = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut guard) = map.lock() {
        guard.insert(
            key.to_string(),
            CacheEntry {
                at: Instant::now(),
                ttl,
                value: val.clone(),
            },
        );
        evict_if_needed(&mut guard);
    }
}

#[derive(Debug, Deserialize)]
struct ArtistHit {
    id: u64,
    name: String,
}

#[derive(Deserialize)]
struct ArtistSearch {
    data: Vec<ArtistHit>,
}

async fn deezer_artist_search(query: &str) -> Vec<ArtistHit> {
    let q = urlencode(query.to_string());
    let resp = match super::provider::http_client()
        .get(format!(
            "https://api.deezer.com/search/artist?q={q}&limit=5"
        ))
        .send()
        .await
    {
        Ok(resp) => resp,
        Err(_) => return Vec::new(),
    };
    resp.json::<ArtistSearch>()
        .await
        .map(|found| found.data)
        .unwrap_or_default()
}

/// Hits whose credit names the queried artist, in rank order. Deezer ranks
/// loosely and the top result is often a namesake or a compilation credit,
/// so the blind first hit is never taken: a stranger's face on the tile is
/// worse than initials. Pure so tests can pin the selection rule.
fn matching_hits<'a>(
    artist: &'a str,
    hits: &'a [ArtistHit],
) -> impl Iterator<Item = &'a ArtistHit> {
    hits.iter()
        .filter(move |hit| same_artist(artist, &hit.name))
}

async fn deezer_picture_for_id(id: u64) -> Option<Artwork> {
    #[derive(Deserialize)]
    struct ArtistDetail {
        picture_xl: Option<String>,
    }
    let detail: ArtistDetail = super::provider::http_client()
        .get(format!("https://api.deezer.com/artist/{id}"))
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

/// Artist profile picture with an identity guard: only a hit whose credit
/// names the queried artist is used, trying each name match until one has
/// pixels. A full collab credit rarely exists as one catalog entry, so a
/// miss falls back to the headliner alone ("milet & MAN WITH A MISSION"
/// -> "milet"): the headliner is a real member of the credit, so their
/// photo still identifies the tile. A definitive miss returns None and the
/// tile renders initials, never a stranger's face.
async fn deezer_artist_picture(artist: &str) -> Option<Artwork> {
    let hits = deezer_artist_search(artist).await;
    for hit in matching_hits(artist, &hits) {
        if let Some(art) = deezer_picture_for_id(hit.id).await {
            return Some(art);
        }
    }
    let headliner = primary_artist(artist);
    if headliner != artist {
        let hits = deezer_artist_search(&headliner).await;
        for hit in matching_hits(&headliner, &hits) {
            if let Some(art) = deezer_picture_for_id(hit.id).await {
                return Some(art);
            }
        }
    }
    None
}

/// Cover plus whether the CAA stage went Down (transient). Deezer/iTunes
/// transport failures stay plain misses: they are fast and rarely down,
/// while MusicBrainz outages are frequent enough to deserve their own TTL.
async fn track_cover(artist: &str, track: &str, album: Option<&str>) -> (Option<Artwork>, bool) {
    // Deezer first with the full credit, then the headliner alone
    // (verbatim multi-artist credits match nothing on most providers),
    // finally the headliner with the tag-stripped title.
    let primary = primary_artist(artist);
    let short = short_title(track);
    let mut queries = vec![
        (artist.to_string(), track.to_string()),
        (primary.clone(), track.to_string()),
    ];
    if short != track {
        queries.push((primary.clone(), short.clone()));
    }
    // Providers index halfwidth forms: fullwidth CJK queries miss, so try
    // the folded variants too (dedup keeps the list short when identical).
    let hw_artist = halfwidth(artist);
    let hw_track = halfwidth(track);
    let has_halfwidth_variant = hw_artist != artist || hw_track != track;
    if has_halfwidth_variant {
        queries.push((hw_artist.clone(), hw_track.clone()));
    }
    // Title-only last resort: provider fields are ANDed, so an unfamiliar
    // credit ("The Independeners, ...") can zero out an otherwise exact
    // title match. The artist guard still applies to whatever comes back.
    queries.push((String::new(), short.clone()));
    queries.dedup();
    // Variants fan out concurrently; priority order is restored afterwards
    // so the first-listed formulation still wins.
    let mut dz_set = tokio::task::JoinSet::new();
    for (i, (who, what)) in queries.into_iter().enumerate() {
        let album = album.map(|s| s.to_string());
        dz_set.spawn(async move {
            let hits = Deezer
                .search(&SearchQuery {
                    artist: who,
                    track: what,
                    album,
                    limit: 5,
                })
                .await
                .unwrap_or_default();
            (i, hits)
        });
    }
    let mut dz_results = Vec::new();
    while let Some(joined) = dz_set.join_next().await {
        if let Ok(result) = joined {
            dz_results.push(result);
        }
    }
    dz_results.sort_by_key(|(i, _)| *i);
    for (_, hits) in dz_results {
        let hit = hits.into_iter().find(|c| same_artist(artist, &c.artist));
        if let Some(c) = hit {
            if let Some(url) = c.cover_url {
                return (
                    Some(Artwork {
                        url,
                        source: "deezer".into(),
                        attribution: c.attribution,
                    }),
                    false,
                );
            }
        }
    }
    // iTunes search is fuzzy: full credit first, then progressively
    // shorter title/headliner combinations (plus halfwidth variants for
    // CJK). The artist-match guard below still rejects wrong-artist hits,
    // so extra attempts only add recall.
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
    if has_halfwidth_variant {
        attempts.push((hw_artist, hw_track));
    }
    attempts.push((String::new(), short.clone()));
    attempts.dedup();
    let mut it_set = tokio::task::JoinSet::new();
    for (i, (who, attempt)) in attempts.into_iter().enumerate() {
        let album = album.map(|s| s.to_string());
        it_set.spawn(async move {
            let hits = Itunes
                .search(&SearchQuery {
                    artist: who,
                    track: attempt,
                    album,
                    limit: 5,
                })
                .await
                .unwrap_or_default();
            (i, hits)
        });
    }
    let mut it_results = Vec::new();
    while let Some(joined) = it_set.join_next().await {
        if let Ok(result) = joined {
            it_results.push(result);
        }
    }
    it_results.sort_by_key(|(i, _)| *i);
    for (_, hits) in it_results {
        // Same artist-match rule as the Deezer branch: a cover from the
        // wrong artist is worse than no cover (iTunes search is fuzzy and
        // the first hit is often unrelated, e.g. "Ride Silver" -> Morcheeba).
        let hit = hits.into_iter().find(|c| same_artist(artist, &c.artist));
        if let Some(c) = hit {
            if let Some(url) = c.cover_url {
                return (
                    Some(Artwork {
                        url: url.replace("100x100", "600x600"),
                        source: "itunes".into(),
                        attribution: None,
                    }),
                    false,
                );
            }
        }
    }
    // Then MusicBrainz identity + Cover Art Archive pixels: covers the
    // regional and ranking gaps iTunes leaves (e.g. Indian catalog, short
    // generic titles drowned by other artists).
    let (cover, down) = match caa_cover(artist, Some(track), album).await {
        Caa::Hit(a) => return (Some(a), false),
        Caa::Miss => (None, false),
        Caa::Down => (None, true),
    };
    if cover.is_some() {
        return (cover, down);
    }
    // Final fallback: YouTube video thumbnail. The channel + title guards
    // below still reject wrong-artist hits, so an unrelated viral video
    // can never become a cover.
    (innertube_cover(artist, &short).await, down)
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

/// Canonical credit for comparison: diacritics folded, collaboration
/// separators unified ("milet×MAN WITH A MISSION" and iTunes' romaji-plus-
/// "&" credit "milet & MAN WITH A MISSION" compare equal), spacing around
/// the separators normalized.
fn credit_key(credit: &str) -> String {
    norm(credit)
        .replace(&['×', '✕', '✖', '＆', '、'][..], "&")
        .replace(" x ", " & ")
        .split('&')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" & ")
}

/// Same-artist check with normalization: a cover from the wrong artist is
/// worse than no cover, but "Elley Duhé" and "elley duhe" are the same —
/// and so are "milet×MAN WITH A MISSION" and "milet & MAN WITH A MISSION".
/// Multi-artist credits also match when they share at least one member:
/// scrobbles and catalogs routinely list different collaborator subsets
/// ("The Independeners, S. Janaki, ..." vs iTunes' "S. Janaki,
/// Ilaiyaraaja & Poovachal Khader").
fn same_artist(credit: &str, candidate: &str) -> bool {
    let a = credit_key(credit);
    let b = credit_key(candidate);
    b.contains(&*a) || a.contains(&*b) || shares_member(credit, candidate)
}

/// First/primary artist of a multi-artist credit ("A, B & C" -> "A").
/// Providers match the headliner far better than the full credit string.
/// Handles CJK credits too: ×/✕/✖ and 、 separate collaborators in
/// Japanese credits ("milet×MAN WITH A MISSION" -> "milet"), and ＆ is
/// the fullwidth ampersand.
fn primary_artist(artist: &str) -> String {
    let lower = artist.to_lowercase();
    let mut cut = artist.len();
    for sep in [",", "&", "/", ";", "×", "✕", "✖", "、", "＆"] {
        if let Some(i) = artist.find(sep) {
            cut = cut.min(i);
        }
    }
    for word in [" feat", " ft ", " vs ", " with ", " pres", " x "] {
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

/// Fold fullwidth ASCII (！-～, U+FF01–U+FF5E) to halfwidth and the
/// ideographic space (U+3000) to a plain space. Providers index the
/// halfwidth forms, so CJK queries with fullwidth characters miss.
fn halfwidth(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c == '　' {
                ' '
            } else if ('！'..='～').contains(&c) {
                char::from_u32(c as u32 - 0xFEE0).unwrap_or(c)
            } else {
                c
            }
        })
        .collect()
}

/// Strip a trailing " - ..." version tag ("Song - GTA Online Tape" ->
/// "Song"). Only used as a last-resort query variant; the guard still
/// rejects wrong-artist hits.
fn strip_hyphen_suffix(track: &str) -> Option<String> {
    let (head, _) = track.split_once(" - ")?;
    let head = head.trim_end();
    if head.is_empty() {
        None
    } else {
        Some(head.to_string())
    }
}

/// Shortest query-safe form: paren/bracket suffix off, then " - ..." tag.
/// Also used by the explicit-provider metadata path: a scrobbled
/// "title - romaji" tag is packaging, not the work, and it halves title
/// similarity against the catalog form.
pub fn short_title(track: &str) -> String {
    let t = strip_trailing_suffix(track).unwrap_or_else(|| track.to_string());
    strip_hyphen_suffix(&t).unwrap_or(t)
}

/// Strip one trailing " (...)", " [...]", or "【...】" suffix, if present.
/// The lenticular brackets carry Japanese edition tags ("【初回限定盤】").
/// Returns None when there is nothing to strip.
fn strip_trailing_suffix(track: &str) -> Option<String> {
    let t = track.trim_end();
    let open = if t.ends_with(')') {
        '('
    } else if t.ends_with(']') {
        '['
    } else if t.ends_with('】') {
        '【'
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
/// Deezer album search is unreliable from most networks). Returns the cover
/// plus whether the CAA stage went Down (see `track_cover`).
async fn album_cover(artist: &str, album: &str) -> (Option<Artwork>, bool) {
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
    let want = strip_edition_suffix(album).to_lowercase();
    let title_hit = |r: &AlbumHit| {
        r.title.as_deref().is_some_and(|t| {
            let t = t.to_lowercase();
            t.contains(&want) || want.contains(&t)
        })
    };
    // Exact title (minus iTunes' own edition tag) plus one shared credit
    // member also identifies the album: the scrobbled credit and the store
    // credit often list the same collaborators in different orders.
    let exact_hit = |r: &AlbumHit| {
        r.title.as_deref().is_some_and(|t| {
            norm(&strip_edition_suffix(t)) == norm(&want)
                && r.artist
                    .as_deref()
                    .is_some_and(|a| shares_member(artist, a))
        })
    };
    let artist_hit = |r: &AlbumHit| {
        r.artist.as_deref().is_some_and(|a| {
            let candidate = credit_key(a);
            let want = credit_key(&al);
            candidate.contains(&want) || want.contains(&candidate)
        })
    };
    let scoped = format!(
        "https://itunes.apple.com/search?term={}&entity=album&attribute=artistTerm&limit=25",
        urlencode(artist.to_string())
    );
    let itunes_hit = |body: &AlbumSearch| {
        body.results
            .iter()
            .find(|r| (artist_hit(r) && title_hit(r)) || exact_hit(r))
            .and_then(|hit| hit.art.clone())
            .map(|url| Artwork {
                url: url.replace("100x100", "600x600"),
                source: "itunes".into(),
                attribution: None,
            })
    };
    // Scoped and generic searches fan out together; the scoped artist
    // list wins ties because generic search ranks short titles badly.
    let term = urlencode(format!("{artist} {album}"));
    let url = format!("https://itunes.apple.com/search?term={term}&entity=album&limit=5");
    let (scoped_body, generic_body) = tokio::join!(fetch(&scoped), fetch(&url));
    if let Some(body) = scoped_body {
        if let Some(art) = itunes_hit(&body) {
            return (Some(art), false);
        }
    }
    // Fallback: generic search, artist match required.
    if let Some(body) = generic_body {
        if let Some(art) = itunes_hit(&body) {
            return (Some(art), false);
        }
    }
    // Then MusicBrainz identity + Cover Art Archive pixels.
    let (cover, down) = match caa_cover(artist, None, Some(album)).await {
        Caa::Hit(a) => return (Some(a), false),
        Caa::Miss => (None, false),
        Caa::Down => (None, true),
    };
    if cover.is_some() {
        return (cover, down);
    }
    // Final fallback: YouTube thumbnail for "artist + album".
    let query = strip_trailing_suffix(album).unwrap_or_else(|| album.to_string());
    (innertube_cover(artist, &query).await, down)
}

static MB_GATE: OnceLock<tokio::sync::Mutex<std::time::Instant>> = OnceLock::new();

/// MusicBrainz is flaky (periodic 503 "currently busy"): callers must know
/// whether a lookup FAILED or DEFINITIVELY FOUND NOTHING, so an outage is
/// never cached as a long miss.
#[derive(Debug, PartialEq)]
enum MbError {
    Down,
}

/// A parsed MB body is definitive only when it is NOT an error envelope:
/// the busy/outage responses parse as JSON too (`{"error": ...}`), and
/// treating those as "no results" pins gray tiles for the whole miss TTL.
fn mb_body_ok(status: reqwest::StatusCode, body: &serde_json::Value) -> bool {
    status.is_success() && body.get("error").is_none()
}

async fn mb_search(url: &str) -> Result<serde_json::Value, MbError> {
    // MusicBrainz courtesy gate: at most one search per ~1.1s per process.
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
    let resp = super::provider::http_client()
        .get(url)
        .send()
        .await
        .map_err(|_| MbError::Down)?;
    let status = resp.status();
    let body: serde_json::Value = resp.json().await.map_err(|_| MbError::Down)?;
    if mb_body_ok(status, &body) {
        Ok(body)
    } else {
        Err(MbError::Down)
    }
}

/// One MB lookup: found an ID, definitively found nothing, or MB is down.
#[derive(Debug, PartialEq, Eq)]
enum MbLookup {
    Found(String),
    NoMatch,
    Down,
}

/// The CAA stage outcome: a cover, a definitive miss, or a transient
/// outage (MB busy/5xx, or every pixel check failing at the transport
/// level). Only `Down` revalidates quickly; a definitive `Miss` means every
/// catalog answered and nothing matched.
#[derive(Debug)]
enum Caa {
    Hit(Artwork),
    Miss,
    Down,
}

/// Cover Art Archive front image for a MusicBrainz release, verified live.
/// Identity comes from MB (recording → release, or release directly when the
/// album is known); only a 200 image/* response yields a URL, so the UI
/// never renders a broken tile.
async fn caa_cover(artist: &str, track: Option<&str>, album: Option<&str>) -> Caa {
    let clean_album = album
        .map(|a| strip_trailing_suffix(a).unwrap_or_else(|| a.to_string()))
        .filter(|a| !a.is_empty());
    // Prefer the album-scoped release lookup; fall back to the recording's
    // first release. Suffixes are stripped and the headliner is used: MB
    // titles rarely carry remaster tags or full multi-artist credits.
    let headliner = primary_artist(artist);
    // Candidate releases in rank order: exact phrase first, then the
    // word-group fallback (translation/store-shaped variants), then the
    // recording's own release. Any MB query failing at the transport level
    // marks the stage Down so an outage is never cached as a long miss.
    let mut release_ids: Vec<String> = Vec::new();
    let mut mb_down = false;
    if let Some(al) = clean_album.as_deref() {
        let q = urlencode(format!("release:\"{al}\" AND artist:\"{headliner}\""));
        match mb_release_from_search(&format!(
            "https://musicbrainz.org/ws/2/release?query={q}&fmt=json&limit=5"
        ))
        .await
        {
            MbLookup::Found(id) => release_ids.push(id),
            MbLookup::Down => mb_down = true,
            MbLookup::NoMatch => {}
        }
        // The scrobbled title is often a translation or a store-shaped
        // variant of the catalog title (English vs Japanese, quotes,
        // "Original Soundtrack" padding): a word-group query over the
        // distinctive terms, verified against each release's own artist
        // credit.
        let words = album_keywords(al);
        if !words.is_empty() {
            let q = urlencode(format!(
                "release:({}) AND artist:\"{headliner}\"",
                words.join(" ")
            ));
            let (ids, down) = mb_releases_verified(
                &format!("https://musicbrainz.org/ws/2/release?query={q}&fmt=json&limit=5"),
                &headliner,
            )
            .await;
            release_ids.extend(ids);
            mb_down |= down;
        }
    } else if let Some(t) = track {
        let title = short_title(t);
        let q = urlencode(format!("recording:\"{title}\" AND artist:\"{headliner}\""));
        match mb_release_from_search(&format!(
            "https://musicbrainz.org/ws/2/recording?query={q}&fmt=json&limit=5&inc=releases"
        ))
        .await
        {
            MbLookup::Found(id) => release_ids.push(id),
            MbLookup::Down => mb_down = true,
            MbLookup::NoMatch => {}
        }
    }
    // First candidate with live Cover Art Archive pixels wins. Later
    // candidates are verified same-artist releases, so a fan-made tag with
    // no exact release still lands on sibling art, never a gray tile and
    // never another artist's cover. Each CAA fetch is seconds slow, so
    // duplicates from the two queries are skipped.
    {
        let mut seen = std::collections::HashSet::new();
        release_ids.retain(|id| seen.insert(id.clone()));
    }
    // A 404/4xx means "no art for this release" (definitive); a transport
    // failure or 5xx means the archive may be unreachable (transient).
    let mut pixel_down = false;
    for mbid in release_ids {
        let url = format!("https://coverartarchive.org/release/{mbid}/front-500");
        let resp = match super::provider::http_client().get(&url).send().await {
            Ok(r) => r,
            Err(_) => {
                pixel_down = true;
                continue;
            }
        };
        if resp.status().is_success() {
            let image = resp
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .starts_with("image/");
            if image {
                return Caa::Hit(Artwork {
                    url,
                    source: "coverartarchive".into(),
                    attribution: Some("Cover art from the Cover Art Archive".into()),
                });
            }
        } else if resp.status().is_server_error() {
            pixel_down = true;
        }
    }
    if mb_down || pixel_down {
        Caa::Down
    } else {
        Caa::Miss
    }
}

/// Ranked release IDs whose artist credit names the queried artist: the
/// word-group query is deliberately broad, so each release's own credit is
/// the precision guard (same-artist covers only, never a namesake). The
/// caller tries them in order until one has Cover Art Archive pixels: the
/// scrobbled tag is sometimes a fan-made variant with no exact release
/// (e.g. a translated anime OST title), and a sibling release by the same
/// artist still beats a gray tile.
async fn mb_releases_verified(url: &str, headliner: &str) -> (Vec<String>, bool) {
    let body = match mb_search(url).await {
        Ok(b) => b,
        Err(_) => return (Vec::new(), true),
    };
    let ids: Vec<String> = body
        .get("releases")
        .and_then(|r| r.as_array())
        .map(|rs| {
            rs.iter()
                .filter(|r| {
                    r.get("artist-credit")
                        .and_then(|c| c.as_array())
                        .is_some_and(|credit| {
                            credit
                                .iter()
                                .filter_map(|a| a.get("name"))
                                .filter_map(|n| n.as_str())
                                .any(|name| same_artist(headliner, name))
                        })
                })
                .filter_map(|r| r.get("id")?.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    (ids, false)
}

/// First release MBID in a release- or recording-search response.
async fn mb_release_from_search(url: &str) -> MbLookup {
    let body = match mb_search(url).await {
        Ok(b) => b,
        Err(_) => return MbLookup::Down,
    };
    // Release search: data.releases[]. Recording search: data.recordings[].releases[].
    if let Some(id) = body
        .get("releases")
        .and_then(|r| r.as_array())
        .and_then(|a| a.first())
        .and_then(|r| r.get("id"))
        .and_then(|i| i.as_str())
    {
        return MbLookup::Found(id.to_string());
    }
    let found = body
        .get("recordings")
        .and_then(|r| r.as_array())
        .and_then(|recs| {
            recs.iter().find_map(|rec| {
                rec.get("releases")?
                    .as_array()?
                    .first()?
                    .get("id")?
                    .as_str()
                    .map(|s| s.to_string())
            })
        });
    match found {
        Some(id) => MbLookup::Found(id),
        None => MbLookup::NoMatch,
    }
}

/// Public YouTube WEB-client key (the same one the YouTube website embeds
/// in its own requests). Override with `RESONANCE_INNERTUBE_KEY` if it
/// ever rotates.
const INNERTUBE_KEY: &str = "AIzaSyAO_FJ2SlqU8Q4STEHLGCilw_Y9_11qcW8";

fn innertube_key() -> String {
    std::env::var("RESONANCE_INNERTUBE_KEY")
        .ok()
        .filter(|k| !k.trim().is_empty())
        .unwrap_or_else(|| INNERTUBE_KEY.to_string())
}

/// InnerTube query: headliner + short title. Providers match the headliner
/// far better than a full multi-artist credit.
fn innertube_query(artist: &str, title: &str) -> String {
    format!("{} {}", primary_artist(artist), title)
}

#[derive(Debug, PartialEq)]
struct TubeHit {
    video_id: String,
    title: String,
    channel: String,
    thumb: String,
}

/// `"runs": [{"text": ...}]` collapsed to plain text.
fn runs_text(v: &serde_json::Value) -> String {
    v.get("runs")
        .and_then(|r| r.as_array())
        .map(|runs| {
            runs.iter()
                .filter_map(|r| r.get("text").and_then(|t| t.as_str()))
                .collect::<String>()
        })
        .unwrap_or_default()
}

fn tube_hit(vr: &serde_json::Value) -> Option<TubeHit> {
    let video_id = vr.get("videoId")?.as_str()?.to_string();
    if video_id.is_empty() {
        return None;
    }
    let title = vr.get("title").map(runs_text).unwrap_or_default();
    let channel = ["longBylineText", "ownerText", "shortBylineText"]
        .into_iter()
        .filter_map(|k| {
            let t = runs_text(vr.get(k)?);
            (!t.is_empty()).then_some(t)
        })
        .next()
        .unwrap_or_default();
    // Largest thumbnail wins; fall back to the canonical hqdefault URL so
    // a result without thumbnail metadata still yields a working image.
    let thumb = vr
        .get("thumbnail")
        .and_then(|t| t.get("thumbnails"))
        .and_then(|t| t.as_array())
        .and_then(|ts| {
            ts.iter()
                .filter_map(|t| Some((t.get("width")?.as_u64()?, t.get("url")?.as_str()?)))
                .max_by_key(|(w, _)| *w)
                .map(|(_, u)| u.to_string())
        })
        .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{video_id}/hqdefault.jpg"));
    Some(TubeHit {
        video_id,
        title,
        channel,
        thumb,
    })
}

/// Every `videoRenderer` anywhere in an InnerTube search response.
/// Recursive walk: the exact nesting (twoColumn..., sectionList...,
/// continuationItems) changes often and carries no signal we need.
fn tube_hits(body: &serde_json::Value) -> Vec<TubeHit> {
    fn walk(v: &serde_json::Value, out: &mut Vec<TubeHit>) {
        match v {
            serde_json::Value::Object(map) => {
                if let Some(vr) = map.get("videoRenderer") {
                    if let Some(hit) = tube_hit(vr) {
                        out.push(hit);
                    }
                }
                for x in map.values() {
                    walk(x, out);
                }
            }
            serde_json::Value::Array(xs) => {
                for x in xs {
                    walk(x, out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(body, &mut out);
    out
}

/// Does the video title plausibly name the queried track? Exact containment
/// first, then every significant word — so "Elley Duhé - Middle Of The
/// Night (Official Video)" matches "MIDDLE OF THE NIGHT" while "PSYCHO
/// (Official Video)" never matches "Predator".
/// Normalized words: diacritics folded, punctuation detached (a literal
/// `"` would otherwise glue to its word and defeat comparison).
fn match_words(s: &str) -> Vec<String> {
    norm(s)
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c.is_whitespace() {
                c
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .filter(|w| w.len() > 2)
        .map(|w| w.to_string())
        .collect()
}

fn title_matches(query_title: &str, video_title: &str) -> bool {
    let q = norm(query_title);
    let v = norm(video_title);
    if q.is_empty() {
        return false;
    }
    if v.contains(&q) {
        return true;
    }
    // Packaging words ("Original Soundtrack", "Arc", ...) describe the
    // edition, not the work: drop them so an official upload titled just
    // "Swordsmith Village Arc" still matches. Of the remaining distinctive
    // terms, at least half must match: translated titles mix vocabularies
    // for the same work ("Kimetsu no Yaiba" vs "Demon Slayer"), so
    // all-must-match would reject every legitimate upload. Single-word
    // queries ("Predator", "Silver") still require that word, and the
    // channel guard rejects other artists' videos regardless.
    let words = match_words(query_title);
    let vv: Vec<String> = match_words(video_title);
    let distinctive: Vec<&String> = words.iter().filter(|w| !soundtrack_stoplist(w)).collect();
    let need: Vec<&String> = if distinctive.is_empty() {
        words.iter().collect()
    } else {
        distinctive
    };
    if need.is_empty() {
        return false;
    }
    let hits = need.iter().filter(|w| vv.iter().any(|x| x == **w)).count();
    hits * 2 >= need.len()
}

/// Uploader-credit identity for video thumbnails: the channel credit is a
/// bag of words ("HATA MOTOHIRO and UNIVERSAL MUSIC JAPAN"), so every
/// significant headliner word must appear, in any order. `same_artist`
/// stays the first check at the call site (exact behavior preserved); this
/// only rescues word-reordered official/label channels the substring check
/// rejects. The video-title guard remains the precision backstop, so a
/// same-title upload from another artist still fails. Pure so tests can pin
/// the rule.
fn channel_words_match(headliner: &str, channel: &str) -> bool {
    let lowered = channel.to_lowercase();
    let channel_words: std::collections::HashSet<&str> = lowered
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() > 2)
        .collect();
    let normalized = norm(headliner);
    let headliner_words: Vec<&str> = normalized
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() > 2)
        .collect();
    // No significant words (e.g. a two-letter stage name): refuse rather
    // than match everything vacuously. `same_artist` still covers those.
    if headliner_words.is_empty() {
        return false;
    }
    headliner_words.iter().all(|w| channel_words.contains(w))
}

/// YouTube thumbnail for one entity: first search hit whose channel matches
/// the headliner and whose title matches the queried title.
async fn innertube_cover(artist: &str, title: &str) -> Option<Artwork> {
    if title.trim().is_empty() {
        return None;
    }
    let url = format!(
        "https://www.youtube.com/youtubei/v1/search?key={}&prettyPrint=false",
        innertube_key()
    );
    let body = serde_json::json!({
        "context": {"client": {"clientName": "WEB", "clientVersion": "2.20240101.00.00"}},
        "query": innertube_query(artist, title),
    });
    let bytes = super::provider::http_client()
        .post(&url)
        .json(&body)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .bytes()
        .await
        .ok()?;
    // InnerTube search payloads are large; cap well above `bounded()`'s
    // 256 KiB so legitimate responses are never rejected.
    const MAX: usize = 2 * 1024 * 1024;
    if bytes.len() > MAX {
        return None;
    }
    let json: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let headliner = primary_artist(artist);
    tube_hits(&json).into_iter().find_map(|hit| {
        if !same_artist(&headliner, &hit.channel) && !channel_words_match(&headliner, &hit.channel)
        {
            return None;
        }
        if !title_matches(title, &hit.title) {
            return None;
        }
        Some(Artwork {
            url: hit.thumb,
            source: "youtube".into(),
            attribution: Some("Thumbnail from YouTube".into()),
        })
    })
}

/// Member names of a credit ("A, B & C" -> ["A", "B", "C"]).
/// Used only alongside an exact title match, so one shared member is
/// strong identity evidence, not a loose guess.
fn credit_members(credit: &str) -> Vec<String> {
    // Same separator folding as credit_key so CJK collabs split too.
    let folded = norm(credit)
        .replace(&['×', '✕', '✖', '＆', '、'][..], "&")
        .replace(" x ", " & ");
    folded
        .split([',', '&', '/', ';'])
        .map(|m| m.trim().to_string())
        .filter(|m| m.len() >= 3)
        .collect()
}

/// True when both credits name at least one member identically
/// ("The Independeners, S. Janaki & Ilaiyaraaja" vs the iTunes credit
/// "S. Janaki, Ilaiyaraaja & Poovachal Khader").
fn shares_member(a: &str, b: &str) -> bool {
    let ma = credit_members(a);
    ma.into_iter().any(|m| credit_members(b).contains(&m))
}

/// Strip an iTunes edition tag ("Album - Single" -> "Album"). The tag is
/// store copy, not part of the title, and it defeats exact comparison.
fn strip_edition_suffix(title: &str) -> String {
    let t = title.trim_end();
    let lower = t.to_lowercase();
    for suffix in [" - single", " - ep"] {
        if let Some(head) = lower.strip_suffix(suffix) {
            let head = t[..head.len()].trim_end();
            if !head.is_empty() {
                return head.to_string();
            }
        }
    }
    t.to_string()
}

/// Words that describe the packaging, not the work. Dropped from the
/// word-group MusicBrainz fallback so distinctive terms decide ranking.
fn soundtrack_stoplist(w: &str) -> bool {
    matches!(
        w,
        "original"
            | "soundtrack"
            | "motion"
            | "picture"
            | "ost"
            | "score"
            | "film"
            | "version"
            | "music"
            | "the"
            | "and"
            | "arc"
            | "anime"
    )
}

/// Significant query words of an album title: lowercased, punctuation
/// stripped (a literal `"` would break the Lucene syntax), short and
/// packaging words dropped. Falls back to all words when that leaves
/// nothing (an album literally called "OST" still queries something).
fn album_keywords(album: &str) -> Vec<String> {
    let cleaned: String = album
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c.is_whitespace() {
                c.to_lowercase().next().unwrap_or(c)
            } else {
                ' '
            }
        })
        .collect();
    let words: Vec<String> = cleaned
        .split_whitespace()
        .filter(|w| w.len() > 2 && !soundtrack_stoplist(w))
        .map(|w| w.to_string())
        .collect();
    if words.is_empty() {
        cleaned
            .split_whitespace()
            .filter(|w| w.len() > 2)
            .map(|w| w.to_string())
            .collect()
    } else {
        words
    }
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

/// Outage revalidation: a transient Down revalidates quickly so gray
/// tiles recover on their own once the provider is back.
const DOWN_TTL: Duration = Duration::from_secs(60);

/// Cache TTL for a resolved result: hits live a day, definitive misses 30
/// minutes, transient outages 60 seconds. What counts as a hit follows the
/// request: a track/album lookup hit when it found a cover, an artist-only
/// lookup when it found an artist image. An artist-only miss is still a
/// miss — caching it for the hit TTL pinned gray tiles for a full day
/// after one transient provider failure, and client retries could never
/// fix it because the server kept serving the cached null.
fn cache_ttl_for(cover_requested: bool, result: &ArtworkResult, down: bool) -> Duration {
    if cover_requested {
        if result.cover_url.is_some() {
            HIT_TTL
        } else if down {
            DOWN_TTL
        } else {
            MISS_TTL
        }
    } else if result.artist_image.is_some() {
        HIT_TTL
    } else if down {
        DOWN_TTL
    } else {
        MISS_TTL
    }
}

/// Covers + artist image for one entity, cached. Never errors.
pub async fn artwork_for(artist: &str, track: Option<&str>, album: Option<&str>) -> ArtworkResult {
    let key = cache_key(artist, track, album);
    if let Some(hit) = cache_get(&key) {
        return hit;
    }
    let ((cover_url, down), artist_image) = tokio::join!(
        async {
            match (track, album) {
                (Some(t), _) => track_cover(artist, t, album).await,
                (None, Some(al)) => album_cover(artist, al).await,
                (None, None) => (None, false),
            }
        },
        deezer_artist_picture(artist),
    );
    let result = ArtworkResult {
        cover_url,
        artist_image,
    };
    // Hits cache for a day. Definitive misses cache 30min. A transient
    // outage (MB/CAA down) caches only 60s: long enough to survive one
    // page of tiles, short enough that recovery shows up on its own.
    let cover_requested = track.is_some() || album.is_some();
    let ttl = cache_ttl_for(cover_requested, &result, down);
    cache_put(&key, &result, ttl);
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
        assert_eq!(primary_artist("milet×MAN WITH A MISSION"), "milet");
        assert_eq!(primary_artist("milet✕MAN WITH A MISSION"), "milet");
        assert_eq!(primary_artist("A、B"), "A");
        assert_eq!(primary_artist("A＆B"), "A");
        assert_eq!(primary_artist("Artist X Someone"), "Artist");
        assert_eq!(primary_artist("Ride"), "Ride");
        assert_eq!(primary_artist("X Ambassadors"), "X Ambassadors");
        assert_eq!(primary_artist("Artist feat. Someone"), "Artist");
    }

    #[test]
    fn channel_guard_accepts_reordered_label_channels() {
        use super::channel_words_match;
        // Official MV: the label credit reorders and pads the artist name.
        assert!(channel_words_match(
            "Motohiro Hata",
            "HATA MOTOHIRO and UNIVERSAL MUSIC JAPAN"
        ));
        // Same-title uploads from other artists still fail.
        assert!(!channel_words_match("Motohiro Hata", "Crunchyroll"));
        assert!(!channel_words_match(
            "Motohiro Hata",
            "Moeki Harada - Topic"
        ));
        // Existing substring behavior is preserved through this helper.
        assert!(channel_words_match("milet", "milet - Topic"));
        // Short names can't go vacuous: "Ai" must not match everything
        // (`same_artist` still covers the genuine "Ai - Topic" channel).
        assert!(!channel_words_match("Ai", "Crunchyroll"));
        assert!(!channel_words_match("Ai", "Air"));
    }

    #[test]
    fn short_title_strips_tags() {
        use super::short_title;
        assert_eq!(
            short_title("MIDDLE OF THE NIGHT - GTA Online: Arena War Tape"),
            "MIDDLE OF THE NIGHT"
        );
        assert_eq!(short_title("REACH OUT (From \"eFootball\")"), "REACH OUT");
        assert_eq!(short_title("コイコガレ【初回限定盤】"), "コイコガレ");
        assert_eq!(short_title("ひとひら - Hitohira"), "ひとひら");
        assert_eq!(short_title("Alison"), "Alison");
    }

    #[test]
    fn halfwidth_folds_fullwidth_query_forms() {
        use super::halfwidth;
        assert_eq!(halfwidth("ｍｉｌｅｔ　コイコガレ！"), "milet コイコガレ!");
        assert_eq!(halfwidth("Slowdive"), "Slowdive");
        assert_eq!(halfwidth("コイコガレ"), "コイコガレ");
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
    fn artist_match_unifies_collab_separators() {
        use super::same_artist;
        assert!(same_artist(
            "milet×MAN WITH A MISSION",
            "milet & MAN WITH A MISSION"
        ));
        assert!(same_artist(
            "milet & MAN WITH A MISSION",
            "milet×MAN WITH A MISSION"
        ));
        assert!(!same_artist(
            "milet×MAN",
            "MAN WITH A MISSION & Someone Else"
        ));
        assert!(same_artist("A、B", "A & B"));
    }

    #[test]
    fn artist_match_accepts_shared_collaborators() {
        use super::same_artist;
        // Scrobbled and catalog credits list different collaborator subsets.
        assert!(same_artist(
            "The Independeners, S. Janaki, Ilaiyaraaja",
            "S. Janaki, Ilaiyaraaja & Poovachal Khader"
        ));
        assert!(!same_artist(
            "The Independeners, S. Janaki",
            "Jassie Gift & Na. Muthukumar"
        ));
    }

    #[test]
    fn cache_key_normalizes_case_and_whitespace() {
        use super::cache_key;
        let a = cache_key("  Slowdive ", Some("Alison"), None);
        let b = cache_key("slowdive", Some("  ALISON  "), None);
        assert_eq!(a, b);
        assert_ne!(a, cache_key("Slowdive", Some("Alison "), Some("X")));
    }

    #[test]
    fn cache_honors_per_entry_ttl() {
        use super::{cache_get, cache_key, cache_put, ArtworkResult};
        use std::time::Duration;
        let val = ArtworkResult::default();
        let hit_key = cache_key("ttl-hit-artist-xyz", Some("ttl-hit-track-xyz"), None);
        cache_put(&hit_key, &val, Duration::from_secs(3600));
        assert!(cache_get(&hit_key).is_some());
        let miss_key = cache_key("ttl-miss-artist-xyz", Some("ttl-miss-track-xyz"), None);
        cache_put(&miss_key, &val, Duration::ZERO);
        assert!(cache_get(&miss_key).is_none());
    }

    #[test]
    fn cache_evicts_oldest_past_cap() {
        use super::{evict_if_needed, CacheEntry, CACHE_CAP};
        use std::collections::HashMap;
        use std::time::{Duration, Instant};
        // Local map: no interference with the global cache other tests use.
        let mut map: HashMap<String, CacheEntry> = HashMap::new();
        for i in 0..(CACHE_CAP + 50) {
            map.insert(
                format!("k{i}"),
                CacheEntry {
                    at: Instant::now(),
                    ttl: Duration::from_secs(3600),
                    value: super::ArtworkResult::default(),
                },
            );
        }
        evict_if_needed(&mut map);
        assert!(map.len() <= CACHE_CAP, "len = {}", map.len());
        // Expired entries go first once the cap is hit again.
        map.insert(
            "stale".to_string(),
            CacheEntry {
                at: Instant::now() - Duration::from_secs(7200),
                ttl: Duration::from_secs(60),
                value: super::ArtworkResult::default(),
            },
        );
        for i in 0..600 {
            map.insert(
                format!("fresh{i}"),
                CacheEntry {
                    at: Instant::now(),
                    ttl: Duration::from_secs(3600),
                    value: super::ArtworkResult::default(),
                },
            );
        }
        evict_if_needed(&mut map);
        assert!(!map.contains_key("stale"));
        assert!(map.len() <= CACHE_CAP, "len = {}", map.len());
    }

    #[test]
    fn innertube_query_uses_headliner_and_title() {
        use super::innertube_query;
        assert_eq!(
            innertube_query("milet & MAN WITH A MISSION", "REACH OUT"),
            "milet REACH OUT"
        );
    }

    #[test]
    fn video_title_guard_accepts_and_rejects() {
        use super::title_matches;
        assert!(title_matches(
            "MIDDLE OF THE NIGHT",
            "Elley Duhé - Middle Of The Night (Official Video)"
        ));
        assert!(!title_matches(
            "Predator",
            "Anne-Marie x Aitch - PSYCHO (Official Video)"
        ));
        assert!(!title_matches("REACH OUT", "milet「One Touch」MUSIC VIDEO"));
        assert!(!title_matches("", "Anything"));
    }

    #[test]
    fn tube_hits_parses_renderers_and_picks_largest_thumb() {
        use super::tube_hits;
        let body = serde_json::json!({
            "contents": {
                "sectionListRenderer": {
                    "contents": [{
                        "itemSectionRenderer": {
                            "contents": [
                                {"videoRenderer": {
                                    "videoId": "abc123",
                                    "title": {"runs": [{"text": "Slowdive - Alison"}]},
                                    "longBylineText": {"runs": [{"text": "Slowdive - Topic"}]},
                                    "thumbnail": {"thumbnails": [
                                        {"url": "https://i.ytimg.com/vi/abc123/hqdefault.jpg", "width": 480},
                                        {"url": "https://i.ytimg.com/vi/abc123/maxresdefault.jpg", "width": 1280},
                                    ]},
                                }},
                                {"videoRenderer": {
                                    "videoId": "nothumb1",
                                    "title": {"runs": [{"text": "Other"}]},
                                    "ownerText": {"runs": [{"text": "Someone"}]},
                                }},
                                {"adRenderer": {}},
                            ]
                        }
                    }]
                }
            }
        });
        let hits = tube_hits(&body);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].video_id, "abc123");
        assert_eq!(hits[0].channel, "Slowdive - Topic");
        assert_eq!(
            hits[0].thumb,
            "https://i.ytimg.com/vi/abc123/maxresdefault.jpg"
        );
        // Missing thumbnails fall back to the canonical hqdefault URL.
        assert_eq!(
            hits[1].thumb,
            "https://i.ytimg.com/vi/nothumb1/hqdefault.jpg"
        );
    }

    #[test]
    fn credits_share_members_across_orders() {
        use super::shares_member;
        assert!(shares_member(
            "The Independeners, S. Janaki & Ilaiyaraaja",
            "S. Janaki, Ilaiyaraaja & Poovachal Khader"
        ));
        assert!(!shares_member("Ride", "Morcheeba"));
        assert!(!shares_member("Top Dawg Entertainment", "FLIXTERR"));
        // Short tokens ("II", "DJ") must not bridge two credits.
        assert!(!shares_member("Artist II", "Other II"));
    }

    #[test]
    fn edition_suffix_strips_store_copy() {
        use super::strip_edition_suffix;
        assert_eq!(
            strip_edition_suffix("Kiliye Kiliye (Afrobeat Mix) - Single"),
            "Kiliye Kiliye (Afrobeat Mix)"
        );
        assert_eq!(strip_edition_suffix("Souvlaki"), "Souvlaki");
    }

    #[test]
    fn album_keywords_keep_distinctive_terms() {
        use super::album_keywords;
        assert_eq!(
            album_keywords("Anime \"Kimetsu no Yaiba\" Swordsmith Village Arc Original Soundtrack"),
            vec!["kimetsu", "yaiba", "swordsmith", "village"]
        );
        assert_eq!(album_keywords("OST"), vec!["ost"]);
    }

    #[test]
    fn mb_body_ok_rejects_outages_and_errors() {
        use super::mb_body_ok;
        use reqwest::StatusCode;
        // Definitive: 200 with results, even zero.
        assert!(mb_body_ok(
            StatusCode::OK,
            &serde_json::json!({"count": 0, "releases": []})
        ));
        assert!(mb_body_ok(
            StatusCode::OK,
            &serde_json::json!({"count": 1, "releases": [{"id": "x"}]})
        ));
        // Transient: 503 busy envelope (parses as JSON, must not read as
        // "no results"), any error envelope, any non-2xx.
        assert!(!mb_body_ok(
            StatusCode::SERVICE_UNAVAILABLE,
            &serde_json::json!({"error": "The MusicBrainz web server is currently busy."})
        ));
        assert!(!mb_body_ok(
            StatusCode::OK,
            &serde_json::json!({"error": "busy"})
        ));
        assert!(!mb_body_ok(StatusCode::BAD_GATEWAY, &serde_json::json!({})));
    }

    #[test]
    fn video_title_guard_drops_packaging_words_but_keeps_precision() {
        use super::title_matches;
        // Official full-album upload missing the padding words still hits.
        assert!(title_matches(
            "Anime \"Kimetsu no Yaiba\" Swordsmith Village Arc Original Soundtrack",
            "Swordsmith Village Arc Soundtrack"
        ));
        // Tracks query with the tag-stripped title (the real call path
        // passes `short_title`), so edition tags never reach the guard.
        assert!(title_matches(
            "MIDDLE OF THE NIGHT",
            "Elley Duhé - Middle Of The Night (Official Video)"
        ));
        // Unrelated titles still rejected, even sharing one word.
        assert!(!title_matches(
            "Predator",
            "Anne-Marie x Aitch - PSYCHO (Official Video)"
        ));
        assert!(!title_matches("REACH OUT", "milet「One Touch」MUSIC VIDEO"));
        // A query that is ONLY packaging words falls back to all words.
        assert!(title_matches("OST", "OST"));
        assert!(!title_matches("", "Anything"));
    }

    #[test]
    fn cache_ttl_treats_artist_only_miss_as_miss() {
        use super::{cache_ttl_for, Artwork, ArtworkResult, DOWN_TTL, HIT_TTL, MISS_TTL};
        fn art() -> Artwork {
            Artwork {
                url: "https://example.invalid/x.jpg".into(),
                source: "test".into(),
                attribution: None,
            }
        }
        let empty = ArtworkResult::default();
        // The reported bug: an artist-only lookup that found no image is a
        // miss (30min), not a day-long gray tile after one failed fetch.
        assert_eq!(cache_ttl_for(false, &empty, false), MISS_TTL);
        assert_eq!(
            cache_ttl_for(
                false,
                &ArtworkResult {
                    artist_image: Some(art()),
                    ..Default::default()
                },
                false
            ),
            HIT_TTL
        );
        assert_eq!(cache_ttl_for(false, &empty, true), DOWN_TTL);
        // Cover-request behavior is unchanged: covers decide.
        assert_eq!(
            cache_ttl_for(
                true,
                &ArtworkResult {
                    cover_url: Some(art()),
                    ..Default::default()
                },
                false
            ),
            HIT_TTL
        );
        assert_eq!(cache_ttl_for(true, &empty, false), MISS_TTL);
        assert_eq!(cache_ttl_for(true, &empty, true), DOWN_TTL);
    }

    #[test]
    fn matching_hits_skips_unrelated_first_hit() {
        use super::{matching_hits, ArtistHit};
        // Live Deezer ranking for the collab credit: a solo artist first.
        let hits = vec![
            ArtistHit {
                id: 8623006,
                name: "Aimer".to_string(),
            },
            ArtistHit {
                id: 5797990,
                name: "MAN WITH A MISSION".to_string(),
            },
        ];
        let ids: Vec<u64> = matching_hits("milet & MAN WITH A MISSION", &hits)
            .map(|h| h.id)
            .collect();
        // Only the credit member survives — never Aimer's face on the tile.
        assert_eq!(ids, vec![5797990]);
    }

    #[test]
    fn matching_hits_keeps_exact_credit_first() {
        use super::{matching_hits, ArtistHit};
        let hits = vec![
            ArtistHit {
                id: 1362735,
                name: "Charlie Puth".to_string(),
            },
            ArtistHit {
                id: 11239321,
                name: "Charlie Puth".to_string(),
            },
        ];
        let ids: Vec<u64> = matching_hits("Charlie Puth", &hits).map(|h| h.id).collect();
        assert_eq!(ids, vec![1362735, 11239321]);
    }

    #[test]
    fn matching_hits_empty_without_credit_match() {
        use super::{matching_hits, ArtistHit};
        let hits = vec![ArtistHit {
            id: 1,
            name: "Morcheeba".to_string(),
        }];
        assert!(matching_hits("Ride", &hits).next().is_none());
        assert!(matching_hits("Ride", &[]).next().is_none());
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
