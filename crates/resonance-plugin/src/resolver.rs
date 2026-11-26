//! Identity backbone + confidence scoring (SPEC §8.1).
//!
//! Chain: local alias/cache → exact-ID lookup (MBID/ISRC) → fuzzy search
//! with confidence scoring → field-level merge with provenance. The listen
//! stays unresolved below threshold rather than mis-attributed.

use std::collections::{HashMap, HashSet};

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
    let sim = (token_similarity(track, &cand.title) + token_similarity(artist, &cand.artist)) / 2.0;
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
