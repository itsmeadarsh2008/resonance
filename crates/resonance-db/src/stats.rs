//! Incremental listening aggregates (SPEC §13).
//!
//! `aggregate_daily` is maintained on every insert/delete and can be fully
//! rebuilt from the listen log (`resonance admin rebuild-stats`). All
//! aggregates are derived and rebuildable — the log stays the source of
//! truth. Days are computed in Rust (`day_of`) so no SQL date function is
//! needed on either backend.

use chrono::{TimeZone, Utc};

use crate::{db::Db, DbError};

fn day_of(ts: i64) -> String {
    Utc.timestamp_opt(ts, 0)
        .single()
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| "1970-01-01".to_string())
}

/// Increment the daily cell for a fresh listen.
pub async fn record_play(
    db: &Db,
    user_id: &str,
    listened_at: i64,
    artist: &str,
    track: &str,
) -> Result<(), DbError> {
    sqlx::query(
        "INSERT INTO aggregate_daily (user_id, day, artist, track, plays)
         VALUES ($1, $2, $3, $4, 1)
         ON CONFLICT(user_id, day, artist, track) DO UPDATE SET plays = aggregate_daily.plays + 1",
    )
    .bind(user_id)
    .bind(day_of(listened_at))
    .bind(artist)
    .bind(track)
    .execute(db.pool())
    .await?;
    Ok(())
}

pub async fn record_play_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Any>,
    user_id: &str,
    listened_at: i64,
    artist: &str,
    track: &str,
) -> Result<(), DbError> {
    sqlx::query(
        "INSERT INTO aggregate_daily (user_id, day, artist, track, plays)
         VALUES ($1, $2, $3, $4, 1)
         ON CONFLICT(user_id, day, artist, track) DO UPDATE SET plays = aggregate_daily.plays + 1",
    )
    .bind(user_id)
    .bind(day_of(listened_at))
    .bind(artist)
    .bind(track)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Decrement the daily cell for a deleted listen.
pub async fn unrecord_play(
    db: &Db,
    user_id: &str,
    listened_at: i64,
    artist: &str,
    track: &str,
) -> Result<(), DbError> {
    let day = day_of(listened_at);
    sqlx::query(
        "UPDATE aggregate_daily SET plays = plays - 1
         WHERE user_id = $1 AND day = $2 AND artist = $3 AND track = $4",
    )
    .bind(user_id)
    .bind(&day)
    .bind(artist)
    .bind(track)
    .execute(db.pool())
    .await?;
    sqlx::query(
        "DELETE FROM aggregate_daily
         WHERE user_id = $1 AND day = $2 AND artist = $3 AND track = $4 AND plays <= 0",
    )
    .bind(user_id)
    .bind(&day)
    .bind(artist)
    .bind(track)
    .execute(db.pool())
    .await?;
    Ok(())
}

pub async fn unrecord_play_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Any>,
    user_id: &str,
    listened_at: i64,
    artist: &str,
    track: &str,
) -> Result<(), DbError> {
    let day = day_of(listened_at);
    sqlx::query(
        "UPDATE aggregate_daily SET plays = plays - 1
         WHERE user_id = $1 AND day = $2 AND artist = $3 AND track = $4",
    )
    .bind(user_id)
    .bind(&day)
    .bind(artist)
    .bind(track)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "DELETE FROM aggregate_daily
         WHERE user_id = $1 AND day = $2 AND artist = $3 AND track = $4 AND plays <= 0",
    )
    .bind(user_id)
    .bind(&day)
    .bind(artist)
    .bind(track)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Targeted recompute for one user (late imports, re-resolution, merges).
/// Days come from Rust (`day_of`) instead of `date(…, 'unixepoch')`.
pub async fn rebuild_user(db: &Db, user_id: &str) -> Result<i64, DbError> {
    let rows: Vec<(i64, String, String)> =
        sqlx::query_as("SELECT listened_at, raw_artist, raw_track FROM listens WHERE user_id = $1")
            .bind(user_id)
            .fetch_all(db.pool())
            .await?;
    let mut tx = db.pool().begin().await?;
    sqlx::query("DELETE FROM aggregate_daily WHERE user_id = $1")
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    // Aggregate in Rust: one grouped pass, then batch the cell writes.
    let mut cells: std::collections::BTreeMap<(String, String, String), i64> =
        std::collections::BTreeMap::new();
    for (listened_at, artist, track) in rows {
        *cells
            .entry((day_of(listened_at), artist, track))
            .or_insert(0) += 1;
    }
    let n = cells.len() as i64;
    for ((day, artist, track), plays) in cells {
        sqlx::query(
            "INSERT INTO aggregate_daily (user_id, day, artist, track, plays)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(user_id)
        .bind(day)
        .bind(artist)
        .bind(track)
        .bind(plays)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(n)
}

/// Streak: consecutive UTC days with ≥1 play, ending at the latest play day.
pub async fn streak_days(db: &Db, user_id: &str) -> Result<i64, DbError> {
    let days: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT day FROM aggregate_daily WHERE user_id = $1 ORDER BY day DESC",
    )
    .bind(user_id)
    .fetch_all(db.pool())
    .await?;
    let mut streak = 0i64;
    let mut expect: Option<chrono::NaiveDate> = None;
    for day in &days {
        let Ok(date) = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d") else {
            break;
        };
        match expect {
            None => {
                streak = 1;
                expect = Some(date - chrono::Duration::days(1));
            }
            Some(e) if date == e => {
                streak += 1;
                expect = Some(date - chrono::Duration::days(1));
            }
            _ => break,
        }
    }
    Ok(streak)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::Db, listens, schema, users};

    async fn test_db() -> Db {
        let db = Db::connect("sqlite::memory:").await.unwrap();
        schema::setup_sqlite(&db).await.unwrap();
        db
    }

    async fn seed(db: &Db) -> String {
        let uid = users::create_user(db, "s", "S", "pw123456", "user")
            .await
            .unwrap()
            .id;
        for (ts, track) in [
            (1_700_000_000, "A"),
            (1_700_000_060, "A"),
            (1_700_086_400, "B"),
        ] {
            let ins = listens::ListenInsert {
                user_id: uid.clone(),
                listened_at: ts,
                raw_artist: "Slowdive".into(),
                raw_track: track.into(),
                raw_album: None,
                raw_album_artist: None,
                duration_ms: None,
                source: "t".into(),
                client: None,
                additional: "{}".into(),
                visibility: 0,
            };
            let _ = listens::insert_listen(db, &ins).await;
        }
        uid
    }

    #[tokio::test]
    async fn rebuild_matches_incremental_state() {
        let db = test_db().await;
        let uid = seed(&db).await;
        let n = rebuild_user(&db, &uid).await.unwrap();
        assert_eq!(n, 2, "two distinct day/track cells");
        let cells: i64 = sqlx::query_scalar(
            "SELECT CAST(SUM(plays) AS BIGINT) FROM aggregate_daily WHERE user_id = $1",
        )
        .bind(&uid)
        .fetch_one(db.pool())
        .await
        .unwrap();
        assert_eq!(cells, 3);
        assert!(streak_days(&db, &uid).await.unwrap() >= 1);
    }
}
