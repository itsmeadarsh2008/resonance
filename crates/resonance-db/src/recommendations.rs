//! Recommendation seed, catalog, and embedding repositories.

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::{db::Db, DbError};

fn now() -> i64 {
    Utc::now().timestamp()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Seeds {
    pub genres: Vec<String>,
    #[serde(default)]
    pub artists: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Track {
    pub key: String,
    pub artist: String,
    pub title: String,
    pub album: Option<String>,
    pub genres: Vec<String>,
    pub tags: Vec<String>,
    pub release_year: Option<i32>,
    pub duration_ms: Option<i64>,
    pub first_seen_at: i64,
    pub embedding: Option<Vec<f32>>,
}

pub fn track_key(artist: &str, title: &str) -> String {
    format!(
        "{}\u{1f}{}",
        artist
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase(),
        title
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    )
}

pub async fn set_seeds(db: &Db, user_id: &str, seeds: &Seeds) -> Result<(), DbError> {
    let genres = serde_json::to_string(&seeds.genres).map_err(|e| DbError::Auth(e.to_string()))?;
    let artists =
        serde_json::to_string(&seeds.artists).map_err(|e| DbError::Auth(e.to_string()))?;
    sqlx::query(
        "INSERT INTO recommendation_seeds (user_id, genres_json, artists_json, updated_at)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT(user_id) DO UPDATE SET
             genres_json = excluded.genres_json,
             artists_json = excluded.artists_json,
             updated_at = excluded.updated_at",
    )
    .bind(user_id)
    .bind(genres)
    .bind(artists)
    .bind(now())
    .execute(db.pool())
    .await?;
    sqlx::query("DELETE FROM recommendation_cache WHERE user_id = $1")
        .bind(user_id)
        .execute(db.pool())
        .await?;
    Ok(())
}

pub async fn get_seeds(db: &Db, user_id: &str) -> Result<Seeds, DbError> {
    let value: Option<(String, String)> = sqlx::query_as(
        "SELECT genres_json, artists_json FROM recommendation_seeds WHERE user_id = $1",
    )
    .bind(user_id)
    .fetch_optional(db.pool())
    .await?;
    let Some((genres, artists)) = value else {
        return Ok(Seeds::default());
    };
    Ok(Seeds {
        genres: serde_json::from_str(&genres).unwrap_or_default(),
        artists: serde_json::from_str(&artists).unwrap_or_default(),
    })
}

/// One catalog row for batch upserts (plan §9: no per-item round trips).
pub struct TrackUpsert<'a> {
    pub artist: &'a str,
    pub title: &'a str,
    pub album: Option<&'a str>,
    pub duration_ms: Option<i64>,
    pub genres: &'a [String],
    pub tags: &'a [String],
    pub release_year: Option<i32>,
    pub metadata_source: Option<&'a str>,
}

/// Multi-row catalog upsert (chunked so both backends stay under their bind
/// limits). Best-effort callers may ignore errors.
pub async fn upsert_tracks_batch(db: &Db, items: &[TrackUpsert<'_>]) -> Result<(), DbError> {
    use sqlx::QueryBuilder;
    for chunk in items.chunks(100) {
        if chunk.is_empty() {
            continue;
        }
        let now = now();
        let mut qb = QueryBuilder::new(
            "INSERT INTO recommendation_tracks
            (track_key, artist, title, album, genres_json, tags_json, release_year,
             duration_ms, first_seen_at, metadata_source) ",
        );
        qb.push_values(chunk, |mut b, item| {
            let genres = serde_json::to_string(item.genres).unwrap_or_else(|_| "[]".to_string());
            let tags = serde_json::to_string(item.tags).unwrap_or_else(|_| "[]".to_string());
            b.push_bind(track_key(item.artist, item.title))
                .push_bind(item.artist)
                .push_bind(item.title)
                .push_bind(item.album)
                .push_bind(genres)
                .push_bind(tags)
                .push_bind(item.release_year)
                .push_bind(item.duration_ms)
                .push_bind(now)
                .push_bind(item.metadata_source);
        });
        qb.push(
            " ON CONFLICT(track_key) DO UPDATE SET
             album = COALESCE(recommendation_tracks.album, excluded.album),
             duration_ms = COALESCE(recommendation_tracks.duration_ms, excluded.duration_ms),
             genres_json = CASE WHEN recommendation_tracks.genres_json = '[]'
                                THEN excluded.genres_json ELSE recommendation_tracks.genres_json END,
             tags_json = CASE WHEN recommendation_tracks.tags_json = '[]'
                              THEN excluded.tags_json ELSE recommendation_tracks.tags_json END,
             release_year = COALESCE(recommendation_tracks.release_year, excluded.release_year),
             metadata_source = COALESCE(recommendation_tracks.metadata_source, excluded.metadata_source)",
        );
        qb.build().execute(db.pool()).await.map_err(DbError::Sqlx)?;
    }
    Ok(())
}

/// Batch catalog + embedding lookup by track key (plan §9). Missing keys are
/// simply absent from the map; embeddings come from `model` only.
pub async fn get_tracks_batch(
    db: &Db,
    keys: &[String],
    model: &str,
) -> Result<std::collections::HashMap<String, Track>, DbError> {
    use sqlx::QueryBuilder;
    use std::collections::HashMap;
    let mut out = HashMap::new();
    for chunk in keys.chunks(200) {
        if chunk.is_empty() {
            continue;
        }
        let mut qb = QueryBuilder::new(
            "SELECT t.track_key, t.artist, t.title, t.album, t.genres_json, t.tags_json,
                    t.release_year, t.duration_ms, t.first_seen_at
             FROM recommendation_tracks t WHERE t.track_key IN (",
        );
        let mut separated = qb.separated(", ");
        for key in chunk {
            separated.push_bind(key);
        }
        separated.push_unseparated(")");
        type TrackRow = (
            String,
            String,
            String,
            Option<String>,
            String,
            String,
            Option<i32>,
            Option<i64>,
            i64,
        );
        let rows: Vec<TrackRow> = qb
            .build_query_as()
            .fetch_all(db.pool())
            .await
            .map_err(DbError::Sqlx)?;
        let mut emb = QueryBuilder::new(
            "SELECT track_key, vector_json FROM recommendation_embeddings
             WHERE model = ",
        );
        emb.push_bind(model);
        emb.push(" AND track_key IN (");
        let mut separated = emb.separated(", ");
        for key in chunk {
            separated.push_bind(key);
        }
        separated.push_unseparated(")");
        let vectors: Vec<(String, String)> = emb
            .build_query_as()
            .fetch_all(db.pool())
            .await
            .map_err(DbError::Sqlx)?;
        let mut vectors: HashMap<String, Vec<f32>> = vectors
            .into_iter()
            .filter_map(|(k, v)| serde_json::from_str(&v).ok().map(|vec| (k, vec)))
            .collect();
        for (key, artist, title, album, genres, tags, release_year, duration_ms, first_seen_at) in
            rows
        {
            // `remove` avoids a second lookup and sidesteps the borrow of
            // `key` that a `get` before the move would need.
            let embedding = vectors.remove(&key);
            out.insert(
                key.clone(),
                Track {
                    key,
                    artist,
                    title,
                    album,
                    genres: serde_json::from_str(&genres).unwrap_or_default(),
                    tags: serde_json::from_str(&tags).unwrap_or_default(),
                    release_year,
                    duration_ms,
                    first_seen_at,
                    embedding,
                },
            );
        }
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
pub async fn upsert_track(
    db: &Db,
    artist: &str,
    title: &str,
    album: Option<&str>,
    duration_ms: Option<i64>,
    genres: &[String],
    tags: &[String],
    release_year: Option<i32>,
    metadata_source: Option<&str>,
) -> Result<String, DbError> {
    let key = track_key(artist, title);
    let genres = serde_json::to_string(genres).map_err(|e| DbError::Auth(e.to_string()))?;
    let tags = serde_json::to_string(tags).map_err(|e| DbError::Auth(e.to_string()))?;
    sqlx::query(
        "INSERT INTO recommendation_tracks
            (track_key, artist, title, album, genres_json, tags_json, release_year,
             duration_ms, first_seen_at, metadata_source)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
         ON CONFLICT(track_key) DO UPDATE SET
             album = COALESCE(recommendation_tracks.album, excluded.album),
             duration_ms = COALESCE(recommendation_tracks.duration_ms, excluded.duration_ms),
             genres_json = CASE WHEN recommendation_tracks.genres_json = '[]'
                                THEN excluded.genres_json ELSE recommendation_tracks.genres_json END,
             tags_json = CASE WHEN recommendation_tracks.tags_json = '[]'
                              THEN excluded.tags_json ELSE recommendation_tracks.tags_json END,
             release_year = COALESCE(recommendation_tracks.release_year, excluded.release_year),
             metadata_source = COALESCE(recommendation_tracks.metadata_source, excluded.metadata_source)",
    )
    .bind(&key)
    .bind(artist)
    .bind(title)
    .bind(album)
    .bind(genres)
    .bind(tags)
    .bind(release_year)
    .bind(duration_ms)
    .bind(now())
    .bind(metadata_source)
    .execute(db.pool())
    .await?;
    Ok(key)
}

pub async fn get_track(db: &Db, key: &str, model: &str) -> Result<Option<Track>, DbError> {
    type TrackWithEmbeddingRow = (
        String,
        String,
        String,
        Option<String>,
        String,
        String,
        Option<i32>,
        Option<i64>,
        i64,
        Option<String>,
    );
    let row: Option<TrackWithEmbeddingRow> = sqlx::query_as(
        "SELECT t.track_key, t.artist, t.title, t.album, t.genres_json, t.tags_json,
                t.release_year, t.duration_ms, t.first_seen_at,
                CASE WHEN e.model = $2 THEN e.vector_json ELSE NULL END
         FROM recommendation_tracks t
         LEFT JOIN recommendation_embeddings e ON e.track_key = t.track_key
         WHERE t.track_key = $1",
    )
    .bind(key)
    .bind(model)
    .fetch_optional(db.pool())
    .await?;
    Ok(row.map(
        |(
            key,
            artist,
            title,
            album,
            genres,
            tags,
            release_year,
            duration_ms,
            first_seen_at,
            vector,
        )| {
            Track {
                key,
                artist,
                title,
                album,
                genres: serde_json::from_str(&genres).unwrap_or_default(),
                tags: serde_json::from_str(&tags).unwrap_or_default(),
                release_year,
                duration_ms,
                first_seen_at,
                embedding: vector.and_then(|v| serde_json::from_str(&v).ok()),
            }
        },
    ))
}

pub async fn set_embedding(db: &Db, key: &str, model: &str, vector: &[f32]) -> Result<(), DbError> {
    let vector = serde_json::to_string(vector).map_err(|e| DbError::Auth(e.to_string()))?;
    sqlx::query(
        "INSERT INTO recommendation_embeddings (track_key, model, vector_json, updated_at)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT(track_key) DO UPDATE SET
             model = excluded.model, vector_json = excluded.vector_json, updated_at = excluded.updated_at",
    )
    .bind(key)
    .bind(model)
    .bind(vector)
    .bind(now())
    .execute(db.pool())
    .await?;
    Ok(())
}

pub async fn get_profile_embedding(
    db: &Db,
    user_id: &str,
    model: &str,
    source_count: i64,
) -> Result<Option<Vec<f32>>, DbError> {
    let vector: Option<String> = sqlx::query_scalar(
        "SELECT vector_json FROM recommendation_profiles
         WHERE user_id = $1 AND model = $2 AND source_count = $3",
    )
    .bind(user_id)
    .bind(model)
    .bind(source_count)
    .fetch_optional(db.pool())
    .await?
    .flatten();
    Ok(vector.and_then(|v| serde_json::from_str(&v).ok()))
}

pub async fn set_profile_embedding(
    db: &Db,
    user_id: &str,
    model: &str,
    vector: &[f32],
    source_count: i64,
) -> Result<(), DbError> {
    let vector = serde_json::to_string(vector).map_err(|e| DbError::Auth(e.to_string()))?;
    sqlx::query(
        "INSERT INTO recommendation_profiles (user_id, model, vector_json, source_count, updated_at)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT(user_id) DO UPDATE SET
             model = excluded.model, vector_json = excluded.vector_json,
             source_count = excluded.source_count, updated_at = excluded.updated_at",
    )
    .bind(user_id)
    .bind(model)
    .bind(vector)
    .bind(source_count)
    .bind(now())
    .execute(db.pool())
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::Db, schema, users};

    async fn test_db() -> Db {
        let db = Db::connect("sqlite::memory:").await.unwrap();
        schema::setup_sqlite(&db).await.unwrap();
        db
    }

    #[tokio::test]
    async fn seeds_tracks_and_embeddings_round_trip() {
        let db = test_db().await;
        let user = users::create_user(&db, "recs", "Recs", "password", "user")
            .await
            .unwrap();
        let seeds = Seeds {
            genres: vec!["shoegaze".into(), "ambient".into()],
            artists: vec!["Slowdive".into()],
        };
        set_seeds(&db, &user.id, &seeds).await.unwrap();
        assert_eq!(get_seeds(&db, &user.id).await.unwrap(), seeds);

        let key = upsert_track(
            &db,
            " Slowdive ",
            " Alison ",
            Some("Souvlaki"),
            Some(200_000),
            &["shoegaze".into()],
            &[],
            Some(1993),
            Some("musicbrainz"),
        )
        .await
        .unwrap();
        assert_eq!(key, track_key("slowdive", "alison"));
        set_embedding(&db, &key, "test-model", &[0.1, 0.9])
            .await
            .unwrap();
        let track = get_track(&db, &key, "test-model").await.unwrap().unwrap();
        assert_eq!(track.embedding, Some(vec![0.1, 0.9]));
        assert_eq!(track.release_year, Some(1993));
        let other_model = get_track(&db, &key, "jina-model").await.unwrap().unwrap();
        assert_eq!(other_model.embedding, None);
    }
}
