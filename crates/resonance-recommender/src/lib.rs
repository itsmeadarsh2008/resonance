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
    pub typesafe_judgment: f64,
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
            + self.typesafe_judgment
    }
}

/// Cold profile (0–50 scrobbles, §6).
pub const COLD_PROFILE: WeightProfile = WeightProfile {
    onboarding_seed: 0.25,
    metadata_match: 0.22,
    embedding_similarity: 0.20,
    genre_popularity: 0.14,
    exploration_factor: 0.07,
    time_proximity: 0.07,
    listening_history: 0.0,
    personal_taste_profile: 0.0,
    playback_duration: 0.0,
    sequence_continuity: 0.0,
    collaborative_filter: 0.0,
    recency_freshness: 0.0,
    typesafe_judgment: 0.05,
};

/// Developing profile (51–500 scrobbles, §6).
pub const DEVELOPING_PROFILE: WeightProfile = WeightProfile {
    onboarding_seed: 0.0,
    metadata_match: 0.13,
    embedding_similarity: 0.10,
    genre_popularity: 0.0,
    exploration_factor: 0.07,
    time_proximity: 0.16,
    listening_history: 0.18,
    personal_taste_profile: 0.15,
    playback_duration: 0.08,
    sequence_continuity: 0.04,
    collaborative_filter: 0.03,
    recency_freshness: 0.01,
    typesafe_judgment: 0.05,
};

/// Mature profile (500+ scrobbles, §6).
pub const MATURE_PROFILE: WeightProfile = WeightProfile {
    onboarding_seed: 0.0,
    metadata_match: 0.09,
    embedding_similarity: 0.09,
    genre_popularity: 0.0,
    exploration_factor: 0.07,
    time_proximity: 0.14,
    listening_history: 0.15,
    personal_taste_profile: 0.18,
    playback_duration: 0.10,
    sequence_continuity: 0.07,
    collaborative_filter: 0.04,
    recency_freshness: 0.02,
    typesafe_judgment: 0.05,
};

/// Select the weight profile for a scrobble count.
pub fn profile_for(scrobble_count: u64) -> WeightProfile {
    match detect_phase(scrobble_count) {
        Phase::Cold => COLD_PROFILE,
        Phase::Developing => DEVELOPING_PROFILE,
        Phase::Mature => MATURE_PROFILE,
    }
}

/// Select and smoothly transition between phase profiles. The phase labels
/// change at 51 and 501 scrobbles; their weights transition over the next 20.
pub fn weights_for_count(scrobble_count: u64) -> WeightProfile {
    match scrobble_count {
        51..=70 => blend_profiles(scrobble_count - 50, COLD_PROFILE, DEVELOPING_PROFILE),
        501..=520 => blend_profiles(scrobble_count - 500, DEVELOPING_PROFILE, MATURE_PROFILE),
        n => profile_for(n),
    }
}

/// Phase profiles after session exploration modulation. Renormalization keeps
/// the weighted-score contract at a total weight of one.
pub fn weights_for_session(scrobble_count: u64, session_track_count: u64) -> WeightProfile {
    let mut profile = weights_for_count(scrobble_count);
    if detect_phase(scrobble_count) == Phase::Mature {
        let adjusted = modulate_exploration(profile.exploration_factor, session_track_count);
        let other_weight = profile.sum() - profile.exploration_factor;
        if other_weight > 0.0 {
            let scale = (1.0 - adjusted) / other_weight;
            profile.onboarding_seed *= scale;
            profile.metadata_match *= scale;
            profile.embedding_similarity *= scale;
            profile.genre_popularity *= scale;
            profile.time_proximity *= scale;
            profile.listening_history *= scale;
            profile.personal_taste_profile *= scale;
            profile.playback_duration *= scale;
            profile.sequence_continuity *= scale;
            profile.collaborative_filter *= scale;
            profile.recency_freshness *= scale;
            profile.typesafe_judgment *= scale;
        }
        profile.exploration_factor = adjusted;
    }
    profile
}

/// Blend two profiles across a 20-scrobble transition window (§3):
/// `blended = old * (1 - t) + new * t` with `t = (count % 20) / 20`.
pub fn blend_profiles(count: u64, old: WeightProfile, new: WeightProfile) -> WeightProfile {
    let t = count.min(20) as f64 / 20.0;
    let mix = |a: f64, b: f64| a * (1.0 - t) + b * t;
    WeightProfile {
        onboarding_seed: mix(old.onboarding_seed, new.onboarding_seed),
        metadata_match: mix(old.metadata_match, new.metadata_match),
        embedding_similarity: mix(old.embedding_similarity, new.embedding_similarity),
        genre_popularity: mix(old.genre_popularity, new.genre_popularity),
        exploration_factor: mix(old.exploration_factor, new.exploration_factor),
        time_proximity: mix(old.time_proximity, new.time_proximity),
        listening_history: mix(old.listening_history, new.listening_history),
        personal_taste_profile: mix(old.personal_taste_profile, new.personal_taste_profile),
        playback_duration: mix(old.playback_duration, new.playback_duration),
        sequence_continuity: mix(old.sequence_continuity, new.sequence_continuity),
        collaborative_filter: mix(old.collaborative_filter, new.collaborative_filter),
        recency_freshness: mix(old.recency_freshness, new.recency_freshness),
        typesafe_judgment: mix(old.typesafe_judgment, new.typesafe_judgment),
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

fn jaccard_strings(a: &[String], b: &[String]) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 0.0;
    }
    let mut intersection = 0usize;
    let mut union = a.len();
    for item in b {
        if a.contains(item) {
            intersection += 1;
        } else {
            union += 1;
        }
    }
    intersection as f64 / union.max(1) as f64
}

/// Normalize a cosine similarity from [-1, 1] to [0, 1].
pub fn normalized_cosine(a: &[f32], b: &[f32]) -> f64 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let (mut dot, mut norm_a, mut norm_b) = (0.0f64, 0.0f64, 0.0f64);
    for (x, y) in a.iter().zip(b) {
        let (x, y) = (*x as f64, *y as f64);
        dot += x * y;
        norm_a += x * x;
        norm_b += y * y;
    }
    if norm_a == 0.0 || norm_b == 0.0 {
        return 0.0;
    }
    ((dot / (norm_a.sqrt() * norm_b.sqrt()) + 1.0) / 2.0).clamp(0.0, 1.0)
}

/// Personal taste profile similarity: cosine mapped into [0, 1].
pub fn taste_profile_score(candidate: &[f32], profile: &[f32]) -> f64 {
    normalized_cosine(candidate, profile)
}

/// Log-normalized play count with the documented 1.5x love bonus.
pub fn listening_history_score(plays: u64, max_plays: u64, loved: bool) -> f64 {
    if plays == 0 || max_plays == 0 {
        return 0.0;
    }
    let raw = (plays as f64).ln_1p() / (max_plays as f64).ln_1p();
    (raw * if loved { 1.5 } else { 1.0 }).clamp(0.0, 1.0)
}

/// Combine direct-recency, time-of-day and weekday affinity sub-signals.
pub fn time_proximity_score(
    days_since_play: Option<f64>,
    hour_affinity: f64,
    weekday_affinity: f64,
) -> f64 {
    let recency = days_since_play
        .map(|days| 0.5f64.powf(days.max(0.0) / 14.0))
        .unwrap_or(0.0);
    ((recency + hour_affinity.clamp(0.0, 1.0) + weekday_affinity.clamp(0.0, 1.0)) / 3.0)
        .clamp(0.0, 1.0)
}

/// Deterministic metadata similarity: 40% tags, 40% genres, 20% release era.
pub fn metadata_match_score(
    candidate_tags: &[String],
    user_tags: &[String],
    candidate_genres: &[String],
    user_genres: &[String],
    era_match: f64,
) -> f64 {
    (jaccard_strings(candidate_tags, user_tags) * 0.4
        + jaccard_strings(candidate_genres, user_genres) * 0.4
        + era_match.clamp(0.0, 1.0) * 0.2)
        .clamp(0.0, 1.0)
}

/// Match an optional candidate to a user's genre and artist onboarding seeds.
pub fn onboarding_seed_score(
    candidate_genres: &[String],
    candidate_artist: &str,
    seed_genres: &[String],
    seed_artists: &[String],
    artist_similarity: f64,
) -> f64 {
    let genre = jaccard_strings(candidate_genres, seed_genres);
    let exact_artist = seed_artists
        .iter()
        .any(|artist| artist.eq_ignore_ascii_case(candidate_artist));
    (genre * 0.5 + if exact_artist { 0.3 } else { 0.0 } + artist_similarity.clamp(0.0, 1.0) * 0.2)
        .clamp(0.0, 1.0)
}

/// Collaborative score normalized against the strongest candidate.
pub fn collaborative_score(weighted_neighbour_plays: f64, max_weighted_plays: f64) -> f64 {
    if weighted_neighbour_plays <= 0.0 || max_weighted_plays <= 0.0 {
        return 0.0;
    }
    (weighted_neighbour_plays / max_weighted_plays).clamp(0.0, 1.0)
}

/// Freshness decay with a 30-day half-life.
pub fn freshness_score(age_days: Option<f64>) -> f64 {
    age_days
        .map(|days| 0.5f64.powf(days.max(0.0) / 30.0).clamp(0.0, 1.0))
        .unwrap_or(0.0)
}

/// Every documented signal, normalized to [0, 1]. Missing evidence is zero,
/// never fabricated.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct SignalScores {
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
    pub typesafe_judgment: f64,
}

impl SignalScores {
    pub fn weighted_score(&self, weights: WeightProfile) -> f64 {
        let pairs = [
            (self.onboarding_seed, weights.onboarding_seed),
            (self.metadata_match, weights.metadata_match),
            (self.embedding_similarity, weights.embedding_similarity),
            (self.genre_popularity, weights.genre_popularity),
            (self.exploration_factor, weights.exploration_factor),
            (self.time_proximity, weights.time_proximity),
            (self.listening_history, weights.listening_history),
            (self.personal_taste_profile, weights.personal_taste_profile),
            (self.playback_duration, weights.playback_duration),
            (self.sequence_continuity, weights.sequence_continuity),
            (self.collaborative_filter, weights.collaborative_filter),
            (self.recency_freshness, weights.recency_freshness),
            (self.typesafe_judgment, weights.typesafe_judgment),
        ];
        pairs
            .into_iter()
            .map(|(score, weight)| score.clamp(0.0, 1.0) * weight.max(0.0))
            .sum::<f64>()
            .clamp(0.0, 1.0)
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
        if artist_count
            .get(&(window, track.artist_id.as_str()))
            .copied()
            .unwrap_or(0)
            >= MAX_ARTIST
        {
            continue;
        }
        if track
            .genres
            .iter()
            .any(|g| genre_count.get(&(window, g.as_str())).copied().unwrap_or(0) >= MAX_GENRE)
        {
            continue;
        }
        *artist_count
            .entry((window, track.artist_id.as_str()))
            .or_insert(0) += 1;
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
            assert!(
                (profile.sum() - 1.0).abs() < 1e-9,
                "sum = {}",
                profile.sum()
            );
        }
        for count in [0, 50, 51, 60, 70, 500, 501, 510, 520, 900] {
            assert!((weights_for_count(count).sum() - 1.0).abs() < 1e-9);
            assert!((weights_for_session(count, 25).sum() - 1.0).abs() < 1e-9);
        }
    }

    #[test]
    fn blend_interpolates_linearly() {
        let blended = blend_profiles(10, COLD_PROFILE, DEVELOPING_PROFILE);
        // t = 10/20 = 0.5 → midpoint of listening_history (0.0 → 0.18).
        assert!((blended.listening_history - 0.09).abs() < 1e-9);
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

    #[test]
    fn phase_transition_weights_reach_the_new_profile() {
        assert_eq!(weights_for_count(50), COLD_PROFILE);
        assert_eq!(weights_for_count(70), DEVELOPING_PROFILE);
        assert_eq!(weights_for_count(500), DEVELOPING_PROFILE);
        assert_eq!(weights_for_count(520), MATURE_PROFILE);
        assert!((weights_for_count(60).listening_history - 0.09).abs() < 1e-9);
    }

    #[test]
    fn similarity_and_behavior_signals_are_bounded_and_sensible() {
        assert_eq!(normalized_cosine(&[1.0, 0.0], &[1.0, 0.0]), 1.0);
        assert_eq!(normalized_cosine(&[1.0, 0.0], &[-1.0, 0.0]), 0.0);
        assert_eq!(normalized_cosine(&[1.0], &[1.0, 2.0]), 0.0);
        assert_eq!(listening_history_score(0, 10, true), 0.0);
        assert_eq!(listening_history_score(10, 10, true), 1.0);
        assert!(time_proximity_score(Some(0.0), 0.0, 0.0) > 0.3);
        assert_eq!(freshness_score(Some(30.0)), 0.5);
        assert_eq!(collaborative_score(0.0, 3.0), 0.0);
    }

    #[test]
    fn signal_mix_applies_weights_without_inventing_missing_signals() {
        let seed_score = SignalScores {
            onboarding_seed: 1.0,
            ..SignalScores::default()
        };
        assert_eq!(
            seed_score.weighted_score(COLD_PROFILE),
            COLD_PROFILE.onboarding_seed
        );
        assert_eq!(SignalScores::default().weighted_score(MATURE_PROFILE), 0.0);
        let metadata = metadata_match_score(
            &["shoegaze".into()],
            &["shoegaze".into(), "indie".into()],
            &[],
            &[],
            0.5,
        );
        assert!(metadata > 0.0 && metadata < 1.0);
        assert_eq!(
            onboarding_seed_score(
                &["ambient".into()],
                "Slowdive",
                &["ambient".into()],
                &["slowdive".into()],
                0.0
            ),
            0.8
        );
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
        let window0_a1 = out.iter().take(10).filter(|t| t.artist_id == "a1").count();
        assert!(window0_a1 <= 2, "window0 a1 = {window0_a1}");
    }

    #[test]
    fn global_plays_break_ties_only() {
        let lo = ScoredTrack {
            global_plays: 5,
            ..track("lo", "a", &["x"], 0.9)
        };
        let hi = ScoredTrack {
            global_plays: 500,
            ..track("hi", "b", &["y"], 0.9)
        };
        let out = apply_diversity_gate(&[lo, hi], 2);
        assert_eq!(out[0].track_id, "hi");
    }
}
