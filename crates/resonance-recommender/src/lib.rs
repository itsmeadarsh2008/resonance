//! Audra v2 recommendation engine (references/recommendation-algorithm.md).
//!
//! Three user phases (cold / developing / mature) select a weight profile;
//! scored candidates pass through a post-score diversity gate. Global
//! popularity is retired from scoring — it survives only as a tie-breaker.

use serde::{Deserialize, Serialize};

/// User phase by total scrobble count: cold 0–50, developing 51–500,
/// mature 500+ (§3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Cold,
    Developing,
    Mature,
}

/// Detect the phase for a scrobble count.
pub fn detect_phase(scrobble_count: u64) -> Phase {
    if scrobble_count <= 50 {
        Phase::Cold
    } else if scrobble_count <= 500 {
        Phase::Developing
    } else {
        Phase::Mature
    }
}

/// Weight profile: every field is a 0.0–1.0 share; all shares sum to 1.0.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WeightProfile {
    pub onboarding_seed: f64,
    pub metadata_match: f64,
    pub embedding_similarity: f64,
    pub genre_popularity: f64,
    pub exploration_factor: f64,
    pub time_proximity: f64,
    pub listening_history: f64,
    pub personal_taste_profile: f64,
    pub playback_duration: f64,
    pub sequence_continuity: f64,
    pub collaborative_filter: f64,
    pub recency_freshness: f64,
}

impl WeightProfile {
    /// Sum of all weights (must be 1.0 for a valid profile).
    pub fn sum(&self) -> f64 {
        self.onboarding_seed
            + self.metadata_match
            + self.embedding_similarity
            + self.genre_popularity
            + self.exploration_factor
            + self.time_proximity
            + self.listening_history
            + self.personal_taste_profile
            + self.playback_duration
            + self.sequence_continuity
            + self.collaborative_filter
            + self.recency_freshness
    }
}

/// Cold profile (0–50 scrobbles, §6).
pub const COLD_PROFILE: WeightProfile = WeightProfile {
    onboarding_seed: 0.25,
    metadata_match: 0.22,
    embedding_similarity: 0.20,
    genre_popularity: 0.14,
    exploration_factor: 0.12,
    time_proximity: 0.07,
    listening_history: 0.0,
    personal_taste_profile: 0.0,
    playback_duration: 0.0,
    sequence_continuity: 0.0,
    collaborative_filter: 0.0,
    recency_freshness: 0.0,
};

/// Developing profile (51–500 scrobbles, §6).
pub const DEVELOPING_PROFILE: WeightProfile = WeightProfile {
    onboarding_seed: 0.0,
    metadata_match: 0.13,
    embedding_similarity: 0.10,
    genre_popularity: 0.0,
    exploration_factor: 0.07,
    time_proximity: 0.16,
    listening_history: 0.20,
    personal_taste_profile: 0.18,
    playback_duration: 0.08,
    sequence_continuity: 0.04,
    collaborative_filter: 0.03,
    recency_freshness: 0.01,
};

/// Mature profile (500+ scrobbles, §6).
pub const MATURE_PROFILE: WeightProfile = WeightProfile {
    onboarding_seed: 0.0,
    metadata_match: 0.09,
    embedding_similarity: 0.09,
    genre_popularity: 0.0,
    exploration_factor: 0.07,
    time_proximity: 0.15,
    listening_history: 0.17,
    personal_taste_profile: 0.20,
    playback_duration: 0.10,
    sequence_continuity: 0.07,
    collaborative_filter: 0.04,
    recency_freshness: 0.02,
};

/// Select the weight profile for a scrobble count.
pub fn profile_for(scrobble_count: u64) -> WeightProfile {
    match detect_phase(scrobble_count) {
        Phase::Cold => COLD_PROFILE,
        Phase::Developing => DEVELOPING_PROFILE,
        Phase::Mature => MATURE_PROFILE,
    }
}

/// Blend two profiles across a 20-scrobble transition window (§3):
/// `blended = old * (1 - t) + new * t` with `t = (count % 20) / 20`.
pub fn blend_profiles(count: u64, old: WeightProfile, new: WeightProfile) -> WeightProfile {
    let t = (count % 20) as f64 / 20.0;
    let mix = |a: f64, b: f64| a * (1.0 - t) + b * t;
    WeightProfile {
        onboarding_seed: mix(old.onboarding_seed, new.onboarding_seed),
        metadata_match: mix(old.metadata_match, new.metadata_match),
        embedding_similarity: mix(old.embedding_similarity, new.embedding_similarity),
        genre_popularity: mix(old.genre_popularity, new.genre_popularity),
        exploration_factor: mix(old.exploration_factor, new.exploration_factor),
        time_proximity: mix(old.time_proximity, new.time_proximity),
        listening_history: mix(old.listening_history, new.listening_history),
        personal_taste_profile: mix(
            old.personal_taste_profile,
            new.personal_taste_profile,
        ),
        playback_duration: mix(old.playback_duration, new.playback_duration),
        sequence_continuity: mix(old.sequence_continuity, new.sequence_continuity),
        collaborative_filter: mix(old.collaborative_filter, new.collaborative_filter),
        recency_freshness: mix(old.recency_freshness, new.recency_freshness),
    }
}

/// Modulate exploration weight by session length (mature only, §4.8):
/// quiet at session start (min 0.04), louder deep in a session (max 0.10).
pub fn modulate_exploration(base_weight: f64, session_track_count: u64) -> f64 {
    if session_track_count < 5 {
        (base_weight * 0.6).max(0.04)
    } else if session_track_count > 20 {
        (base_weight * 1.4).min(0.10)
    } else {
        base_weight
    }
}

/// Deterministic part of the exploration score (§4.8); the caller adds a
/// `0.0–0.05` jitter so equal-score candidates do not order deterministically.
pub fn exploration_base_score(has_played: bool, artist_familiar: bool) -> f64 {
    match (has_played, artist_familiar) {
        (false, false) => 1.0,
        (false, true) => 0.6,
        (true, _) => 0.1,
    }
}

/// Jaccard similarity on tag sets (§4.5).
pub fn jaccard(a: &[&str], b: &[&str]) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 0.0;
    }
    let (mut inter, mut union) = (0usize, a.len());
    for item in b {
        if a.contains(item) {
            inter += 1;
        } else {
            union += 1;
        }
    }
    if union == 0 {
        0.0
    } else {
        inter as f64 / union as f64
    }
}

/// A scored candidate entering the diversity gate.
#[derive(Debug, Clone)]
pub struct ScoredTrack {
    pub track_id: String,
    pub artist_id: String,
    pub genres: Vec<String>,
    pub score: f64,
    /// Global play count: tie-breaker only, never a scored signal (§5).
    pub global_plays: u64,
}

/// Post-score diversity gate (§7): per window of 10 positions, at most 2
/// tracks per artist and 3 per genre. Windows are local — an artist blocked
/// in window 0 is eligible again in window 1.
pub fn apply_diversity_gate(candidates: &[ScoredTrack], page_size: usize) -> Vec<ScoredTrack> {
    use std::collections::HashMap;
    const WINDOW: usize = 10;
    const MAX_ARTIST: usize = 2;
    const MAX_GENRE: usize = 3;

    let mut ranked: Vec<&ScoredTrack> = candidates.iter().collect();
    ranked.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.global_plays.cmp(&a.global_plays))
    });

    let mut result: Vec<ScoredTrack> = Vec::new();
    let mut artist_count: HashMap<(usize, &str), usize> = HashMap::new();
    let mut genre_count: HashMap<(usize, &str), usize> = HashMap::new();

    for track in ranked {
        if result.len() >= page_size {
            break;
        }
        let window = result.len() / WINDOW;
        if artist_count.get(&(window, track.artist_id.as_str())).copied().unwrap_or(0)
            >= MAX_ARTIST
        {
            continue;
        }
        if track.genres.iter().any(|g| {
            genre_count.get(&(window, g.as_str())).copied().unwrap_or(0) >= MAX_GENRE
        }) {
            continue;
        }
        *artist_count.entry((window, track.artist_id.as_str())).or_insert(0) += 1;
        for g in &track.genres {
            *genre_count.entry((window, g.as_str())).or_insert(0) += 1;
        }
        result.push(track.clone());
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase_boundaries() {
        assert_eq!(detect_phase(0), Phase::Cold);
        assert_eq!(detect_phase(50), Phase::Cold);
        assert_eq!(detect_phase(51), Phase::Developing);
        assert_eq!(detect_phase(500), Phase::Developing);
        assert_eq!(detect_phase(501), Phase::Mature);
    }

    #[test]
    fn all_profiles_sum_to_one() {
        for profile in [COLD_PROFILE, DEVELOPING_PROFILE, MATURE_PROFILE] {
            assert!((profile.sum() - 1.0).abs() < 1e-9, "sum = {}", profile.sum());
        }
    }

    #[test]
    fn blend_interpolates_linearly() {
        let blended = blend_profiles(10, COLD_PROFILE, DEVELOPING_PROFILE);
        // t = 10/20 = 0.5 → midpoint of listening_history (0.0 → 0.20).
        assert!((blended.listening_history - 0.10).abs() < 1e-9);
        assert!((blended.sum() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn exploration_modulation_bounds() {
        assert!((modulate_exploration(0.07, 0) - 0.042).abs() < 1e-9);
        assert_eq!(modulate_exploration(0.07, 10), 0.07);
        assert!((modulate_exploration(0.07, 25) - 0.098).abs() < 1e-9);
        // Clamp: tiny base never drops below 0.04, huge base never exceeds 0.10.
        assert_eq!(modulate_exploration(0.01, 0), 0.04);
        assert_eq!(modulate_exploration(0.50, 30), 0.10);
    }

    #[test]
    fn exploration_base_scores() {
        assert_eq!(exploration_base_score(false, false), 1.0);
        assert_eq!(exploration_base_score(false, true), 0.6);
        assert_eq!(exploration_base_score(true, false), 0.1);
    }

    #[test]
    fn jaccard_similarity() {
        assert_eq!(jaccard(&["a", "b"], &["b", "c"]), 1.0 / 3.0);
        assert_eq!(jaccard(&[], &[]), 0.0);
        assert_eq!(jaccard(&["a"], &["a"]), 1.0);
    }

    fn track(id: &str, artist: &str, genres: &[&str], score: f64) -> ScoredTrack {
        ScoredTrack {
            track_id: id.to_string(),
            artist_id: artist.to_string(),
            genres: genres.iter().map(|g| g.to_string()).collect(),
            score,
            global_plays: 0,
        }
    }

    #[test]
    fn diversity_gate_caps_artist_per_window() {
        // 5 tracks from one artist: only 2 survive in window 0, but the
        // artist is eligible again in window 1.
        let mut candidates: Vec<ScoredTrack> = (0..5)
            .map(|i| track(&format!("t{i}"), "a1", &["rock"], 1.0 - i as f64 * 0.01))
            .collect();
        for i in 5..12 {
            candidates.push(track(&format!("t{i}"), &format!("a{i}"), &["jazz"], 0.5));
        }
        let out = apply_diversity_gate(&candidates, 12);
        let window0_a1 = out
            .iter()
            .take(10)
            .filter(|t| t.artist_id == "a1")
            .count();
        assert!(window0_a1 <= 2, "window0 a1 = {window0_a1}");
    }

    #[test]
    fn global_plays_break_ties_only() {
        let lo = ScoredTrack { global_plays: 5, ..track("lo", "a", &["x"], 0.9) };
        let hi = ScoredTrack { global_plays: 500, ..track("hi", "b", &["y"], 0.9) };
        let out = apply_diversity_gate(&[lo, hi], 2);
        assert_eq!(out[0].track_id, "hi");
    }
}
