//! Incremental listening aggregates (SPEC §13).
//!
//! `aggregate_daily` is maintained on every insert/delete and can be fully
//! rebuilt from the listen log (`resonance admin rebuild-stats`). All
//! aggregates are derived and rebuildable — the log stays the source of
//! truth.

use chrono::{TimeZone, Utc};
use rusqlite::{params, Connection};

use crate::DbError;

fn day_of(ts: i64) -> String {
    Utc.timestamp_opt(ts, 0)
        .single()
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| "1970-01-01".to_string())
}

/// Increment the daily cell for a fresh listen.
pub fn record_play(
    conn: &Connection,
    user_id: &str,
    listened_at: i64,
    artist: &str,
    track: &str,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO aggregate_daily (user_id, day, artist, track, plays)
         VALUES (?1,?2,?3,?4,1)
         ON CONFLICT(user_id, day, artist, track) DO UPDATE SET plays = plays + 1",
        params![user_id, day_of(listened_at), artist, track],
    )?;
    Ok(())
}

/// Decrement the daily cell for a deleted listen.
pub fn unrecord_play(
    conn: &Connection,
    user_id: &str,
    listened_at: i64,
    artist: &str,
    track: &str,
) -> Result<(), DbError> {
    conn.execute(
        "UPDATE aggregate_daily SET plays = plays - 1
         WHERE user_id = ?1 AND day = ?2 AND artist = ?3 AND track = ?4",
        params![user_id, day_of(listened_at), artist, track],
    )?;
    conn.execute(
        "DELETE FROM aggregate_daily WHERE user_id = ?1 AND day = ?2 AND artist = ?3 AND track = ?4 AND plays <= 0",
        params![user_id, day_of(listened_at), artist, track],
    )?;
    Ok(())
}

/// Targeted recompute for one user (late imports, re-resolution, merges).
pub fn rebuild_user(conn: &Connection, user_id: &str) -> Result<i64, DbError> {
    conn.execute("DELETE FROM aggregate_daily WHERE user_id = ?1", params![user_id])?;
    let n = conn.execute(
        "INSERT INTO aggregate_daily (user_id, day, artist, track, plays)
         SELECT user_id, date(listened_at, 'unixepoch'), raw_artist, raw_track, COUNT(*)
         FROM listens WHERE user_id = ?1
         GROUP BY user_id, date(listened_at, 'unixepoch'), raw_artist, raw_track",
        params![user_id],
    )?;
    Ok(n as i64)
}

/// Streak: consecutive UTC days with ≥1 play, ending at the latest play day.
pub fn streak_days(conn: &Connection, user_id: &str) -> Result<i64, DbError> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT day FROM aggregate_daily WHERE user_id = ?1 ORDER BY day DESC",
    )?;
    let mut days: Vec<String> = Vec::new();
    for row in stmt.query_map(params![user_id], |r| r.get::<_, String>(0))? {
        days.push(row?);
    }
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
    use crate::{listens, open, users};

    fn seed(conn: &Connection) -> String {
        let uid = users::create_user(conn, "s", "S", "pw123456", "user").unwrap().id;
        for (ts, track) in [(1_700_000_000, "A"), (1_700_000_060, "A"), (1_700_086_400, "B")] {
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
            let _ = listens::insert_listen(conn, &ins);
        }
        uid
    }

    #[test]
    fn rebuild_matches_incremental_state() {
        let conn = open(":memory:").unwrap();
        let uid = seed(&conn);
        let n = rebuild_user(&conn, &uid).unwrap();
        assert_eq!(n, 2, "two distinct day/track cells");
        let cells: i64 = conn
            .query_row(
                "SELECT SUM(plays) FROM aggregate_daily WHERE user_id = ?1",
                params![uid],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(cells, 3);
        assert!(streak_days(&conn, &uid).unwrap() >= 1);
    }
}
