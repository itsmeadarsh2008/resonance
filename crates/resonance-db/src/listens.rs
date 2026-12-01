//! Listen, love and now-playing repositories (SPEC §5–§6).
//!
//! Inserts are idempotent on `(user_id, dedupe_key, listened_at)`: a retry
//! returns the existing row instead of erroring (§6.3). Inserts and deletes
//! run in one transaction covering the counter, cache invalidation, and
//! daily aggregate — the recommendation catalog upsert stays best-effort
//! outside the transaction so metadata can never fail a scrobble.

use chrono::Utc;
use resonance_core::dedupe;
use sqlx::Row;
use uuid::Uuid;

use crate::{db::Db, DbError};

fn now() -> i64 {
    Utc::now().timestamp()
}

pub struct ListenInsert {
    pub user_id: String,
    pub listened_at: i64,
    pub raw_artist: String,
    pub raw_track: String,
    pub raw_album: Option<String>,
    pub raw_album_artist: Option<String>,
    pub duration_ms: Option<i64>,
    pub source: String,
    pub client: Option<String>,
    pub additional: String,
    pub visibility: i64,
}

pub struct ListenRow {
    pub id: String,
    pub user_id: String,
    pub listened_at: i64,
    pub recording_id: Option<String>,
    pub raw_artist: String,
    pub raw_track: String,
    pub raw_album: Option<String>,
    pub visibility: i64,
}

/// Insert a listen; on duplicate key returns the existing id with
/// `inserted = false`.
pub async fn insert_listen(db: &Db, ins: &ListenInsert) -> Result<(String, bool), DbError> {
    let key = dedupe::dedupe_key(
        &Uuid::parse_str(&ins.user_id).map_err(|e| DbError::Auth(e.to_string()))?,
        ins.listened_at,
        &ins.raw_artist,
        &ins.raw_track,
    );
    let id = Uuid::now_v7().to_string();
    let ts = now();
    let mut tx = db.pool().begin().await?;
    let affected = sqlx::query(
        "INSERT INTO listens (id, user_id, listened_at, raw_artist, raw_track, raw_album,
             raw_album_artist, duration_ms, source, client, additional, dedupe_key,
             visibility, created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)
         ON CONFLICT(user_id, dedupe_key, listened_at) DO NOTHING",
    )
    .bind(&id)
    .bind(&ins.user_id)
    .bind(ins.listened_at)
    .bind(&ins.raw_artist)
    .bind(&ins.raw_track)
    .bind(&ins.raw_album)
    .bind(&ins.raw_album_artist)
    .bind(ins.duration_ms)
    .bind(&ins.source)
    .bind(&ins.client)
    .bind(&ins.additional)
    .bind(&key)
    .bind(ins.visibility)
    .bind(ts)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if affected == 0 {
        let existing: String = sqlx::query_scalar(
            "SELECT id FROM listens WHERE user_id = $1 AND dedupe_key = $2 AND listened_at = $3",
        )
        .bind(&ins.user_id)
        .bind(&key)
        .bind(ins.listened_at)
        .fetch_one(&mut *tx)
        .await?;
        // Nothing was written; roll the transaction back.
        tx.rollback().await?;
        return Ok((existing, false));
    }
    sqlx::query("UPDATE users SET scrobble_count = scrobble_count + 1 WHERE id = $1")
        .bind(&ins.user_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM recommendation_cache WHERE user_id = $1")
        .bind(&ins.user_id)
        .execute(&mut *tx)
        .await?;
    crate::stats::record_play_tx(
        &mut tx,
        &ins.user_id,
        ins.listened_at,
        &ins.raw_artist,
        &ins.raw_track,
    )
    .await?;
    tx.commit().await?;
    // The recommendation catalog is rebuildable from listens; a metadata
    // write must not make scrobbling fail, so it stays best-effort and
    // outside the transaction (a failed statement would poison a Postgres
    // transaction and fail the scrobble).
    let _ = crate::recommendations::upsert_track(
        db,
        &ins.raw_artist,
        &ins.raw_track,
        ins.raw_album.as_deref(),
        ins.duration_ms,
        &[],
        &[],
        None,
        None,
    )
    .await;
    Ok((id, true))
}

fn row_listen(r: sqlx::any::AnyRow) -> Result<ListenRow, DbError> {
    Ok(ListenRow {
        id: r.try_get(0)?,
        user_id: r.try_get(1)?,
        listened_at: r.try_get(2)?,
        recording_id: r.try_get(3)?,
        raw_artist: r.try_get(4)?,
        raw_track: r.try_get(5)?,
        raw_album: r.try_get(6)?,
        visibility: r.try_get(7)?,
    })
}

pub async fn recent_listens(
    db: &Db,
    user_id: &str,
    limit: i64,
    before: Option<i64>,
) -> Result<Vec<ListenRow>, DbError> {
    recent_listens_with_visibility(db, user_id, limit, before, true).await
}

pub async fn recent_listens_with_visibility(
    db: &Db,
    user_id: &str,
    limit: i64,
    before: Option<i64>,
    include_private: bool,
) -> Result<Vec<ListenRow>, DbError> {
    let rows: Vec<sqlx::any::AnyRow> = sqlx::query(
        "SELECT id, user_id, listened_at, recording_id, raw_artist, raw_track, raw_album, visibility
         FROM listens WHERE user_id = $1 AND ($2 IS NULL OR listened_at < $2)
           AND ($3 = 1 OR visibility < 3)
         ORDER BY listened_at DESC, id DESC LIMIT $4",
    )
    .bind(user_id)
    .bind(before)
    .bind(i64::from(include_private))
    .bind(limit)
    .fetch_all(db.pool())
    .await?;
    rows.into_iter().map(row_listen).collect()
}

pub async fn listen_count(db: &Db, user_id: &str) -> Result<i64, DbError> {
    sqlx::query_scalar("SELECT COUNT(*) FROM listens WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(db.pool())
        .await
        .map_err(DbError::Sqlx)
}

pub async fn listen_count_with_visibility(
    db: &Db,
    user_id: &str,
    include_private: bool,
) -> Result<i64, DbError> {
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM listens
         WHERE user_id = $1 AND ($2 = 1 OR visibility < 3)",
    )
    .bind(user_id)
    .bind(i64::from(include_private))
    .fetch_one(db.pool())
    .await
    .map_err(DbError::Sqlx)
}

pub async fn delete_listen(db: &Db, user_id: &str, listen_id: &str) -> Result<bool, DbError> {
    let row: Option<(i64, String, String)> = sqlx::query_as(
        "SELECT listened_at, raw_artist, raw_track FROM listens WHERE id = $1 AND user_id = $2",
    )
    .bind(listen_id)
    .bind(user_id)
    .fetch_optional(db.pool())
    .await?;
    let Some((listened_at, artist, track)) = row else {
        return Ok(false);
    };
    let mut tx = db.pool().begin().await?;
    sqlx::query("DELETE FROM listens WHERE id = $1 AND user_id = $2")
        .bind(listen_id)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE users SET scrobble_count = scrobble_count - 1 WHERE id = $1")
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    crate::stats::unrecord_play_tx(&mut tx, user_id, listened_at, &artist, &track).await?;
    sqlx::query("DELETE FROM recommendation_cache WHERE user_id = $1")
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(true)
}

pub async fn set_love(
    db: &Db,
    user_id: &str,
    artist: &str,
    track: &str,
    loved: bool,
) -> Result<(), DbError> {
    if loved {
        sqlx::query(
            "INSERT INTO loves (user_id, artist, track, created_at)
             VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
        )
        .bind(user_id)
        .bind(artist)
        .bind(track)
        .bind(now())
        .execute(db.pool())
        .await?;
    } else {
        sqlx::query("DELETE FROM loves WHERE user_id = $1 AND artist = $2 AND track = $3")
            .bind(user_id)
            .bind(artist)
            .bind(track)
            .execute(db.pool())
            .await?;
    }
    sqlx::query("DELETE FROM recommendation_cache WHERE user_id = $1")
        .bind(user_id)
        .execute(db.pool())
        .await?;
    Ok(())
}

pub async fn loved_tracks(
    db: &Db,
    user_id: &str,
    limit: i64,
) -> Result<Vec<(String, String)>, DbError> {
    sqlx::query_as(
        "SELECT artist, track FROM loves WHERE user_id = $1 ORDER BY created_at DESC LIMIT $2",
    )
    .bind(user_id)
    .bind(limit)
    .fetch_all(db.pool())
    .await
    .map_err(DbError::Sqlx)
}

pub async fn set_nowplaying(
    db: &Db,
    user_id: &str,
    artist: &str,
    track: &str,
    album: Option<&str>,
    ttl_secs: i64,
) -> Result<(), DbError> {
    let t = now();
    sqlx::query(
        "INSERT INTO nowplaying (user_id, artist, track, album, started_at, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT(user_id) DO UPDATE SET artist = excluded.artist, track = excluded.track,
             album = excluded.album, started_at = excluded.started_at,
             expires_at = excluded.expires_at",
    )
    .bind(user_id)
    .bind(artist)
    .bind(track)
    .bind(album)
    .bind(t)
    .bind(t + ttl_secs)
    .execute(db.pool())
    .await?;
    Ok(())
}

pub async fn get_nowplaying(
    db: &Db,
    user_id: &str,
) -> Result<Option<(String, String, Option<String>)>, DbError> {
    sqlx::query_as(
        "SELECT artist, track, album FROM nowplaying WHERE user_id = $1 AND expires_at > $2",
    )
    .bind(user_id)
    .bind(now())
    .fetch_optional(db.pool())
    .await
    .map_err(DbError::Sqlx)
}

/// Start time of the current now-playing, if one is live.
pub async fn nowplaying_started_at(db: &Db, user_id: &str) -> Result<Option<i64>, DbError> {
    sqlx::query_scalar("SELECT started_at FROM nowplaying WHERE user_id = $1 AND expires_at > $2")
        .bind(user_id)
        .bind(now())
        .fetch_optional(db.pool())
        .await
        .map_err(DbError::Sqlx)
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

    async fn user(db: &Db) -> String {
        users::create_user(db, "u", "U", "pw", "user")
            .await
            .unwrap()
            .id
    }

    fn ins(uid: &str, at: i64) -> ListenInsert {
        ListenInsert {
            user_id: uid.to_string(),
            listened_at: at,
            raw_artist: "Slowdive".into(),
            raw_track: "Alison".into(),
            raw_album: None,
            raw_album_artist: None,
            duration_ms: None,
            source: "lastfm2".into(),
            client: None,
            additional: "{}".into(),
            visibility: 0,
        }
    }

    #[tokio::test]
    async fn insert_is_idempotent() {
        let db = test_db().await;
        let uid = user(&db).await;
        let (id1, fresh1) = insert_listen(&db, &ins(&uid, 1_700_000_000)).await.unwrap();
        let (id2, fresh2) = insert_listen(&db, &ins(&uid, 1_700_000_000)).await.unwrap();
        assert!(fresh1 && !fresh2 && id1 == id2);
        assert_eq!(listen_count(&db, &uid).await.unwrap(), 1);
    }

    #[tokio::test]
    async fn recent_delete_love_nowplaying() {
        let db = test_db().await;
        let uid = user(&db).await;
        insert_listen(&db, &ins(&uid, 100)).await.unwrap();
        insert_listen(&db, &ins(&uid, 200)).await.unwrap();
        let recent = recent_listens(&db, &uid, 10, None).await.unwrap();
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].listened_at, 200);
        assert!(delete_listen(&db, &uid, &recent[0].id).await.unwrap());
        assert_eq!(listen_count(&db, &uid).await.unwrap(), 1);

        set_love(&db, &uid, "Slowdive", "Alison", true)
            .await
            .unwrap();
        assert_eq!(loved_tracks(&db, &uid, 10).await.unwrap().len(), 1);
        set_love(&db, &uid, "Slowdive", "Alison", false)
            .await
            .unwrap();
        assert!(loved_tracks(&db, &uid, 10).await.unwrap().is_empty());

        set_nowplaying(&db, &uid, "Slowdive", "Alison", None, 300)
            .await
            .unwrap();
        let np = get_nowplaying(&db, &uid).await.unwrap().unwrap();
        assert_eq!(np.1, "Alison");
    }
}
