//! Follow graph, blocks, destinations, delivery queue/DLQ, imports (SPEC §10, §12).

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use crate::DbError;

fn now() -> i64 {
    Utc::now().timestamp()
}

// --- social ---------------------------------------------------------------

pub fn follow(conn: &Connection, follower: &str, followed: &str) -> Result<(), DbError> {
    if follower == followed {
        return Err(DbError::Auth("cannot follow yourself".into()));
    }
    if is_blocked(conn, follower, followed)? || is_blocked(conn, followed, follower)? {
        return Err(DbError::Auth("blocked".into()));
    }
    conn.execute(
        "INSERT OR IGNORE INTO follows (follower_id, followed_id, created_at) VALUES (?1,?2,?3)",
        params![follower, followed, now()],
    )?;
    Ok(())
}

pub fn unfollow(conn: &Connection, follower: &str, followed: &str) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM follows WHERE follower_id = ?1 AND followed_id = ?2",
        params![follower, followed],
    )?;
    Ok(())
}

/// Mutual follows = Last.fm `getFriends` semantics (§10.1).
pub fn friends(conn: &Connection, user_id: &str) -> Result<Vec<String>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT f1.followed_id FROM follows f1
         JOIN follows f2 ON f2.follower_id = f1.followed_id AND f2.followed_id = f1.follower_id
         WHERE f1.follower_id = ?1",
    )?;
    let mut out: Vec<String> = Vec::new();
    for row in stmt.query_map(params![user_id], |r| r.get(0))? {
        out.push(row?);
    }
    Ok(out)
}

pub fn followers(conn: &Connection, user_id: &str) -> Result<Vec<String>, DbError> {
    let mut stmt =
        conn.prepare("SELECT follower_id FROM follows WHERE followed_id = ?1")?;
    let mut out: Vec<String> = Vec::new();
    for row in stmt.query_map(params![user_id], |r| r.get(0))? {
        out.push(row?);
    }
    Ok(out)
}

/// Usernames this user follows (one-way "following", including non-mutual).
/// Distinct from `friends` (mutual only) and `followers` (followed-by).
pub fn following(conn: &Connection, user_id: &str) -> Result<Vec<String>, DbError> {
    let mut stmt =
        conn.prepare("SELECT followed_id FROM follows WHERE follower_id = ?1")?;
    let mut out: Vec<String> = Vec::new();
    for row in stmt.query_map(params![user_id], |r| r.get(0))? {
        out.push(row?);
    }
    Ok(out)
}

pub fn block(conn: &Connection, blocker: &str, blocked: &str) -> Result<(), DbError> {
    conn.execute(
        "INSERT OR IGNORE INTO blocks (blocker_id, blocked_id, created_at) VALUES (?1,?2,?3)",
        params![blocker, blocked, now()],
    )?;
    unfollow(conn, blocker, blocked)?;
    unfollow(conn, blocked, blocker)?;
    Ok(())
}

pub fn unblock(conn: &Connection, blocker: &str, blocked: &str) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM blocks WHERE blocker_id = ?1 AND blocked_id = ?2",
        params![blocker, blocked],
    )?;
    Ok(())
}

pub fn notify(conn: &Connection, user_id: &str, kind: &str, text: &str) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO notifications (id, user_id, kind, text, created_at) VALUES (?1,?2,?3,?4,?5)",
        params![Uuid::now_v7().to_string(), user_id, kind, text, now()],
    )?;
    Ok(())
}

/// One notification row: (id, kind, text, read_at, created_at).
pub type NotificationRow = (String, String, String, Option<i64>, i64);

pub fn notifications(
    conn: &Connection,
    user_id: &str,
    limit: i64,
    unread_only: bool,
) -> Result<Vec<NotificationRow>, DbError> {
    let mut sql =
        "SELECT id, kind, text, read_at, created_at FROM notifications WHERE user_id = ?1".to_string();
    if unread_only {
        sql.push_str(" AND read_at IS NULL");
    }
    sql.push_str(" ORDER BY created_at DESC LIMIT ?2");
    let mut stmt = conn.prepare(&sql)?;
    let mut out: Vec<NotificationRow> = Vec::new();
    for row in stmt.query_map(params![user_id, limit], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
    })? {
        out.push(row?);
    }
    Ok(out)
}

pub struct UserRuleRow {
    pub id: String,
    pub name: String,
    pub field: String,
    pub pattern: String,
    pub action: String,
    pub replacement: String,
    pub position: i64,
    pub enabled: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn add_rule(
    conn: &Connection,
    user_id: &str,
    name: &str,
    field: &str,
    pattern: &str,
    action: &str,
    replacement: &str,
    position: i64,
) -> Result<String, DbError> {
    let id = Uuid::now_v7().to_string();
    conn.execute(
        "INSERT INTO user_rules (id, user_id, name, field, pattern, action, replacement, position, created_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![id, user_id, name, field, pattern, action, replacement, position, now()],
    )?;
    Ok(id)
}

pub fn list_rules(conn: &Connection, user_id: &str) -> Result<Vec<UserRuleRow>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, name, field, pattern, action, replacement, position, enabled
         FROM user_rules WHERE user_id = ?1 ORDER BY position, created_at",
    )?;
    let mut out = Vec::new();
    for row in stmt.query_map(params![user_id], |r| {
        Ok(UserRuleRow {
            id: r.get(0)?,
            name: r.get(1)?,
            field: r.get(2)?,
            pattern: r.get(3)?,
            action: r.get(4)?,
            replacement: r.get(5)?,
            position: r.get(6)?,
            enabled: r.get::<_, i64>(7)? != 0,
        })
    })? {
        out.push(row?);
    }
    Ok(out)
}

pub fn delete_rule(conn: &Connection, user_id: &str, id: &str) -> Result<bool, DbError> {
    Ok(conn.execute(
        "DELETE FROM user_rules WHERE id = ?1 AND user_id = ?2",
        params![id, user_id],
    )? > 0)
}

/// User tag application (Last.fm `addTags`, §4.1.1).
pub fn tag_apply(
    conn: &Connection,
    user_id: &str,
    entity_type: &str,
    entity_artist: &str,
    entity_name: &str,
    tags: &[String],
) -> Result<(), DbError> {
    for tag in tags.iter().map(|t| t.trim().to_lowercase()).filter(|t| !t.is_empty()).take(10) {
        conn.execute(
            "INSERT OR IGNORE INTO user_tags (user_id, entity_type, entity_artist, entity_name, tag, created_at)
             VALUES (?1,?2,?3,?4,?5,?6)",
            params![user_id, entity_type, entity_artist, entity_name, tag, now()],
        )?;
    }
    Ok(())
}

pub fn tag_remove(
    conn: &Connection,
    user_id: &str,
    entity_type: &str,
    entity_artist: &str,
    entity_name: &str,
    tag: &str,
) -> Result<(), DbError> {
    conn.execute(
        "DELETE FROM user_tags WHERE user_id = ?1 AND entity_type = ?2 AND entity_artist = ?3 AND entity_name = ?4 AND tag = ?5",
        params![user_id, entity_type, entity_artist, entity_name, tag.trim().to_lowercase()],
    )?;
    Ok(())
}

/// Tags one user applied to an entity.
pub fn entity_tags(
    conn: &Connection,
    user_id: &str,
    entity_type: &str,
    entity_artist: &str,
    entity_name: &str,
) -> Result<Vec<String>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT tag FROM user_tags WHERE user_id = ?1 AND entity_type = ?2 AND entity_artist = ?3 AND entity_name = ?4 ORDER BY tag",
    )?;
    let mut out = Vec::new();
    for row in stmt.query_map(params![user_id, entity_type, entity_artist, entity_name], |r| {
        r.get::<_, String>(0)
    })? {
        out.push(row?);
    }
    Ok(out)
}

/// Top tags for an entity across all users, with counts.
pub fn entity_top_tags(
    conn: &Connection,
    entity_type: &str,
    entity_artist: &str,
    entity_name: &str,
    limit: i64,
) -> Result<Vec<(String, i64)>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT tag, COUNT(*) FROM user_tags WHERE entity_type = ?1 AND entity_artist = ?2 AND entity_name = ?3
         GROUP BY tag ORDER BY COUNT(*) DESC, tag LIMIT ?4",
    )?;
    let mut out = Vec::new();
    for row in stmt.query_map(params![entity_type, entity_artist, entity_name, limit], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    })? {
        out.push(row?);
    }
    Ok(out)
}

/// A user's most-used tags.
pub fn user_top_tags(conn: &Connection, user_id: &str, limit: i64) -> Result<Vec<(String, i64)>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT tag, COUNT(*) FROM user_tags WHERE user_id = ?1 GROUP BY tag ORDER BY COUNT(*) DESC, tag LIMIT ?2",
    )?;
    let mut out = Vec::new();
    for row in stmt.query_map(params![user_id, limit], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    })? {
        out.push(row?);
    }
    Ok(out)
}

/// Global tag leaderboard (instance-wide charts, §13).
pub fn global_top_tags(conn: &Connection, limit: i64) -> Result<Vec<(String, i64)>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT tag, COUNT(*) FROM user_tags GROUP BY tag ORDER BY COUNT(*) DESC, tag LIMIT ?1",
    )?;
    let mut out = Vec::new();
    for row in stmt.query_map(params![limit], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    })? {
        out.push(row?);
    }
    Ok(out)
}

/// Top artists/albums/tracks carrying a tag.
pub fn tagged_entities(
    conn: &Connection,
    tag: &str,
    entity_type: &str,
    limit: i64,
) -> Result<Vec<(String, String, i64)>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT entity_artist, entity_name, COUNT(*) FROM user_tags
         WHERE tag = ?1 AND entity_type = ?2
         GROUP BY entity_artist, entity_name ORDER BY COUNT(*) DESC LIMIT ?3",
    )?;
    let mut out = Vec::new();
    for row in stmt.query_map(params![tag.trim().to_lowercase(), entity_type, limit], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))
    })? {
        out.push(row?);
    }
    Ok(out)
}

pub fn upsert_alias(
    conn: &Connection,
    canonical: &str,
    alias: &str,
    kind: &str,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO entity_aliases (canonical, alias, kind) VALUES (?1,?2,?3)
         ON CONFLICT(alias, kind) DO UPDATE SET canonical = excluded.canonical",
        params![canonical, alias, kind],
    )?;
    Ok(())
}

pub fn mark_notifications_read(conn: &Connection, user_id: &str) -> Result<(), DbError> {
    conn.execute(
        "UPDATE notifications SET read_at = ?1 WHERE user_id = ?2 AND read_at IS NULL",
        params![now(), user_id],
    )?;
    Ok(())
}

pub fn is_blocked(conn: &Connection, blocker: &str, blocked: &str) -> Result<bool, DbError> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM blocks WHERE blocker_id = ?1 AND blocked_id = ?2",
            params![blocker, blocked],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

// --- destinations / delivery ----------------------------------------------

pub struct DestinationRow {
    pub id: String,
    pub kind: String,
    pub config: String,
    pub enabled: bool,
}

pub fn add_destination(
    conn: &Connection,
    user_id: &str,
    kind: &str,
    config: &str,
) -> Result<String, DbError> {
    let id = Uuid::now_v7().to_string();
    conn.execute(
        "INSERT INTO destinations (id, user_id, kind, config, created_at) VALUES (?1,?2,?3,?4,?5)",
        params![id, user_id, kind, config, now()],
    )?;
    Ok(id)
}

pub fn user_destinations(conn: &Connection, user_id: &str) -> Result<Vec<DestinationRow>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, kind, config, enabled FROM destinations WHERE user_id = ?1",
    )?;
    let mut out = Vec::new();
    for row in stmt
        .query_map(params![user_id], |r| {
            Ok(DestinationRow {
                id: r.get(0)?,
                kind: r.get(1)?,
                config: r.get(2)?,
                enabled: r.get::<_, i64>(3)? != 0,
            })
        })? {
        out.push(row?);
    }
    Ok(out)
}

pub fn enqueue_delivery(
    conn: &Connection,
    destination_id: &str,
    listen_id: Option<&str>,
    payload: &str,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO delivery_queue (id, destination_id, listen_id, payload, next_attempt, created_at)
         VALUES (?1,?2,?3,?4,?5,?6)",
        params![
            Uuid::now_v7().to_string(),
            destination_id,
            listen_id,
            payload,
            now(),
            now()
        ],
    )?;
    Ok(())
}

/// One queued delivery row: (id, destination_id, listen_id, payload, attempts).
pub type DeliveryRow = (String, String, Option<String>, String, i64);

pub fn due_deliveries(conn: &Connection, limit: i64) -> Result<Vec<DeliveryRow>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, destination_id, listen_id, payload, attempts FROM delivery_queue
         WHERE next_attempt <= ?1 ORDER BY created_at LIMIT ?2",
    )?;
    let mut out: Vec<DeliveryRow> = Vec::new();
    for row in stmt
        .query_map(params![now(), limit], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })? {
        out.push(row?);
    }
    Ok(out)
}

pub fn delivery_failed(
    conn: &Connection,
    id: &str,
    error: &str,
    retry_in_secs: Option<i64>,
) -> Result<(), DbError> {
    match retry_in_secs {
        Some(delay) => {
            conn.execute(
                "UPDATE delivery_queue SET attempts = attempts + 1, next_attempt = ?1 WHERE id = ?2",
                params![now() + delay, id],
            )?;
        }
        None => {
            let row: Option<(String, Option<String>, String)> = conn
                .query_row(
                    "SELECT destination_id, listen_id, payload FROM delivery_queue WHERE id = ?1",
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            if let Some((dest, listen, payload)) = row {
                conn.execute(
                    "INSERT INTO delivery_dlq (id, destination_id, listen_id, payload, last_error, created_at)
                     VALUES (?1,?2,?3,?4,?5,?6)",
                    params![Uuid::now_v7().to_string(), dest, listen, payload, error, now()],
                )?;
                conn.execute("DELETE FROM delivery_queue WHERE id = ?1", params![id])?;
            }
        }
    }
    Ok(())
}

pub fn delivery_done(conn: &Connection, id: &str) -> Result<(), DbError> {
    conn.execute("DELETE FROM delivery_queue WHERE id = ?1", params![id])?;
    Ok(())
}

// --- imports ----------------------------------------------------------------

pub fn create_import(
    conn: &Connection,
    user_id: &str,
    source: &str,
    dry_run: bool,
) -> Result<String, DbError> {
    let id = Uuid::now_v7().to_string();
    conn.execute(
        "INSERT INTO imports (id, user_id, source, dry_run, created_at) VALUES (?1,?2,?3,?4,?5)",
        params![id, user_id, source, dry_run as i64, now()],
    )?;
    Ok(id)
}

pub fn update_import(
    conn: &Connection,
    id: &str,
    status: &str,
    checkpoint: Option<&str>,
    report: Option<&str>,
) -> Result<(), DbError> {
    conn.execute(
        "UPDATE imports SET status = ?1, checkpoint = COALESCE(?2, checkpoint), report = COALESCE(?3, report) WHERE id = ?4",
        params![status, checkpoint, report, id],
    )?;
    Ok(())
}

pub fn update_active_import(
    conn: &Connection,
    id: &str,
    status: &str,
    checkpoint: Option<&str>,
    report: Option<&str>,
) -> Result<bool, DbError> {
    Ok(conn.execute(
        "UPDATE imports SET status = ?1, checkpoint = COALESCE(?2, checkpoint),
             report = COALESCE(?3, report)
         WHERE id = ?4 AND status IN ('pending', 'running')",
        params![status, checkpoint, report, id],
    )? > 0)
}

pub fn resume_failed_import(conn: &Connection, id: &str, user_id: &str) -> Result<bool, DbError> {
    Ok(conn.execute(
        "UPDATE imports SET status = 'pending', report = '{}'
         WHERE id = ?1 AND user_id = ?2 AND status = 'failed'",
        params![id, user_id],
    )? > 0)
}

/// Mark jobs left unfinished by a previous server process.
pub fn recover_interrupted_imports(conn: &Connection) -> Result<usize, DbError> {
    let completed_dry_runs = conn.execute(
        "UPDATE imports SET status = 'completed', report = COALESCE(report, ?1)
         WHERE status = 'pending' AND dry_run = 1 AND checkpoint IS NULL",
        params![r#"{"inserted":0,"duplicates":0,"skipped":0}"#],
    )?;
    let interrupted = conn.execute(
        "UPDATE imports SET status = 'failed', report = ?1
         WHERE status IN ('pending', 'running')",
        params![r#"{"error":"Import interrupted by server restart"}"#],
    )?;
    Ok(completed_dry_runs + interrupted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{open, users};

    #[test]
    fn interrupted_imports_are_recovered_without_changing_completed_jobs() {
        let conn = open(":memory:").unwrap();
        let user = users::create_user(&conn, "u", "U", "password1", "user").unwrap();
        let pending = create_import(&conn, &user.id, "lastfm", false).unwrap();
        let running = create_import(&conn, &user.id, "librefm", true).unwrap();
        update_import(
            &conn,
            &running,
            "running",
            Some(r#"{"page":2,"total_pages":5}"#),
            None,
        )
        .unwrap();
        let completed = create_import(&conn, &user.id, "csv", false).unwrap();
        update_import(&conn, &completed, "completed", None, Some("{}")).unwrap();
        let legacy_dry_run = create_import(&conn, &user.id, "csv", true).unwrap();

        assert_eq!(recover_interrupted_imports(&conn).unwrap(), 3);
        let status: String = conn
            .query_row(
                "SELECT status FROM imports WHERE id = ?1",
                params![pending],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(status, "failed");
        let status: String = conn
            .query_row(
                "SELECT status FROM imports WHERE id = ?1",
                params![running],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(status, "failed");
        let report: String = conn
            .query_row(
                "SELECT report FROM imports WHERE id = ?1",
                params![running],
                |row| row.get(0),
            )
            .unwrap();
        assert!(report.contains("Import interrupted"));
        let status: String = conn
            .query_row(
                "SELECT status FROM imports WHERE id = ?1",
                params![completed],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(status, "completed");
        let status: String = conn
            .query_row(
                "SELECT status FROM imports WHERE id = ?1",
                params![legacy_dry_run],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(status, "completed");
    }

    #[test]
    fn failed_imports_resume_only_for_their_owner_and_keep_the_checkpoint() {
        let conn = open(":memory:").unwrap();
        let user = users::create_user(&conn, "u", "U", "password1", "user").unwrap();
        let other_user = users::create_user(&conn, "other", "Other", "password1", "user").unwrap();
        let import_id = create_import(&conn, &user.id, "lastfm", false).unwrap();
        let checkpoint = r#"{"page":2,"total_pages":5}"#;
        update_import(
            &conn,
            &import_id,
            "failed",
            Some(checkpoint),
            Some(r#"{"error":"offline"}"#),
        )
        .unwrap();

        assert!(!resume_failed_import(&conn, &import_id, &other_user.id).unwrap());
        assert!(resume_failed_import(&conn, &import_id, &user.id).unwrap());
        assert!(!resume_failed_import(&conn, &import_id, &user.id).unwrap());

        let (status, saved_checkpoint, report): (String, String, String) = conn
            .query_row(
                "SELECT status, checkpoint, report FROM imports WHERE id = ?1",
                params![import_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(status, "pending");
        assert_eq!(saved_checkpoint, checkpoint);
        assert_eq!(report, "{}");
    }
}
