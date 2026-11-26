//! Recommendation seed, catalog, and embedding repositories.

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::DbError;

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

pub fn set_seeds(conn: &Connection, user_id: &str, seeds: &Seeds) -> Result<(), DbError> {
    let genres = serde_json::to_string(&seeds.genres).map_err(|e| DbError::Auth(e.to_string()))?;
    let artists =
        serde_json::to_string(&seeds.artists).map_err(|e| DbError::Auth(e.to_string()))?;
    conn.execute(
        "INSERT INTO recommendation_seeds (user_id, genres_json, artists_json, updated_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(user_id) DO UPDATE SET
             genres_json = excluded.genres_json,
             artists_json = excluded.artists_json,
             updated_at = excluded.updated_at",
        params![user_id, genres, artists, now()],
    )?;
    conn.execute(
        "DELETE FROM recommendation_cache WHERE user_id = ?1",
        params![user_id],
    )?;
    Ok(())
}

pub fn get_seeds(conn: &Connection, user_id: &str) -> Result<Seeds, DbError> {
    let value: Option<(String, String)> = conn
        .query_row(
            "SELECT genres_json, artists_json FROM recommendation_seeds WHERE user_id = ?1",
            params![user_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((genres, artists)) = value else {
        return Ok(Seeds::default());
    };
    Ok(Seeds {
        genres: serde_json::from_str(&genres).unwrap_or_default(),
        artists: serde_json::from_str(&artists).unwrap_or_default(),
    })
}

pub fn upsert_track(
    conn: &Connection,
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
    conn.execute(
        "INSERT INTO recommendation_tracks
            (track_key, artist, title, album, genres_json, tags_json, release_year,
             duration_ms, first_seen_at, metadata_source)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT(track_key) DO UPDATE SET
             album = COALESCE(recommendation_tracks.album, excluded.album),
             duration_ms = COALESCE(recommendation_tracks.duration_ms, excluded.duration_ms),
             genres_json = CASE WHEN recommendation_tracks.genres_json = '[]'
                                THEN excluded.genres_json ELSE recommendation_tracks.genres_json END,
             tags_json = CASE WHEN recommendation_tracks.tags_json = '[]'
                              THEN excluded.tags_json ELSE recommendation_tracks.tags_json END,
             release_year = COALESCE(recommendation_tracks.release_year, excluded.release_year),
             metadata_source = COALESCE(recommendation_tracks.metadata_source, excluded.metadata_source)",
        params![
            key,
            artist,
            title,
            album,
            genres,
            tags,
            release_year,
            duration_ms,
            now(),
            metadata_source
        ],
    )?;
    Ok(key)
}

pub fn get_track(conn: &Connection, key: &str, model: &str) -> Result<Option<Track>, DbError> {
    conn.query_row(
        "SELECT t.track_key, t.artist, t.title, t.album, t.genres_json, t.tags_json,
                t.release_year, t.duration_ms, t.first_seen_at,
                CASE WHEN e.model = ?2 THEN e.vector_json ELSE NULL END
         FROM recommendation_tracks t
         LEFT JOIN recommendation_embeddings e ON e.track_key = t.track_key
         WHERE t.track_key = ?1",
        params![key, model],
        |r| {
            let genres: String = r.get(4)?;
            let tags: String = r.get(5)?;
            let vector: Option<String> = r.get(9)?;
            Ok(Track {
                key: r.get(0)?,
                artist: r.get(1)?,
                title: r.get(2)?,
                album: r.get(3)?,
                genres: serde_json::from_str(&genres).unwrap_or_default(),
                tags: serde_json::from_str(&tags).unwrap_or_default(),
                release_year: r.get(6)?,
                duration_ms: r.get(7)?,
                first_seen_at: r.get(8)?,
                embedding: vector.and_then(|v| serde_json::from_str(&v).ok()),
            })
        },
    )
    .optional()
    .map_err(DbError::Sqlite)
}

pub fn set_embedding(
    conn: &Connection,
    key: &str,
    model: &str,
    vector: &[f32],
) -> Result<(), DbError> {
    let vector = serde_json::to_string(vector).map_err(|e| DbError::Auth(e.to_string()))?;
    conn.execute(
        "INSERT INTO recommendation_embeddings (track_key, model, vector_json, updated_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(track_key) DO UPDATE SET
             model = excluded.model, vector_json = excluded.vector_json, updated_at = excluded.updated_at",
        params![key, model, vector, now()],
    )?;
    Ok(())
}

pub fn get_profile_embedding(
    conn: &Connection,
    user_id: &str,
    model: &str,
    source_count: i64,
) -> Result<Option<Vec<f32>>, DbError> {
    let vector: Option<String> = conn
        .query_row(
            "SELECT vector_json FROM recommendation_profiles
             WHERE user_id = ?1 AND model = ?2 AND source_count = ?3",
            params![user_id, model, source_count],
            |r| r.get(0),
        )
        .optional()?;
    Ok(vector.and_then(|v| serde_json::from_str(&v).ok()))
}

pub fn set_profile_embedding(
    conn: &Connection,
    user_id: &str,
    model: &str,
    vector: &[f32],
    source_count: i64,
) -> Result<(), DbError> {
    let vector = serde_json::to_string(vector).map_err(|e| DbError::Auth(e.to_string()))?;
    conn.execute(
        "INSERT INTO recommendation_profiles (user_id, model, vector_json, source_count, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(user_id) DO UPDATE SET
             model = excluded.model, vector_json = excluded.vector_json,
             source_count = excluded.source_count, updated_at = excluded.updated_at",
        params![user_id, model, vector, source_count, now()],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{open, users};

    #[test]
    fn seeds_tracks_and_embeddings_round_trip() {
        let db = open(":memory:").unwrap();
        let user = users::create_user(&db, "recs", "Recs", "password", "user").unwrap();
        let seeds = Seeds {
            genres: vec!["shoegaze".into(), "ambient".into()],
            artists: vec!["Slowdive".into()],
        };
        set_seeds(&db, &user.id, &seeds).unwrap();
        assert_eq!(get_seeds(&db, &user.id).unwrap(), seeds);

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
        .unwrap();
        assert_eq!(key, track_key("slowdive", "alison"));
        set_embedding(&db, &key, "test-model", &[0.1, 0.9]).unwrap();
        let track = get_track(&db, &key, "test-model").unwrap().unwrap();
        assert_eq!(track.embedding, Some(vec![0.1, 0.9]));
        assert_eq!(track.release_year, Some(1993));
        let other_model = get_track(&db, &key, "jina-model").unwrap().unwrap();
        assert_eq!(other_model.embedding, None);
    }
}
