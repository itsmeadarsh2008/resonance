//! Identity backbone + confidence scoring (SPEC §8.1).
//!
//! Chain: local alias/cache → exact-ID lookup (MBID/ISRC) → fuzzy search
//! with confidence scoring → field-level merge with provenance. The listen
//! stays unresolved below threshold rather than mis-attributed.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::provider::{Candidate, MetadataProvider, SearchQuery};

/// Normalized metadata model (SPEC §8.2, resolver-relevant subset).
#[derive(Debug, Clone, Default)]
pub struct ResolvedEntity {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_ms: Option<u64>,
    /// scheme → value (mbid, isrc, tidal, …).
    pub ids: HashMap<String, String>,
    /// field → provider that supplied it.
    pub provenance: HashMap<String, String>,
    pub confidence: f64,
}

fn tokens(s: &str) -> HashSet<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_string())
        .collect()
}

fn token_similarity(a: &str, b: &str) -> f64 {
    let (ta, tb) = (tokens(a), tokens(b));
    if ta.is_empty() || tb.is_empty() {
        return 0.0;
    }
    let inter = ta.intersection(&tb).count() as f64;
    let union = ta.union(&tb).count() as f64;
    inter / union
}

/// Confidence for one candidate: title+artist similarity (0.7),
/// album (0.1), duration within ±3 s (0.2).
pub fn confidence(
    artist: &str,
    track: &str,
    album: Option<&str>,
    duration_ms: Option<u64>,
    cand: &Candidate,
) -> f64 {
    confidence_with_artist_score(
        token_similarity(artist, &cand.artist),
        track,
        album,
        duration_ms,
        cand,
    )
}

fn confidence_with_artist_score(
    artist_sim: f64,
    track: &str,
    album: Option<&str>,
    duration_ms: Option<u64>,
    cand: &Candidate,
) -> f64 {
    let sim = (token_similarity(track, &cand.title) + artist_sim) / 2.0;
    let mut score = sim * 0.7;
    if let (Some(want), Some(got)) = (album, cand.album.as_deref()) {
        score += token_similarity(want, got) * 0.1;
    }
    if let (Some(want), Some(got)) = (duration_ms, cand.duration_ms) {
        let delta = want.abs_diff(got);
        if delta <= 3000 {
            score += 0.2 * (1.0 - delta as f64 / 3000.0);
        }
    }
    score.clamp(0.0, 1.0)
}

/// True when either name uses CJK script (hiragana, katakana, kanji):
/// token overlap is meaningless across scripts, so CJK credits compare
/// whitespace-blind instead.
pub fn has_cjk(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(c,
        '\u{3040}'..='\u{309F}' | '\u{30A0}'..='\u{30FF}' | '\u{3400}'..='\u{4DBF}'
        | '\u{4E00}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}')
    })
}

/// CJK-tolerant credit equality: "秦基博" and "秦 基博" name the same
/// artist even though no token overlaps. Whitespace is not a word
/// boundary in CJK, so containment on the spaceless forms decides.
pub fn cjk_artist_match(a: &str, b: &str) -> bool {
    fn spaceless(s: &str) -> String {
        s.split_whitespace().collect::<String>().to_lowercase()
    }
    let (a, b) = (spaceless(a), spaceless(b));
    !a.is_empty() && !b.is_empty() && (a.contains(&b) || b.contains(&a))
}

/// Artist similarity across scripts: the best of token overlap and, when
/// either side uses CJK script, the whitespace-blind CJK comparison.
/// "Motohiro Hata" never token-matches "秦 基博", but the alias "秦基博"
/// matches it exactly.
pub fn artist_similarity_across_scripts(names: &[&str], candidate: &str) -> f64 {
    let mut best = 0.0f64;
    for name in names {
        best = best.max(token_similarity(name, candidate));
        if (has_cjk(name) || has_cjk(candidate)) && cjk_artist_match(name, candidate) {
            best = best.max(1.0);
        }
    }
    best
}

/// Confidence for an explicitly pinned provider lookup, allowing any known
/// name of the artist: catalogs credit Japanese domestic artists in kanji
/// ("秦 基博") while scrobbles use romaji ("Motohiro Hata"), and neither
/// token set overlaps. Same formula and threshold as [`confidence` — the
/// caller supplies the alias set (see `artist_aliases`).
pub fn confidence_with_aliases(
    artist: &str,
    aliases: &[String],
    track: &str,
    album: Option<&str>,
    duration_ms: Option<u64>,
    cand: &Candidate,
) -> f64 {
    let mut names: Vec<&str> = Vec::with_capacity(aliases.len() + 1);
    names.push(artist);
    names.extend(aliases.iter().map(String::as_str));
    confidence_with_artist_score(
        artist_similarity_across_scripts(&names, &cand.artist),
        track,
        album,
        duration_ms,
        cand,
    )
}

type AliasCache = Mutex<HashMap<String, (Instant, ArtistNames)>>;
static ALIAS_CACHE: OnceLock<AliasCache> = OnceLock::new();
/// Alias entries live a day (stage names are stable); cap the map like the
/// artwork cache.
const ALIAS_TTL: Duration = Duration::from_secs(24 * 3600);
const ALIAS_CACHE_CAP: usize = 1000;

fn alias_cache_get(artist: &str) -> Option<ArtistNames> {
    let map = ALIAS_CACHE.get_or_init(AliasCache::default);
    let guard = map.lock().ok()?;
    let (at, names) = guard.get(artist)?;
    if at.elapsed() > ALIAS_TTL {
        return None;
    }
    Some(ArtistNames {
        all: names.all.clone(),
        ja_label: names.ja_label.clone(),
        en_label: names.en_label.clone(),
    })
}

fn alias_cache_put(artist: &str, names: ArtistNames) {
    let map = ALIAS_CACHE.get_or_init(AliasCache::default);
    if let Ok(mut guard) = map.lock() {
        if guard.len() >= ALIAS_CACHE_CAP {
            guard.retain(|_, (at, _)| at.elapsed() <= ALIAS_TTL);
        }
        guard.insert(artist.to_string(), (Instant::now(), names));
    }
}

/// Other known names of an artist across scripts (romaji "Motohiro Hata"
/// ↔ kanji "秦基博" + hiragana readings), via Wikidata labels/aliases.
///
/// Only used for explicitly pinned provider lookups — never the automatic
/// attribution path, which must stay conservative. Results are cached a
/// day; any transport failure yields an empty set (today's behavior).
pub async fn artist_aliases(artist: &str) -> Vec<String> {
    artist_names(artist).await.all
}

/// Cross-script names with their Japanese label split out: the alias list
/// scores candidates, while `ja_label`/`en_label` drive extra search
/// formulations. The label (not a free-form alias like a concert name) is
/// the only safe native-script query term.
#[derive(Debug, Default, Clone)]
pub struct ArtistNames {
    pub all: Vec<String>,
    pub ja_label: Option<String>,
    pub en_label: Option<String>,
}

pub async fn artist_names(artist: &str) -> ArtistNames {
    let artist = artist.trim();
    if artist.is_empty() {
        return ArtistNames::default();
    }
    if let Some(hit) = alias_cache_get(artist) {
        return hit;
    }
    let names = fetch_wikidata_names(artist).await.unwrap_or_default();
    alias_cache_put(artist, names.clone());
    names
}

/// Wikidata `wbsearchentities` (English) → `wbgetentities` labels/aliases.
/// The entity is accepted only when its English label closely matches the
/// query, so "Hata" alone never adopts a stranger's kanji name.
async fn fetch_wikidata_names(artist: &str) -> Option<ArtistNames> {
    #[derive(serde::Deserialize)]
    struct SearchHit {
        id: String,
    }
    #[derive(serde::Deserialize)]
    struct SearchBody {
        search: Vec<SearchHit>,
    }
    let search: SearchBody = super::provider::http_client()
        .get("https://www.wikidata.org/w/api.php")
        .query(&[
            ("action", "wbsearchentities"),
            ("search", artist),
            ("language", "en"),
            ("limit", "3"),
            ("format", "json"),
        ])
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()?;
    let entity = search.search.into_iter().next()?.id;
    #[derive(serde::Deserialize)]
    struct Label {
        value: String,
    }
    #[derive(serde::Deserialize)]
    struct Entity {
        labels: HashMap<String, Label>,
        #[serde(default)]
        aliases: HashMap<String, Vec<Label>>,
    }
    #[derive(serde::Deserialize)]
    struct EntitiesBody {
        entities: HashMap<String, Entity>,
    }
    let body: EntitiesBody = super::provider::http_client()
        .get("https://www.wikidata.org/w/api.php")
        .query(&[
            ("action", "wbgetentities"),
            ("ids", entity.as_str()),
            ("props", "labels|aliases"),
            ("languages", "en|ja"),
            ("format", "json"),
        ])
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()?;
    let entity = body.entities.into_values().next()?;
    // Precision gate: the entity's English name must be the queried
    // artist, not a coincidental partial match.
    let en_label = entity.labels.get("en").map(|label| label.value.as_str())?;
    if token_similarity(artist, en_label) < 0.8 {
        return None;
    }
    let mut names = vec![en_label.to_string()];
    for lang in ["ja", "en"] {
        if let Some(label) = entity.labels.get(lang) {
            names.push(label.value.clone());
        }
        if let Some(aliases) = entity.aliases.get(lang) {
            names.extend(aliases.iter().map(|alias| alias.value.clone()));
        }
    }
    names.sort();
    names.dedup();
    Some(ArtistNames {
        all: names,
        ja_label: entity.labels.get("ja").map(|label| label.value.clone()),
        en_label: Some(en_label.to_string()),
    })
}

/// Below this the listen stays unresolved — never mis-attributed (§8.1).
pub const RESOLVE_THRESHOLD: f64 = 0.5;

/// Resolve raw strings against ordered providers.
pub async fn resolve(
    providers: &[Box<dyn MetadataProvider>],
    artist: &str,
    track: &str,
    album: Option<&str>,
    duration_ms: Option<u64>,
    isrc: Option<&str>,
) -> Vec<Candidate> {
    let mut scored: Vec<Candidate> = Vec::new();
    // Exact-ID lookup first.
    if let Some(isrc) = isrc {
        for p in providers {
            if let Ok(mut hits) = p.lookup_isrc(isrc).await {
                for c in hits.drain(..) {
                    let mut c = c;
                    c.confidence = 0.95;
                    scored.push(c);
                }
            }
        }
    }
    // Fuzzy search (skip when no artist/track was provided, e.g. ISRC-only lookup).
    if !artist.trim().is_empty() || !track.trim().is_empty() {
        let query = SearchQuery {
            artist: artist.to_string(),
            track: track.to_string(),
            album: album.map(|s| s.to_string()),
            limit: 5,
        };
        for p in providers {
            match p.search(&query).await {
                Ok(hits) => {
                    for mut c in hits {
                        c.confidence = confidence(artist, track, album, duration_ms, &c);
                        if c.confidence >= RESOLVE_THRESHOLD {
                            scored.push(c);
                        }
                    }
                }
                Err(_) => continue, // breaker/governor counts it; chain continues (§8.4)
            }
        }
    }
    scored.sort_by(|a, b| {
        b.confidence
            .partial_cmp(&a.confidence)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    scored.dedup_by(|a, b| a.provider == b.provider && a.title == b.title && a.artist == b.artist);
    scored
}

/// Field-level merge with provenance: title from the top candidate,
/// IDs unioned, genres unioned (SPEC §8.1 merge policy).
pub fn merge(mut candidates: Vec<Candidate>) -> Option<ResolvedEntity> {
    candidates.sort_by(|a, b| {
        b.confidence
            .partial_cmp(&a.confidence)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let top = candidates.first()?.clone();
    let mut ids = HashMap::new();
    let mut genres: HashSet<String> = HashSet::new();
    for c in &candidates {
        // Candidates are sorted by descending confidence, so the first value
        // for an ID scheme comes from the best match. Keep it: a lower-ranked
        // edition (e.g. an acoustic version) must not overwrite the top ISRC.
        for (k, v) in &c.ids {
            ids.entry(k.clone()).or_insert_with(|| v.clone());
        }
        genres.extend(c.genres.iter().cloned());
    }
    let mut provenance = HashMap::new();
    provenance.insert("title".to_string(), top.provider.clone());
    provenance.insert("artist".to_string(), top.provider.clone());
    Some(ResolvedEntity {
        title: top.title,
        artist: top.artist,
        album: top.album,
        duration_ms: top.duration_ms,
        ids,
        provenance,
        confidence: top.confidence,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(title: &str, artist: &str) -> Candidate {
        Candidate {
            title: title.into(),
            artist: artist.into(),
            ..Default::default()
        }
    }

    #[test]
    fn confidence_rewards_exact_and_duration() {
        let c = Candidate {
            duration_ms: Some(200_000),
            album: Some("Souvlaki".into()),
            ..cand("Alison", "Slowdive")
        };
        assert!(confidence("Slowdive", "Alison", Some("Souvlaki"), Some(200_500), &c) > 0.9);
    }

    #[test]
    fn confidence_with_aliases_bridges_scripts() {
        // TIDAL-shaped hit: Japanese-credited title and artist.
        let c = cand("ひとひら", "秦 基博");
        // Baseline: romaji-vs-kanji scores nothing — the reported miss.
        assert!(confidence("Motohiro Hata", "ひとひら", None, None, &c) < RESOLVE_THRESHOLD);
        // With the Wikidata alias set the same hit clears the gate.
        let aliases = vec!["秦基博".to_string(), "はたもとひろ".to_string()];
        let score = confidence_with_aliases("Motohiro Hata", &aliases, "ひとひら", None, None, &c);
        assert!(score >= RESOLVE_THRESHOLD, "score = {score}");
        // A same-title song by another artist still fails: the alias
        // bridges the artist, it does not bless the title.
        let other = cand("Hitohira", "BLU-SWING");
        assert!(
            confidence_with_aliases("Motohiro Hata", &aliases, "ひとひら", None, None, &other)
                < RESOLVE_THRESHOLD
        );
        // And a different song by the aliased artist still fails.
        let other_track = cand("鱗", "秦 基博");
        assert!(
            confidence_with_aliases(
                "Motohiro Hata",
                &aliases,
                "ひとひら",
                None,
                None,
                &other_track
            ) < RESOLVE_THRESHOLD
        );
    }

    #[test]
    fn cjk_credits_compare_whitespace_blind() {
        assert!(cjk_artist_match("秦基博", "秦 基博"));
        assert!(cjk_artist_match("秦 基博", "秦基博"));
        assert!(!cjk_artist_match("秦基博", "米津玄師"));
        assert!(!cjk_artist_match("", "秦基博"));
        assert!(!cjk_artist_match("秦基博", ""));
        assert!(!has_cjk("Motohiro Hata"));
        assert!(has_cjk("秦 基博"));
        assert!(has_cjk("ひとひら"));
    }

    #[test]
    fn confidence_rejects_wrong_track() {
        let c = cand(
            "Completely Different Song Title Here",
            "Someone Else Entirely",
        );
        assert!(confidence("Slowdive", "Alison", None, None, &c) < RESOLVE_THRESHOLD);
    }

    #[test]
    fn merge_unions_ids_with_provenance() {
        let mut a = cand("Alison", "Slowdive");
        a.confidence = 0.9;
        a.provider = "musicbrainz".into();
        a.ids.insert("mbid".into(), "m1".into());
        let mut b = cand("Alison", "Slowdive");
        b.confidence = 0.7;
        b.provider = "deezer".into();
        b.ids.insert("isrc".into(), "US1".into());
        let m = merge(vec![b, a]).unwrap();
        assert_eq!(m.ids.len(), 2);
        assert_eq!(m.provenance.get("title").unwrap(), "musicbrainz");
    }

    #[test]
    fn merge_prefers_top_candidate_for_conflicting_ids() {
        let mut top = cand("Azizam", "Ed Sheeran");
        top.confidence = 0.9;
        top.provider = "tidal".into();
        top.ids.insert("isrc".into(), "GBAHS2500081".into());
        let mut acoustic = cand("Azizam (Acoustic)", "Ed Sheeran");
        acoustic.confidence = 0.7;
        acoustic.provider = "tidal".into();
        acoustic.ids.insert("isrc".into(), "GBAHS2500286".into());
        let m = merge(vec![acoustic, top]).unwrap();
        assert_eq!(m.ids.get("isrc").map(String::as_str), Some("GBAHS2500081"));
    }
}
