//! Audra recommendation orchestration: candidate generation, feature loading,
//! signal scoring, and post-score diversity.

use std::collections::{HashMap, HashSet};

use chrono::{Datelike, TimeZone, Timelike, Utc};
use resonance_db::recommendations::{self, Seeds, Track};
use resonance_plugin::{providers_public::Deezer, Candidate};
use resonance_recommender as audra;
use rusqlite::params;

use crate::{embeddings, errors::ApiError, state::AppState, typesafe};

const EMBEDDING_HISTORY_CAP: usize = 128;
const EMBEDDING_CANDIDATE_CAP: usize = 128;
const EMBEDDING_BATCH: usize = 128;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Recommendation {
    pub artist: String,
    pub track: String,
    pub score: f64,
    pub signal_scores: audra::SignalScores,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RecommendationSet {
    pub engine: String,
    pub source: String,
    pub phase: String,
    pub semantic_provider: String,
    #[serde(default)]
    pub has_more: bool,
    pub items: Vec<Recommendation>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct RecommendationUpdate {
    pub stage: &'static str,
    /// `false` starts a new visible batch; `true` adds this chunk at its tail.
    pub append: bool,
    /// Marks the last chunk of the final ranking.
    pub done: bool,
    pub recommendations: RecommendationSet,
}

fn emit_in_chunks<F>(
    mut recommendations: RecommendationSet,
    stage: &'static str,
    already_started: &mut bool,
    emit: &mut F,
) -> bool
where
    F: FnMut(RecommendationUpdate) -> bool,
{
    let items = std::mem::take(&mut recommendations.items);
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < items.len() {
        let remaining = items.len() - start;
        let size = if remaining == 4 { 2 } else { remaining.min(3) };
        chunks.push(&items[start..start + size]);
        start += size;
    }
    let chunk_count = chunks.len();
    for (index, chunk) in chunks.into_iter().enumerate() {
        let mut page = recommendations.clone();
        page.items = chunk.to_vec();
        if !emit(RecommendationUpdate {
            stage,
            append: *already_started,
            done: stage == "final" && index + 1 == chunk_count,
            recommendations: page,
        }) {
            return false;
        }
        *already_started = true;
    }
    true
}

#[derive(serde::Serialize, serde::Deserialize)]
struct RecommendationSnapshot {
    version: u8,
    recommendations: RecommendationSet,
}

#[derive(Debug, Clone)]
struct History {
    artist: String,
    title: String,
    plays: u64,
    last_played: i64,
    loved: bool,
    tags: Vec<String>,
    genres: Vec<String>,
    release_year: Option<i32>,
    embedding: Option<Vec<f32>>,
}

#[derive(Debug, Clone)]
struct Pick {
    track: Track,
    global_plays: u64,
}

#[derive(Clone)]
struct UserContext {
    user_id: String,
    scrobble_count: u64,
    session_track_count: u64,
    seeds: Seeds,
    history: Vec<History>,
    played_keys: HashSet<String>,
    top_artists: Vec<String>,
    picks: Vec<Pick>,
    source: &'static str,
    max_artist_plays: u64,
    collaborative_scores: HashMap<String, f64>,
    max_collaborative_score: f64,
    taste_profile: Option<Vec<f32>>,
}

fn normalize(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn key(artist: &str, title: &str) -> String {
    recommendations::track_key(artist, title)
}

fn embedding_text(artist: &str, title: &str, genres: &[String], tags: &[String]) -> String {
    let metadata = genres
        .iter()
        .chain(tags)
        .take(20)
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .collect::<Vec<_>>();
    let artist = artist.chars().take(160).collect::<String>();
    let title = title.chars().take(200).collect::<String>();
    if metadata.is_empty() {
        format!("{artist} — {title}")
    } else {
        format!(
            "{artist} — {title} [{}]",
            metadata.join(", ").chars().take(200).collect::<String>()
        )
    }
}

fn read_context(state: &AppState, user_id: &str) -> Result<UserContext, ApiError> {
    let db = state.lock_db()?;
    let count = listens::listen_count(&db, user_id).unwrap_or(0).max(0) as u64;
    let session_track_count = db
        .query_row(
            "SELECT COUNT(*) FROM listens WHERE user_id = ?1 AND listened_at >= ?2",
            params![user_id, Utc::now().timestamp() - 30 * 60],
            |row| row.get::<_, u64>(0),
        )
        .unwrap_or(0);
    let seeds = recommendations::get_seeds(&db, user_id).unwrap_or_default();
    let mut history_stmt = db
        .prepare(
            "SELECT l.raw_artist, l.raw_track, COUNT(*) AS plays, MAX(l.listened_at),
                EXISTS(SELECT 1 FROM loves v WHERE v.user_id = l.user_id
                       AND lower(trim(v.artist)) = lower(trim(l.raw_artist))
                       AND lower(trim(v.track)) = lower(trim(l.raw_track))) AS loved,
                MAX(l.duration_ms)
         FROM listens l WHERE l.user_id = ?1
         GROUP BY lower(trim(l.raw_artist)), lower(trim(l.raw_track))
         ORDER BY MAX(l.listened_at) DESC LIMIT 500",
        )
        .map_err(|_| ApiError::Internal)?;
    let raw_history = history_stmt
        .query_map(params![user_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, u64>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, bool>(4)?,
                row.get::<_, Option<i64>>(5)?,
            ))
        })
        .map_err(|_| ApiError::Internal)?
        .filter_map(Result::ok)
        .collect::<Vec<_>>();
    drop(history_stmt);

    let mut history = Vec::with_capacity(raw_history.len());
    let mut played_keys = HashSet::new();
    let mut artist_plays: HashMap<String, u64> = HashMap::new();
    for (artist, title, plays, last_played, loved, duration_ms) in raw_history {
        let track_key = key(&artist, &title);
        played_keys.insert(track_key.clone());
        *artist_plays.entry(normalize(&artist)).or_default() += plays;
        let _ = recommendations::upsert_track(
            &db,
            &artist,
            &title,
            None,
            duration_ms,
            &[],
            &[],
            None,
            None,
        );
        let catalog = recommendations::get_track(&db, &track_key, embeddings::MODEL)
            .ok()
            .flatten();
        let tags = track_tags(&db, user_id, &artist, &title);
        history.push(History {
            artist,
            title,
            plays,
            last_played,
            loved,
            tags: catalog.as_ref().map(|t| t.tags.clone()).unwrap_or(tags),
            genres: catalog
                .as_ref()
                .map(|t| t.genres.clone())
                .unwrap_or_default(),
            release_year: catalog.as_ref().and_then(|t| t.release_year),
            embedding: catalog.and_then(|t| t.embedding),
        });
    }
    let mut top_artists_stmt = db
        .prepare(
            "SELECT raw_artist FROM listens WHERE user_id = ?1
         GROUP BY lower(trim(raw_artist)) ORDER BY COUNT(*) DESC LIMIT 3",
        )
        .map_err(|_| ApiError::Internal)?;
    let top_artists = top_artists_stmt
        .query_map(params![user_id], |r| r.get::<_, String>(0))
        .map_err(|_| ApiError::Internal)?
        .filter_map(Result::ok)
        .collect::<Vec<_>>();
    drop(top_artists_stmt);

    let mut picks = Vec::new();
    let mut source = "community";
    let mut candidate_stmt = db
        .prepare(
            "SELECT l.raw_artist, l.raw_track, COUNT(*) AS plays,
                MAX(l.duration_ms), MIN(l.listened_at)
         FROM listens l
         WHERE l.user_id != ?1
           AND l.visibility = 0
           AND NOT EXISTS (
               SELECT 1 FROM listens mine WHERE mine.user_id = ?1
                 AND lower(trim(mine.raw_artist)) = lower(trim(l.raw_artist))
                 AND lower(trim(mine.raw_track)) = lower(trim(l.raw_track))
           )
         GROUP BY lower(trim(l.raw_artist)), lower(trim(l.raw_track))
         ORDER BY plays DESC, l.raw_artist COLLATE NOCASE, l.raw_track COLLATE NOCASE
         LIMIT 500",
        )
        .map_err(|_| ApiError::Internal)?;
    let rows = candidate_stmt
        .query_map(params![user_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, u64>(2)?,
                r.get::<_, Option<i64>>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })
        .map_err(|_| ApiError::Internal)?
        .filter_map(Result::ok)
        .collect::<Vec<_>>();
    drop(candidate_stmt);
    for (artist, title, global_plays, duration, first_seen) in rows {
        let track_key = recommendations::upsert_track(
            &db,
            &artist,
            &title,
            None,
            duration,
            &[],
            &[],
            None,
            None,
        )
        .map_err(|_| ApiError::Internal)?;
        if let Some(track) = recommendations::get_track(&db, &track_key, embeddings::MODEL)
            .map_err(|_| ApiError::Internal)?
        {
            picks.push(Pick {
                track: Track {
                    first_seen_at: first_seen.min(track.first_seen_at),
                    ..track
                },
                global_plays,
            });
        }
    }
    if !seeds.genres.is_empty() {
        let mut genre_stmt = db
            .prepare(
                "SELECT t.track_key, COUNT(l.id) AS global_plays
                 FROM recommendation_tracks t
                 LEFT JOIN listens l
                   ON lower(trim(l.raw_artist)) = lower(trim(t.artist))
                   AND lower(trim(l.raw_track)) = lower(trim(t.title))
                   AND l.visibility = 0
                 WHERE lower(t.genres_json) LIKE '%' || lower(?1) || '%'
                    OR lower(t.tags_json) LIKE '%' || lower(?1) || '%'
                 GROUP BY t.track_key
                 HAVING COUNT(l.id) > 0
                 ORDER BY global_plays DESC, t.first_seen_at DESC
                 LIMIT 100",
            )
            .map_err(|_| ApiError::Internal)?;
        let mut genre_keys = HashMap::new();
        for genre in seeds.genres.iter().take(5) {
            if let Ok(rows) = genre_stmt.query_map(params![genre], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, u64>(1)?))
            }) {
                for (track_key, plays) in rows.flatten() {
                    genre_keys
                        .entry(track_key)
                        .and_modify(|current: &mut u64| *current = (*current).max(plays))
                        .or_insert(plays);
                }
            }
        }
        drop(genre_stmt);
        for (track_key, global_plays) in genre_keys {
            if played_keys.contains(&track_key)
                || picks.iter().any(|pick| pick.track.key == track_key)
            {
                continue;
            }
            if let Some(track) = recommendations::get_track(&db, &track_key, embeddings::MODEL)
                .map_err(|_| ApiError::Internal)?
            {
                picks.push(Pick {
                    track,
                    global_plays,
                });
            }
        }
    }
    if picks.is_empty() {
        source = if top_artists.is_empty() {
            "needs_listens"
        } else {
            "deezer"
        };
    }
    let max_artist_plays = artist_plays.values().copied().max().unwrap_or(0);
    let mut collaborative_scores = HashMap::new();
    let mut collaborative_stmt = db.prepare(
        "WITH my_tracks AS (
             SELECT DISTINCT lower(trim(raw_artist)) || char(31) || lower(trim(raw_track)) AS track_key
             FROM listens WHERE user_id = ?1 AND visibility = 0
         ),
         my_count AS (SELECT COUNT(*) AS n FROM my_tracks),
         neighbor_stats AS (
             SELECT l.user_id,
                    COUNT(DISTINCT lower(trim(l.raw_artist)) || char(31) || lower(trim(l.raw_track))) AS total,
                    COUNT(DISTINCT CASE WHEN m.track_key IS NOT NULL
                        THEN lower(trim(l.raw_artist)) || char(31) || lower(trim(l.raw_track)) END) AS overlap
             FROM listens l
             LEFT JOIN my_tracks m ON m.track_key =
                 lower(trim(l.raw_artist)) || char(31) || lower(trim(l.raw_track))
              WHERE l.user_id != ?1 AND l.visibility = 0
             GROUP BY l.user_id HAVING overlap > 0
             ORDER BY overlap DESC LIMIT 50
         ),
         neighbor_track_plays AS (
             SELECT l.user_id,
                    lower(trim(l.raw_artist)) || char(31) || lower(trim(l.raw_track)) AS track_key,
                    COUNT(*) AS plays
             FROM listens l
             JOIN neighbor_stats n ON n.user_id = l.user_id
              WHERE l.visibility = 0 AND NOT EXISTS (
                 SELECT 1 FROM my_tracks m WHERE m.track_key =
                     lower(trim(l.raw_artist)) || char(31) || lower(trim(l.raw_track))
             )
             GROUP BY l.user_id, lower(trim(l.raw_artist)), lower(trim(l.raw_track))
         )
         SELECT p.track_key,
                SUM(n.overlap * 1.0 / (my_count.n + n.total - n.overlap) * p.plays)
         FROM neighbor_track_plays p
         JOIN neighbor_stats n ON n.user_id = p.user_id
         CROSS JOIN my_count
         GROUP BY p.track_key",
    ).map_err(|_| ApiError::Internal)?;
    let collab_rows = collaborative_stmt
        .query_map(params![user_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?))
        })
        .map_err(|_| ApiError::Internal)?
        .filter_map(Result::ok)
        .collect::<Vec<_>>();
    drop(collaborative_stmt);
    for (track_key, score) in collab_rows {
        collaborative_scores.insert(track_key, score);
    }
    let max_collaborative_score = collaborative_scores
        .values()
        .copied()
        .fold(0.0f64, f64::max);
    Ok(UserContext {
        user_id: user_id.to_string(),
        scrobble_count: count,
        session_track_count,
        seeds,
        history,
        played_keys,
        top_artists,
        picks,
        source,
        max_artist_plays,
        collaborative_scores,
        max_collaborative_score,
        taste_profile: recommendations::get_profile_embedding(
            &db,
            user_id,
            embeddings::MODEL,
            count as i64,
        )
        .ok()
        .flatten(),
    })
}

fn track_tags(db: &rusqlite::Connection, user_id: &str, artist: &str, title: &str) -> Vec<String> {
    let mut stmt = match db.prepare(
        "SELECT tag FROM user_tags WHERE user_id = ?1 AND
         ((entity_type = 'track' AND lower(trim(entity_artist)) = lower(trim(?2))
                               AND lower(trim(entity_name)) = lower(trim(?3)))
          OR (entity_type = 'artist' AND lower(trim(entity_name)) = lower(trim(?2))))",
    ) {
        Ok(stmt) => stmt,
        Err(_) => return Vec::new(),
    };
    stmt.query_map(params![user_id, artist, title], |r| r.get::<_, String>(0))
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
}

async fn add_deezer_candidates(state: &AppState, context: &mut UserContext) {
    if context.picks.len() >= 20
        || (context.top_artists.is_empty() && context.seeds.artists.is_empty())
    {
        return;
    }
    let mut tasks = tokio::task::JoinSet::new();
    let mut artists = context
        .top_artists
        .iter()
        .chain(context.seeds.artists.iter())
        .cloned()
        .collect::<Vec<_>>();
    artists.sort_by_key(|artist| normalize(artist));
    artists.dedup_by_key(|artist| normalize(artist));
    for artist in artists.into_iter().take(6) {
        tasks.spawn(async move { Deezer.artist_radio(&artist, 50).await });
    }
    let mut found = HashMap::<String, Candidate>::new();
    while let Some(result) = tasks.join_next().await {
        if let Ok(Ok(items)) = result {
            for item in items {
                let track_key = key(&item.artist, &item.title);
                if context.played_keys.contains(&track_key) {
                    continue;
                }
                found.entry(track_key).or_insert(item);
            }
        }
    }
    if found.is_empty() {
        if context.source == "deezer" {
            context.source = "unavailable";
        }
        return;
    }
    let Ok(db) = state.lock_db() else {
        return;
    };
    for (track_key, item) in found {
        let genres = item.genres.clone();
        let _ = recommendations::upsert_track(
            &db,
            &item.artist,
            &item.title,
            item.album.as_deref(),
            item.duration_ms.map(|d| d as i64),
            &genres,
            &[],
            item.release_year,
            Some("deezer"),
        );
        if let Ok(Some(track)) = recommendations::get_track(&db, &track_key, embeddings::MODEL) {
            context.picks.push(Pick {
                track,
                global_plays: 0,
            });
        }
    }
    context.source = "mixed";
}

async fn fill_embeddings(state: &AppState, context: &mut UserContext) {
    let Ok(api_key) = std::env::var("JINA_API_KEY") else {
        return;
    };
    let mut missing: Vec<(String, String)> = Vec::new();
    let history_start = context.history.len().saturating_sub(EMBEDDING_HISTORY_CAP);
    for item in &context.history[history_start..] {
        if item.embedding.is_none() {
            missing.push((
                key(&item.artist, &item.title),
                embedding_text(&item.artist, &item.title, &item.genres, &item.tags),
            ));
        }
    }
    for item in context.picks.iter().take(EMBEDDING_CANDIDATE_CAP) {
        if item.track.embedding.is_none() {
            missing.push((
                item.track.key.clone(),
                embedding_text(
                    &item.track.artist,
                    &item.track.title,
                    &item.track.genres,
                    &item.track.tags,
                ),
            ));
        }
    }
    let mut generated = HashMap::<String, Vec<f32>>::new();
    for batch in missing.chunks(EMBEDDING_BATCH) {
        let input = batch
            .iter()
            .map(|(_, text)| text.clone())
            .collect::<Vec<_>>();
        let Ok(vectors) = embeddings::embed_batch(&api_key, &input).await else {
            return;
        };
        generated.extend(
            batch
                .iter()
                .zip(vectors)
                .map(|((track_key, _), vector)| (track_key.clone(), vector)),
        );
    }
    if let Ok(db) = state.lock_db() {
        for (track_key, vector) in &generated {
            let _ = recommendations::set_embedding(&db, track_key, embeddings::MODEL, vector);
        }
    }
    for item in &mut context.history {
        if item.embedding.is_none() {
            item.embedding = generated.get(&key(&item.artist, &item.title)).cloned();
        }
    }
    for item in &mut context.picks {
        if item.track.embedding.is_none() {
            item.track.embedding = generated.get(&item.track.key).cloned();
        }
    }
}

fn weighted_centroid(history: &[History]) -> Option<Vec<f32>> {
    let now = Utc::now().timestamp();
    let mut sum: Option<Vec<f64>> = None;
    let mut total_weight = 0.0;
    for track in history.iter().rev() {
        let Some(vector) = track.embedding.as_ref() else {
            continue;
        };
        let age_days = (now - track.last_played).max(0) as f64 / 86_400.0;
        let weight = if age_days <= 30.0 {
            3.0
        } else if age_days >= 180.0 {
            1.0
        } else {
            3.0 - 2.0 * (age_days - 30.0) / 150.0
        };
        let acc = sum.get_or_insert_with(|| vec![0.0; vector.len()]);
        if acc.len() != vector.len() {
            continue;
        }
        for (accumulator, value) in acc.iter_mut().zip(vector) {
            *accumulator += *value as f64 * weight;
        }
        total_weight += weight;
    }
    let sum = sum?;
    (total_weight > 0.0).then(|| {
        sum.into_iter()
            .map(|value| (value / total_weight) as f32)
            .collect()
    })
}

async fn judge_candidates(
    context: &UserContext,
    requested_limit: usize,
) -> Result<HashMap<String, (f64, f64, f64)>, ApiError> {
    let api_key = std::env::var("TYPESAFE_API_KEY").map_err(|_| ApiError::Internal)?;
    let client = typesafe::http_client().map_err(|_| ApiError::Internal)?;
    let now = Utc::now().timestamp();
    let history = context
        .history
        .iter()
        .take(20)
        .map(|track| {
            serde_json::json!({
                "artist": track.artist,
                "track": track.title,
                "plays": track.plays,
                "genres": track.genres,
                "tags": track.tags,
            })
        })
        .collect::<Vec<_>>();
    let session = context
        .history
        .iter()
        .filter(|track| now - track.last_played <= 30 * 60)
        .take(10)
        .map(|track| {
            serde_json::json!({
                "artist": track.artist,
                "track": track.title,
                "genres": track.genres,
                "tags": track.tags,
            })
        })
        .collect::<Vec<_>>();
    let user_taste = serde_json::json!({
        "seed_genres": context.seeds.genres,
        "seed_artists": context.seeds.artists,
        "top_artists": context.top_artists,
        "listening_history": history,
        "current_session": session,
    });

    // Cheap local ranking caps Jev calls while preserving candidate generation
    // and final weighted sorting in code. Jev only re-ranks this shortlist.
    let mut shortlist = context.picks.iter().collect::<Vec<_>>();
    shortlist.sort_by(|left, right| {
        right
            .global_plays
            .cmp(&left.global_plays)
            .then_with(|| left.track.key.cmp(&right.track.key))
    });
    shortlist.truncate(requested_limit.max(10).min(40));

    let semaphore = std::sync::Arc::new(tokio::sync::Semaphore::new(8));
    let mut tasks = tokio::task::JoinSet::new();
    let model = typesafe::model();
    for pick in shortlist {
        let permit = semaphore
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| ApiError::Internal)?;
        let client = client.clone();
        let api_key = api_key.clone();
        let model = model.clone();
        let user_taste = user_taste.clone();
        let candidate = serde_json::json!({
            "artist": pick.track.artist,
            "track": pick.track.title,
            "album": pick.track.album,
            "genres": pick.track.genres,
            "tags": pick.track.tags,
            "release_year": pick.track.release_year,
        });
        let track_key = pick.track.key.clone();
        tasks.spawn(async move {
            let _permit = permit;
            let result = tokio::time::timeout(
                std::time::Duration::from_secs(30),
                typesafe::judge_candidate(&client, &api_key, &model, &user_taste, &candidate),
            )
            .await
            .map_err(|_| "TypeSafe request timed out".to_string())
            .and_then(|result| result);
            (track_key, result)
        });
    }

    let mut scores = HashMap::new();
    while let Some(result) = tasks.join_next().await {
        let (track_key, scores_for_track) = result.map_err(|_| ApiError::Internal)?;
        scores.insert(track_key, scores_for_track.map_err(|_| ApiError::Internal)?);
    }
    Ok(scores)
}

fn hour_and_weekday_affinity(history: &[History], artist: &str, now: i64) -> (f64, f64) {
    let matching = history
        .iter()
        .filter(|item| normalize(&item.artist) == normalize(artist))
        .collect::<Vec<_>>();
    if matching.is_empty() {
        return (0.0, 0.0);
    }
    let current = Utc.timestamp_opt(now, 0).single();
    let Some(current) = current else {
        return (0.0, 0.0);
    };
    let hour_plays = matching
        .iter()
        .filter(|item| {
            Utc.timestamp_opt(item.last_played, 0)
                .single()
                .map(|time| time.hour() == current.hour())
                .unwrap_or(false)
        })
        .count();
    let weekday_plays = matching
        .iter()
        .filter(|item| {
            Utc.timestamp_opt(item.last_played, 0)
                .single()
                .map(|time| time.weekday() == current.weekday())
                .unwrap_or(false)
        })
        .count();
    (
        hour_plays as f64 / matching.len() as f64,
        weekday_plays as f64 / matching.len() as f64,
    )
}

fn page_ranked<T>(ranked: Vec<T>, offset: usize, limit: usize) -> (Vec<T>, bool) {
    let has_more = ranked.len() > offset.saturating_add(limit);
    (
        ranked.into_iter().skip(offset).take(limit).collect(),
        has_more,
    )
}

fn page_recommendations(
    mut ranked: RecommendationSet,
    offset: usize,
    limit: usize,
) -> RecommendationSet {
    ranked.items.truncate(500);
    let (items, has_more) = page_ranked(ranked.items, offset, limit);
    ranked.items = items;
    ranked.has_more = has_more;
    ranked
}

fn score_context(
    context: UserContext,
    limit: usize,
    offset: usize,
    semantic_scores: &HashMap<String, (f64, f64, f64)>,
    semantic_provider: &str,
) -> RecommendationSet {
    let now = Utc::now().timestamp();
    let weights = audra::weights_for_session(context.scrobble_count, context.session_track_count);
    let max_candidate_plays = context
        .picks
        .iter()
        .map(|pick| pick.global_plays)
        .max()
        .unwrap_or(0);
    let artist_plays: HashMap<String, u64> = {
        let mut map = HashMap::new();
        for item in &context.history {
            *map.entry(normalize(&item.artist)).or_default() += item.plays;
        }
        map
    };
    let loved_artists: HashSet<String> = context
        .history
        .iter()
        .filter(|h| h.loved)
        .map(|h| normalize(&h.artist))
        .collect();
    let user_tags: Vec<String> = context
        .history
        .iter()
        .flat_map(|h| h.tags.clone())
        .map(|tag| tag.to_lowercase())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let taste_profile = context
        .taste_profile
        .clone()
        .or_else(|| weighted_centroid(&context.history));
    let recent_session = context
        .history
        .iter()
        .filter(|history| now - history.last_played <= 30 * 60)
        .take(10)
        .filter_map(|history| history.embedding.as_ref())
        .cloned()
        .collect::<Vec<_>>();
    let seed_artist_embeddings = context
        .picks
        .iter()
        .filter(|pick| {
            context
                .seeds
                .artists
                .iter()
                .any(|seed| normalize(seed) == normalize(&pick.track.artist))
        })
        .filter_map(|pick| pick.track.embedding.as_ref())
        .cloned()
        .collect::<Vec<_>>();
    let mut scored = Vec::new();
    for pick in context.picks {
        let artist_key = normalize(&pick.track.artist);
        let known_artist = artist_plays.get(&artist_key).copied().unwrap_or(0) > 0;
        let (hour_affinity, weekday_affinity) =
            hour_and_weekday_affinity(&context.history, &pick.track.artist, now);
        let last_artist_play = context
            .history
            .iter()
            .filter(|h| normalize(&h.artist) == artist_key)
            .map(|h| h.last_played)
            .max();
        let days_since = last_artist_play.map(|last| (now - last).max(0) as f64 / 86_400.0);
        let artist_count = artist_plays.get(&artist_key).copied().unwrap_or(0);
        let history_score = audra::listening_history_score(
            artist_count,
            context.max_artist_plays,
            loved_artists.contains(&artist_key),
        );
        let (typesafe_taste, typesafe_similarity, typesafe_session) = semantic_scores
            .get(&pick.track.key)
            .copied()
            .unwrap_or_default();
        let candidate_embedding = pick.track.embedding.as_deref().unwrap_or_default();
        let taste_score = taste_profile
            .as_deref()
            .map(|profile| audra::taste_profile_score(candidate_embedding, profile))
            .unwrap_or(0.0);
        let similarity_score = context
            .history
            .iter()
            .filter_map(|history| history.embedding.as_deref())
            .map(|embedding| audra::normalized_cosine(candidate_embedding, embedding))
            .fold(0.0, f64::max);
        let sequence_score = recent_session
            .iter()
            .map(|embedding| audra::normalized_cosine(candidate_embedding, embedding))
            .fold(0.0, f64::max);
        let seed_artist_similarity = seed_artist_embeddings
            .iter()
            .map(|embedding| audra::normalized_cosine(candidate_embedding, embedding))
            .fold(0.0, f64::max);
        let seed_score = audra::onboarding_seed_score(
            &pick.track.genres,
            &pick.track.artist,
            &context.seeds.genres,
            &context.seeds.artists,
            seed_artist_similarity,
        );
        let seed_genre_match =
            audra::metadata_match_score(&[], &[], &pick.track.genres, &context.seeds.genres, 0.0)
                / 0.4;
        let mut history_genres = context
            .history
            .iter()
            .flat_map(|h| h.genres.iter().cloned())
            .chain(context.seeds.genres.iter().cloned())
            .map(|genre| genre.to_lowercase())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        history_genres.sort();
        let candidate_era = pick.track.release_year.map(|year| year.div_euclid(10));
        let era_match = candidate_era
            .map(|candidate_decade| {
                let years = context
                    .history
                    .iter()
                    .filter_map(|h| h.release_year)
                    .collect::<Vec<_>>();
                if years.is_empty() {
                    0.0
                } else {
                    years
                        .iter()
                        .map(|year| {
                            (1.0 - (candidate_decade - year.div_euclid(10)).abs() as f64 / 5.0)
                                .clamp(0.0, 1.0)
                        })
                        .sum::<f64>()
                        / years.len() as f64
                }
            })
            .unwrap_or(0.0);
        let metadata_score = audra::metadata_match_score(
            &pick.track.tags,
            &user_tags,
            &pick.track.genres,
            &history_genres,
            era_match,
        );
        let freshness_days = Some((now - pick.track.first_seen_at).max(0) as f64 / 86_400.0);
        let signal_scores = audra::SignalScores {
            onboarding_seed: seed_score,
            metadata_match: metadata_score,
            embedding_similarity: similarity_score,
            genre_popularity: if audra::detect_phase(context.scrobble_count) == audra::Phase::Cold
                && seed_genre_match > 0.0
            {
                audra::collaborative_score(pick.global_plays as f64, max_candidate_plays as f64)
            } else {
                0.0
            },
            exploration_factor: audra::exploration_base_score(false, known_artist),
            time_proximity: audra::time_proximity_score(
                days_since,
                hour_affinity,
                weekday_affinity,
            ),
            listening_history: history_score,
            personal_taste_profile: taste_score,
            playback_duration: 0.0,
            sequence_continuity: sequence_score,
            typesafe_judgment: (typesafe_taste * 0.5
                + typesafe_similarity * 0.3
                + typesafe_session * 0.2)
                .clamp(0.0, 1.0),
            collaborative_filter: audra::collaborative_score(
                context
                    .collaborative_scores
                    .get(&key(&pick.track.artist, &pick.track.title))
                    .copied()
                    .unwrap_or(0.0),
                context.max_collaborative_score,
            ),
            recency_freshness: audra::freshness_score(freshness_days),
        };
        let score = signal_scores.weighted_score(weights);
        scored.push((
            audra::ScoredTrack {
                track_id: pick.track.title,
                artist_id: pick.track.artist,
                genres: pick.track.genres,
                score,
                global_plays: pick.global_plays,
            },
            signal_scores,
        ));
    }
    let by_key = scored
        .into_iter()
        .map(|(track, signals)| (key(&track.artist_id, &track.track_id), (track, signals)))
        .collect::<HashMap<_, _>>();
    let tracks = by_key
        .values()
        .map(|(track, _)| track.clone())
        .collect::<Vec<_>>();
    let ranked =
        audra::apply_diversity_gate(&tracks, offset.saturating_add(limit).saturating_add(1));
    let (ranked, has_more) = page_ranked(ranked, offset, limit);
    let items = ranked
        .into_iter()
        .filter_map(|track| {
            let (_, signals) = by_key.get(&key(&track.artist_id, &track.track_id))?;
            Some(Recommendation {
                artist: track.artist_id,
                track: track.track_id,
                score: track.score,
                signal_scores: *signals,
            })
        })
        .collect();
    RecommendationSet {
        engine: "audra-v2".into(),
        source: context.source.into(),
        phase: format!("{:?}", audra::detect_phase(context.scrobble_count)).to_lowercase(),
        semantic_provider: semantic_provider.to_string(),
        has_more,
        items,
    }
}

pub async fn build(
    state: &AppState,
    user_id: &str,
    limit: usize,
    offset: usize,
    refresh: bool,
) -> Result<RecommendationSet, ApiError> {
    build_with_updates(state, user_id, limit, offset, refresh, |_| true).await
}

/// Build recommendations while emitting provisional local rankings and the
/// final enriched ranking. Returning `false` from the callback stops work when
/// the client has disconnected.
pub async fn build_with_updates<F>(
    state: &AppState,
    user_id: &str,
    limit: usize,
    offset: usize,
    refresh: bool,
    mut emit: F,
) -> Result<RecommendationSet, ApiError>
where
    F: FnMut(RecommendationUpdate) -> bool + Send,
{
    let limit = limit.clamp(1, 100);
    let offset = offset.min(500usize.saturating_sub(limit));
    let cached = {
        let db = state.lock_db()?;
        let now = Utc::now().timestamp();
        let cached_json: Option<String> = db
            .query_row(
                "SELECT response_json FROM recommendation_cache
                 WHERE user_id = ?1 AND expires_at > ?2",
                params![user_id, now],
                |row| row.get(0),
            )
            .ok();
        cached_json
            .and_then(|value| serde_json::from_str::<RecommendationSnapshot>(&value).ok())
            .filter(|snapshot| snapshot.version == 1)
    };
    // Refresh always rebuilds the snapshot. Normal offset requests page through
    // the same cached ranking so model judgments cannot reorder tracks.
    if let Some(snapshot) = cached.filter(|_| !refresh) {
        let page = page_recommendations(snapshot.recommendations, offset, limit);
        let mut stream_started = false;
        emit_in_chunks(page.clone(), "final", &mut stream_started, &mut emit);
        return Ok(page);
    }
    let mut context = read_context(state, user_id)?;
    let mut provisional_sent = false;
    let mut stream_started = false;
    if context.picks.len() >= 20 {
        let provisional = score_context(context.clone(), 500, 0, &HashMap::new(), "local");
        if !emit_in_chunks(
            page_recommendations(provisional, offset, limit),
            "provisional",
            &mut stream_started,
            &mut emit,
        ) {
            return Ok(RecommendationSet {
                engine: "audra-v2".into(),
                source: context.source.into(),
                phase: format!("{:?}", audra::detect_phase(context.scrobble_count)).to_lowercase(),
                semantic_provider: "local".into(),
                has_more: false,
                items: Vec::new(),
            });
        }
        provisional_sent = true;
    }
    let initial_pick_count = context.picks.len();
    if context.picks.len() < 500 {
        add_deezer_candidates(state, &mut context).await;
    }
    if !context.picks.is_empty() && (!provisional_sent || context.picks.len() > initial_pick_count)
    {
        let provisional = score_context(context.clone(), 500, 0, &HashMap::new(), "local");
        if !emit_in_chunks(
            page_recommendations(provisional, offset, limit),
            "provisional",
            &mut stream_started,
            &mut emit,
        ) {
            return Ok(RecommendationSet {
                engine: "audra-v2".into(),
                source: context.source.into(),
                phase: format!("{:?}", audra::detect_phase(context.scrobble_count)).to_lowercase(),
                semantic_provider: "local".into(),
                has_more: false,
                items: Vec::new(),
            });
        }
    }
    fill_embeddings(state, &mut context).await;
    if context.taste_profile.is_none() {
        context.taste_profile = weighted_centroid(&context.history);
        if let Some(profile) = context.taste_profile.as_ref() {
            if let Ok(db) = state.lock_db() {
                let _ = recommendations::set_profile_embedding(
                    &db,
                    &context.user_id,
                    embeddings::MODEL,
                    profile,
                    context.scrobble_count as i64,
                );
            }
        }
    }
    let (semantic_scores, semantic_provider) = if std::env::var_os("TYPESAFE_API_KEY").is_some() {
        (judge_candidates(&context, 500).await?, "typesafe-jev")
    } else {
        (HashMap::new(), "local")
    };
    let has_jina = std::env::var_os("JINA_API_KEY").is_some();
    let provider = match (has_jina, semantic_provider == "typesafe-jev") {
        (true, true) => "jina+typesafe-jev",
        (true, false) => "jina-embeddings",
        (false, true) => "typesafe-jev",
        (false, false) => "local",
    };
    let recommendations = score_context(context, 500, 0, &semantic_scores, provider);
    let page = page_recommendations(recommendations.clone(), offset, limit);
    emit_in_chunks(page.clone(), "final", &mut stream_started, &mut emit);
    if let Ok(response_json) = serde_json::to_string(&RecommendationSnapshot {
        version: 1,
        recommendations,
    }) {
        if let Ok(db) = state.lock_db() {
            let now = Utc::now().timestamp();
            let _ = db.execute(
                "INSERT INTO recommendation_cache (user_id, response_json, expires_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(user_id) DO UPDATE SET
                   response_json = excluded.response_json,
                   expires_at = excluded.expires_at",
                params![user_id, response_json, now + 30 * 60],
            );
        }
    }
    Ok(page)
}

/// Batch-fill the Jina track-vector cache and refresh user taste centroids.
/// The live recommendation path also fills a bounded missing-vector batch.
pub async fn rebuild_embeddings_for_db(db_path: &str) -> Result<(usize, usize), String> {
    let api_key =
        std::env::var("JINA_API_KEY").map_err(|_| "JINA_API_KEY is required".to_string())?;
    let db = resonance_db::open(db_path).map_err(|_| "could not open database".to_string())?;
    let missing = {
        let mut statement = db
            .prepare(
                "SELECT t.track_key, t.artist, t.title, t.genres_json, t.tags_json
                 FROM recommendation_tracks t
                 LEFT JOIN recommendation_embeddings e ON e.track_key = t.track_key
                 WHERE e.track_key IS NULL OR e.model != ?1
                 ORDER BY t.first_seen_at",
            )
            .map_err(|_| "could not query catalog".to_string())?;
        let rows = statement
            .query_map(params![embeddings::MODEL], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    serde_json::from_str::<Vec<String>>(&row.get::<_, String>(3)?)
                        .unwrap_or_default(),
                    serde_json::from_str::<Vec<String>>(&row.get::<_, String>(4)?)
                        .unwrap_or_default(),
                ))
            })
            .map_err(|_| "could not read catalog".to_string())?
            .filter_map(Result::ok)
            .collect::<Vec<_>>();
        rows
    };
    let mut embedded = 0;
    for batch in missing.chunks(EMBEDDING_BATCH) {
        let texts = batch
            .iter()
            .map(|(_, artist, title, genres, tags)| embedding_text(artist, title, genres, tags))
            .collect::<Vec<_>>();
        let vectors = embeddings::embed_batch(&api_key, &texts).await?;
        for ((track_key, _, _, _, _), vector) in batch.iter().zip(vectors) {
            recommendations::set_embedding(&db, track_key, embeddings::MODEL, &vector)
                .map_err(|_| "could not save track embedding".to_string())?;
            embedded += 1;
        }
    }
    let users = {
        let mut statement = db
            .prepare("SELECT id, scrobble_count FROM users")
            .map_err(|_| "could not query users".to_string())?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })
            .map_err(|_| "could not read users".to_string())?
            .filter_map(Result::ok)
            .collect::<Vec<_>>();
        rows
    };
    let mut profiles = 0;
    for (user_id, source_count) in users {
        let rows = {
            let mut statement = db
                .prepare(
                    "SELECT raw_artist, raw_track, COUNT(*), MAX(listened_at)
                     FROM listens WHERE user_id = ?1
                     GROUP BY lower(trim(raw_artist)), lower(trim(raw_track))
                     ORDER BY MAX(listened_at) DESC LIMIT 500",
                )
                .map_err(|_| "could not query listening history".to_string())?;
            let rows = statement
                .query_map(params![user_id], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, u64>(2)?,
                        row.get::<_, i64>(3)?,
                    ))
                })
                .map_err(|_| "could not read listening history".to_string())?
                .filter_map(Result::ok)
                .collect::<Vec<_>>();
            rows
        };
        let history = rows
            .into_iter()
            .filter_map(|(artist, title, plays, last_played)| {
                let track =
                    recommendations::get_track(&db, &key(&artist, &title), embeddings::MODEL)
                        .ok()
                        .flatten()?;
                Some(History {
                    artist,
                    title,
                    plays,
                    last_played,
                    loved: false,
                    tags: track.tags,
                    genres: track.genres,
                    release_year: track.release_year,
                    embedding: track.embedding,
                })
            })
            .collect::<Vec<_>>();
        if let Some(profile) = weighted_centroid(&history) {
            recommendations::set_profile_embedding(
                &db,
                &user_id,
                embeddings::MODEL,
                &profile,
                source_count,
            )
            .map_err(|_| "could not save taste profile".to_string())?;
            profiles += 1;
        }
    }
    Ok((embedded, profiles))
}

use resonance_db::listens;

#[cfg(test)]
mod tests {
    use super::*;
    use resonance_db::{listens::ListenInsert, users};

    fn add_listen(db: &rusqlite::Connection, user_id: &str, artist: &str, title: &str, at: i64) {
        listens::insert_listen(
            db,
            &ListenInsert {
                user_id: user_id.to_string(),
                listened_at: at,
                raw_artist: artist.to_string(),
                raw_track: title.to_string(),
                raw_album: None,
                raw_album_artist: None,
                duration_ms: Some(180_000),
                source: "test".into(),
                client: None,
                additional: "{}".into(),
                visibility: 0,
            },
        )
        .unwrap();
    }

    #[test]
    fn ranked_pages_advance_without_repeating_tracks() {
        let ranked = (0..101).collect::<Vec<_>>();
        let (first, first_has_more) = page_ranked(ranked.clone(), 0, 50);
        let (second, second_has_more) = page_ranked(ranked.clone(), 50, 50);
        let (last, last_has_more) = page_ranked(ranked, 100, 50);

        assert_eq!(first, (0..50).collect::<Vec<_>>());
        assert_eq!(second, (50..100).collect::<Vec<_>>());
        assert_eq!(last, vec![100]);
        assert!(first_has_more);
        assert!(second_has_more);
        assert!(!last_has_more);
    }

    #[test]
    fn recommendation_pages_stop_at_the_500_item_window() {
        let snapshot = RecommendationSet {
            engine: "audra-v2".into(),
            source: "community".into(),
            phase: "mature".into(),
            semantic_provider: "local".into(),
            has_more: true,
            items: (0..501)
                .map(|index| Recommendation {
                    artist: format!("Artist {index}"),
                    track: format!("Track {index}"),
                    score: 1.0,
                    signal_scores: audra::SignalScores::default(),
                })
                .collect(),
        };
        let last_page = page_recommendations(snapshot, 450, 50);

        assert_eq!(last_page.items.len(), 50);
        assert_eq!(last_page.items.first().unwrap().track, "Track 450");
        assert_eq!(last_page.items.last().unwrap().track, "Track 499");
        assert!(!last_page.has_more);
    }

    #[test]
    fn streamed_recommendations_emit_small_append_chunks() {
        let recommendations = RecommendationSet {
            engine: "audra-v2".into(),
            source: "community".into(),
            phase: "mature".into(),
            semantic_provider: "local".into(),
            has_more: false,
            items: (0..7)
                .map(|index| Recommendation {
                    artist: format!("Artist {index}"),
                    track: format!("Track {index}"),
                    score: 1.0,
                    signal_scores: audra::SignalScores::default(),
                })
                .collect(),
        };
        let mut started = false;
        let mut updates = Vec::new();
        emit_in_chunks(recommendations, "final", &mut started, &mut |update| {
            updates.push(update);
            true
        });

        assert_eq!(
            updates
                .iter()
                .map(|update| update.recommendations.items.len())
                .collect::<Vec<_>>(),
            vec![3, 2, 2]
        );
        assert_eq!(
            updates
                .iter()
                .map(|update| update.append)
                .collect::<Vec<_>>(),
            vec![false, true, true]
        );
        assert_eq!(
            updates.iter().map(|update| update.done).collect::<Vec<_>>(),
            vec![false, false, true]
        );
    }

    #[test]
    fn context_builds_unheard_community_candidates_and_neighbour_scores() {
        let conn = resonance_db::open(":memory:").unwrap();
        let target = users::create_user(&conn, "target", "Target", "password", "user").unwrap();
        let neighbour =
            users::create_user(&conn, "neighbour", "Neighbour", "password", "user").unwrap();
        let now = Utc::now().timestamp();
        add_listen(&conn, &target.id, "Shared", "Played", now - 60);
        add_listen(&conn, &neighbour.id, "Shared", "Played", now - 50);
        add_listen(&conn, &neighbour.id, "New Artist", "New Track", now - 40);
        let state = AppState::new(conn, Default::default());

        let context = read_context(&state, &target.id).unwrap();
        assert_eq!(context.source, "community");
        assert!(context
            .picks
            .iter()
            .any(|pick| pick.track.title == "New Track"));
        assert!(context.max_collaborative_score > 0.0);
        assert!(
            context
                .collaborative_scores
                .get(&key("New Artist", "New Track"))
                .copied()
                .unwrap_or_default()
                > 0.0
        );
    }
}
