//! Listen, love and now-playing repositories (SPEC §5–§6).
//!
//! Inserts are idempotent on `(user_id, dedupe_key, listened_at)`: a retry
//! returns the existing row instead of erroring (§6.3).

use chrono::Utc;
use resonance_core::dedupe;
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use crate::DbError;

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
pub fn insert_listen(conn: &Connection, ins: &ListenInsert) -> Result<(String, bool), DbError> {
    let key = dedupe::dedupe_key(
        &Uuid::parse_str(&ins.user_id).map_err(|e| DbError::Auth(e.to_string()))?,
        ins.listened_at,
        &ins.raw_artist,
        &ins.raw_track,
    );
    let id = Uuid::now_v7().to_string();
    let result = conn.execute(
        "INSERT INTO listens (id, user_id, listened_at, raw_artist, raw_track, raw_album, raw_album_artist, duration_ms, source, client, additional, dedupe_key, visibility, created_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
        params![
            id, ins.user_id, ins.listened_at, ins.raw_artist, ins.raw_track,
            ins.raw_album, ins.raw_album_artist, ins.duration_ms, ins.source,
            ins.client, ins.additional, key, ins.visibility, now(),
        ],
    );
    match result {
        Ok(_) => {
            conn.execute(
                "UPDATE users SET scrobble_count = scrobble_count + 1 WHERE id = ?1",
                params![ins.user_id],
            )?;
            conn.execute(
                "DELETE FROM recommendation_cache WHERE user_id = ?1",
                params![ins.user_id],
            )?;
            // The recommendation catalog is rebuildable from listens; a
            // metadata write must not make scrobbling fail.
            let _ = crate::recommendations::upsert_track(
                conn,
                &ins.raw_artist,
                &ins.raw_track,
                ins.raw_album.as_deref(),
                ins.duration_ms,
                &[],
                &[],
                None,
                None,
            );
            crate::stats::record_play(
                conn,
                &ins.user_id,
                ins.listened_at,
                &ins.raw_artist,
                &ins.raw_track,
            )?;
            Ok((id, true))
        }
        Err(rusqlite::Error::SqliteFailure(e, _))
            if e.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            let existing: String = conn
                .query_row(
                    "SELECT id FROM listens WHERE user_id = ?1 AND dedupe_key = ?2 AND listened_at = ?3",
                    params![ins.user_id, key, ins.listened_at],
                    |r| r.get(0),
                )
                .map_err(DbError::Sqlite)?;
            Ok((existing, false))
        }
        Err(e) => Err(DbError::Sqlite(e)),
    }
}

fn row_listen(r: &rusqlite::Row) -> Result<ListenRow, rusqlite::Error> {
    Ok(ListenRow {
        id: r.get(0)?,
        user_id: r.get(1)?,
        listened_at: r.get(2)?,
        recording_id: r.get(3)?,
        raw_artist: r.get(4)?,
        raw_track: r.get(5)?,
        raw_album: r.get(6)?,
        visibility: r.get(7)?,
    })
}

pub fn recent_listens(
    conn: &Connection,
    user_id: &str,
    limit: i64,
    before: Option<i64>,
) -> Result<Vec<ListenRow>, DbError> {
    recent_listens_with_visibility(conn, user_id, limit, before, true)
}

pub fn recent_listens_with_visibility(
    conn: &Connection,
    user_id: &str,
    limit: i64,
    before: Option<i64>,
    include_private: bool,
) -> Result<Vec<ListenRow>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, user_id, listened_at, recording_id, raw_artist, raw_track, raw_album, visibility
         FROM listens WHERE user_id = ?1 AND (?2 IS NULL OR listened_at < ?2)
           AND (?3 OR visibility < 3)
         ORDER BY listened_at DESC, rowid DESC LIMIT ?4",
    )?;
    let mut out = Vec::new();
    for row in stmt.query_map(params![user_id, before, include_private, limit], row_listen)? {
        out.push(row?);
    }
    Ok(out)
}

pub fn listen_count(conn: &Connection, user_id: &str) -> Result<i64, DbError> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM listens WHERE user_id = ?1",
        params![user_id],
        |r| r.get(0),
    )?)
}

pub fn listen_count_with_visibility(
    conn: &Connection,
    user_id: &str,
    include_private: bool,
) -> Result<i64, DbError> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM listens
         WHERE user_id = ?1 AND (?2 OR visibility < 3)",
        params![user_id, include_private],
        |r| r.get(0),
    )?)
}

pub fn delete_listen(conn: &Connection, user_id: &str, listen_id: &str) -> Result<bool, DbError> {
    let row: Option<(i64, String, String)> = conn
        .query_row(
            "SELECT listened_at, raw_artist, raw_track FROM listens WHERE id = ?1 AND user_id = ?2",
            params![listen_id, user_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((listened_at, artist, track)) = row else {
        return Ok(false);
    };
    conn.execute(
        "DELETE FROM listens WHERE id = ?1 AND user_id = ?2",
        params![listen_id, user_id],
    )?;
    conn.execute(
        "UPDATE users SET scrobble_count = scrobble_count - 1 WHERE id = ?1",
        params![user_id],
    )?;
    crate::stats::unrecord_play(conn, user_id, listened_at, &artist, &track)?;
    conn.execute(
        "DELETE FROM recommendation_cache WHERE user_id = ?1",
        params![user_id],
    )?;
    Ok(true)
}

pub fn set_love(
    conn: &Connection,
    user_id: &str,
    artist: &str,
    track: &str,
    loved: bool,
) -> Result<(), DbError> {
    if loved {
        conn.execute(
            "INSERT OR IGNORE INTO loves (user_id, artist, track, created_at) VALUES (?1,?2,?3,?4)",
            params![user_id, artist, track, now()],
        )?;
    } else {
        conn.execute(
            "DELETE FROM loves WHERE user_id = ?1 AND artist = ?2 AND track = ?3",
            params![user_id, artist, track],
        )?;
    }
    conn.execute(
        "DELETE FROM recommendation_cache WHERE user_id = ?1",
        params![user_id],
    )?;
    Ok(())
}

pub fn loved_tracks(
    conn: &Connection,
    user_id: &str,
    limit: i64,
) -> Result<Vec<(String, String)>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT artist, track FROM loves WHERE user_id = ?1 ORDER BY created_at DESC LIMIT ?2",
    )?;
    let mut out: Vec<(String, String)> = Vec::new();
    for row in stmt.query_map(params![user_id, limit], |r| Ok((r.get(0)?, r.get(1)?)))? {
        out.push(row?);
    }
    Ok(out)
}

pub fn set_nowplaying(
    conn: &Connection,
    user_id: &str,
    artist: &str,
    track: &str,
    album: Option<&str>,
    ttl_secs: i64,
) -> Result<(), DbError> {
    let t = now();
    conn.execute(
        "INSERT INTO nowplaying (user_id, artist, track, album, started_at, expires_at)
         VALUES (?1,?2,?3,?4,?5,?6)
         ON CONFLICT(user_id) DO UPDATE SET artist=excluded.artist, track=excluded.track, album=excluded.album, started_at=excluded.started_at, expires_at=excluded.expires_at",
        params![user_id, artist, track, album, t, t + ttl_secs],
    )?;
    Ok(())
}

pub fn get_nowplaying(
    conn: &Connection,
    user_id: &str,
) -> Result<Option<(String, String, Option<String>)>, DbError> {
    conn.query_row(
        "SELECT artist, track, album FROM nowplaying WHERE user_id = ?1 AND expires_at > ?2",
        params![user_id, now()],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .optional()
    .map_err(DbError::Sqlite)
}

/// Start time of the current now-playing, if one is live.
pub fn nowplaying_started_at(conn: &Connection, user_id: &str) -> Result<Option<i64>, DbError> {
    conn.query_row(
        "SELECT started_at FROM nowplaying WHERE user_id = ?1 AND expires_at > ?2",
        params![user_id, now()],
        |r| r.get(0),
    )
    .optional()
    .map_err(DbError::Sqlite)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{open, users};

    fn user(conn: &Connection) -> String {
        users::create_user(conn, "u", "U", "pw", "user").unwrap().id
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

    #[test]
    fn insert_is_idempotent() {
        let conn = open(":memory:").unwrap();
        let uid = user(&conn);
        let (id1, fresh1) = insert_listen(&conn, &ins(&uid, 1_700_000_000)).unwrap();
        let (id2, fresh2) = insert_listen(&conn, &ins(&uid, 1_700_000_000)).unwrap();
        assert!(fresh1 && !fresh2 && id1 == id2);
        assert_eq!(listen_count(&conn, &uid).unwrap(), 1);
    }

    #[test]
    fn recent_delete_love_nowplaying() {
        let conn = open(":memory:").unwrap();
        let uid = user(&conn);
        insert_listen(&conn, &ins(&uid, 100)).unwrap();
        insert_listen(&conn, &ins(&uid, 200)).unwrap();
        let recent = recent_listens(&conn, &uid, 10, None).unwrap();
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].listened_at, 200);
        assert!(delete_listen(&conn, &uid, &recent[0].id).unwrap());
        assert_eq!(listen_count(&conn, &uid).unwrap(), 1);

        set_love(&conn, &uid, "Slowdive", "Alison", true).unwrap();
        assert_eq!(loved_tracks(&conn, &uid, 10).unwrap().len(), 1);
        set_love(&conn, &uid, "Slowdive", "Alison", false).unwrap();
        assert!(loved_tracks(&conn, &uid, 10).unwrap().is_empty());

        set_nowplaying(&conn, &uid, "Slowdive", "Alison", None, 300).unwrap();
        let np = get_nowplaying(&conn, &uid).unwrap().unwrap();
        assert_eq!(np.1, "Alison");
    }
}
