//! Follow graph, blocks, destinations, delivery queue/DLQ, imports (SPEC §10, §12).

use chrono::Utc;
use uuid::Uuid;

use crate::{db::Db, DbError};

fn now() -> i64 {
    Utc::now().timestamp()
}

// --- social ---------------------------------------------------------------

pub async fn follow(db: &Db, follower: &str, followed: &str) -> Result<(), DbError> {
    if follower == followed {
        return Err(DbError::Auth("cannot follow yourself".into()));
    }
    if is_blocked(db, follower, followed).await? || is_blocked(db, followed, follower).await? {
        return Err(DbError::Auth("blocked".into()));
    }
    sqlx::query(
        "INSERT INTO follows (follower_id, followed_id, created_at)
         VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
    )
    .bind(follower)
    .bind(followed)
    .bind(now())
    .execute(db.pool())
    .await?;
    Ok(())
}

pub async fn unfollow(db: &Db, follower: &str, followed: &str) -> Result<(), DbError> {
    sqlx::query("DELETE FROM follows WHERE follower_id = $1 AND followed_id = $2")
        .bind(follower)
        .bind(followed)
        .execute(db.pool())
        .await?;
    Ok(())
}

/// Mutual follows = Last.fm `getFriends` semantics (§10.1).
pub async fn friends(db: &Db, user_id: &str) -> Result<Vec<String>, DbError> {
    sqlx::query_scalar(
        "SELECT f1.followed_id FROM follows f1
         JOIN follows f2 ON f2.follower_id = f1.followed_id AND f2.followed_id = f1.follower_id
         WHERE f1.follower_id = $1",
    )
    .bind(user_id)
    .fetch_all(db.pool())
    .await
    .map_err(DbError::Sqlx)
}

pub async fn followers(db: &Db, user_id: &str) -> Result<Vec<String>, DbError> {
    sqlx::query_scalar("SELECT follower_id FROM follows WHERE followed_id = $1")
        .bind(user_id)
        .fetch_all(db.pool())
        .await
        .map_err(DbError::Sqlx)
}

/// Usernames this user follows (one-way "following", including non-mutual).
/// Distinct from `friends` (mutual only) and `followers` (followed-by).
pub async fn following(db: &Db, user_id: &str) -> Result<Vec<String>, DbError> {
    sqlx::query_scalar("SELECT followed_id FROM follows WHERE follower_id = $1")
        .bind(user_id)
        .fetch_all(db.pool())
        .await
        .map_err(DbError::Sqlx)
}

pub async fn block(db: &Db, blocker: &str, blocked: &str) -> Result<(), DbError> {
    sqlx::query(
        "INSERT INTO blocks (blocker_id, blocked_id, created_at)
         VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
    )
    .bind(blocker)
    .bind(blocked)
    .bind(now())
    .execute(db.pool())
    .await?;
    unfollow(db, blocker, blocked).await?;
    unfollow(db, blocked, blocker).await?;
    Ok(())
}

pub async fn unblock(db: &Db, blocker: &str, blocked: &str) -> Result<(), DbError> {
    sqlx::query("DELETE FROM blocks WHERE blocker_id = $1 AND blocked_id = $2")
        .bind(blocker)
        .bind(blocked)
        .execute(db.pool())
        .await?;
    Ok(())
}

pub async fn notify(db: &Db, user_id: &str, kind: &str, text: &str) -> Result<(), DbError> {
    sqlx::query(
        "INSERT INTO notifications (id, user_id, kind, text, created_at)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(Uuid::now_v7().to_string())
    .bind(user_id)
    .bind(kind)
    .bind(text)
    .bind(now())
    .execute(db.pool())
    .await?;
    Ok(())
}

/// One notification row: (id, kind, text, read_at, created_at).
pub type NotificationRow = (String, String, String, Option<i64>, i64);

pub async fn notifications(
    db: &Db,
    user_id: &str,
    limit: i64,
    unread_only: bool,
) -> Result<Vec<NotificationRow>, DbError> {
    // Audited: the fragment is a hardcoded literal, never user input.
    let mut sql =
        "SELECT id, kind, text, read_at, created_at FROM notifications WHERE user_id = $1"
            .to_string();
    if unread_only {
        sql.push_str(" AND read_at IS NULL");
    }
    sql.push_str(" ORDER BY created_at DESC LIMIT $2");
    sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(user_id)
        .bind(limit)
        .fetch_all(db.pool())
        .await
        .map_err(DbError::Sqlx)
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
pub async fn add_rule(
    db: &Db,
    user_id: &str,
    name: &str,
    field: &str,
    pattern: &str,
    action: &str,
    replacement: &str,
    position: i64,
) -> Result<String, DbError> {
    let id = Uuid::now_v7().to_string();
    sqlx::query(
        "INSERT INTO user_rules (id, user_id, name, field, pattern, action, replacement, position, created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(&id)
    .bind(user_id)
    .bind(name)
    .bind(field)
    .bind(pattern)
    .bind(action)
    .bind(replacement)
    .bind(position)
    .bind(now())
    .execute(db.pool())
    .await?;
    Ok(id)
}

pub async fn list_rules(db: &Db, user_id: &str) -> Result<Vec<UserRuleRow>, DbError> {
    type RuleRow = (String, String, String, String, String, String, i64, i64);
    let rows: Vec<RuleRow> = sqlx::query_as(
        "SELECT id, name, field, pattern, action, replacement, position, enabled
         FROM user_rules WHERE user_id = $1 ORDER BY position, created_at",
    )
    .bind(user_id)
    .fetch_all(db.pool())
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(id, name, field, pattern, action, replacement, position, enabled)| UserRuleRow {
                id,
                name,
                field,
                pattern,
                action,
                replacement,
                position,
                enabled: enabled != 0,
            },
        )
        .collect())
}

pub async fn delete_rule(db: &Db, user_id: &str, id: &str) -> Result<bool, DbError> {
    let n = sqlx::query("DELETE FROM user_rules WHERE id = $1 AND user_id = $2")
        .bind(id)
        .bind(user_id)
        .execute(db.pool())
        .await?
        .rows_affected();
    Ok(n > 0)
}

/// User tag application (Last.fm `addTags`, §4.1.1).
pub async fn tag_apply(
    db: &Db,
    user_id: &str,
    entity_type: &str,
    entity_artist: &str,
    entity_name: &str,
    tags: &[String],
) -> Result<(), DbError> {
    for tag in tags
        .iter()
        .map(|t| t.trim().to_lowercase())
        .filter(|t| !t.is_empty())
        .take(10)
    {
        sqlx::query(
            "INSERT INTO user_tags (user_id, entity_type, entity_artist, entity_name, tag, created_at)
             VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT DO NOTHING",
        )
        .bind(user_id)
        .bind(entity_type)
        .bind(entity_artist)
        .bind(entity_name)
        .bind(&tag)
        .bind(now())
        .execute(db.pool())
        .await?;
    }
    Ok(())
}

pub async fn tag_remove(
    db: &Db,
    user_id: &str,
    entity_type: &str,
    entity_artist: &str,
    entity_name: &str,
    tag: &str,
) -> Result<(), DbError> {
    sqlx::query(
        "DELETE FROM user_tags WHERE user_id = $1 AND entity_type = $2 AND entity_artist = $3
         AND entity_name = $4 AND tag = $5",
    )
    .bind(user_id)
    .bind(entity_type)
    .bind(entity_artist)
    .bind(entity_name)
    .bind(tag.trim().to_lowercase())
    .execute(db.pool())
    .await?;
    Ok(())
}

/// Tags one user applied to an entity.
pub async fn entity_tags(
    db: &Db,
    user_id: &str,
    entity_type: &str,
    entity_artist: &str,
    entity_name: &str,
) -> Result<Vec<String>, DbError> {
    sqlx::query_scalar(
        "SELECT tag FROM user_tags
         WHERE user_id = $1 AND entity_type = $2 AND entity_artist = $3 AND entity_name = $4
         ORDER BY tag",
    )
    .bind(user_id)
    .bind(entity_type)
    .bind(entity_artist)
    .bind(entity_name)
    .fetch_all(db.pool())
    .await
    .map_err(DbError::Sqlx)
}

/// Top tags for an entity across all users, with counts.
pub async fn entity_top_tags(
    db: &Db,
    entity_type: &str,
    entity_artist: &str,
    entity_name: &str,
    limit: i64,
) -> Result<Vec<(String, i64)>, DbError> {
    sqlx::query_as(
        "SELECT tag, COUNT(*) FROM user_tags
         WHERE entity_type = $1 AND entity_artist = $2 AND entity_name = $3
         GROUP BY tag ORDER BY COUNT(*) DESC, tag LIMIT $4",
    )
    .bind(entity_type)
    .bind(entity_artist)
    .bind(entity_name)
    .bind(limit)
    .fetch_all(db.pool())
    .await
    .map_err(DbError::Sqlx)
}

/// A user's most-used tags.
pub async fn user_top_tags(
    db: &Db,
    user_id: &str,
    limit: i64,
) -> Result<Vec<(String, i64)>, DbError> {
    sqlx::query_as(
        "SELECT tag, COUNT(*) FROM user_tags WHERE user_id = $1
         GROUP BY tag ORDER BY COUNT(*) DESC, tag LIMIT $2",
    )
    .bind(user_id)
    .bind(limit)
    .fetch_all(db.pool())
    .await
    .map_err(DbError::Sqlx)
}

/// Global tag leaderboard (instance-wide charts, §13).
pub async fn global_top_tags(db: &Db, limit: i64) -> Result<Vec<(String, i64)>, DbError> {
    sqlx::query_as(
        "SELECT tag, COUNT(*) FROM user_tags GROUP BY tag ORDER BY COUNT(*) DESC, tag LIMIT $1",
    )
    .bind(limit)
    .fetch_all(db.pool())
    .await
    .map_err(DbError::Sqlx)
}

/// Top artists/albums/tracks carrying a tag.
pub async fn tagged_entities(
    db: &Db,
    tag: &str,
    entity_type: &str,
    limit: i64,
) -> Result<Vec<(String, String, i64)>, DbError> {
    sqlx::query_as(
        "SELECT entity_artist, entity_name, COUNT(*) FROM user_tags
         WHERE tag = $1 AND entity_type = $2
         GROUP BY entity_artist, entity_name ORDER BY COUNT(*) DESC LIMIT $3",
    )
    .bind(tag.trim().to_lowercase())
    .bind(entity_type)
    .bind(limit)
    .fetch_all(db.pool())
    .await
    .map_err(DbError::Sqlx)
}

/// Cheap cache-only correction lookup (20 ms budget class, §6.1).
pub async fn alias_canonical(db: &Db, alias: &str, kind: &str) -> Option<String> {
    sqlx::query_scalar("SELECT canonical FROM entity_aliases WHERE alias = $1 AND kind = $2")
        .bind(alias)
        .bind(kind)
        .fetch_optional(db.pool())
        .await
        .ok()
        .flatten()
}

pub async fn upsert_alias(
    db: &Db,
    canonical: &str,
    alias: &str,
    kind: &str,
) -> Result<(), DbError> {
    sqlx::query(
        "INSERT INTO entity_aliases (canonical, alias, kind) VALUES ($1, $2, $3)
         ON CONFLICT(alias, kind) DO UPDATE SET canonical = excluded.canonical",
    )
    .bind(canonical)
    .bind(alias)
    .bind(kind)
    .execute(db.pool())
    .await?;
    Ok(())
}

pub async fn mark_notifications_read(db: &Db, user_id: &str) -> Result<(), DbError> {
    sqlx::query("UPDATE notifications SET read_at = $1 WHERE user_id = $2 AND read_at IS NULL")
        .bind(now())
        .bind(user_id)
        .execute(db.pool())
        .await?;
    Ok(())
}

pub async fn is_blocked(db: &Db, blocker: &str, blocked: &str) -> Result<bool, DbError> {
    let blocked: i64 = sqlx::query_scalar(
        "SELECT CASE WHEN EXISTS(
            SELECT 1 FROM blocks WHERE blocker_id = $1 AND blocked_id = $2
         ) THEN 1 ELSE 0 END",
    )
    .bind(blocker)
    .bind(blocked)
    .fetch_one(db.pool())
    .await?;
    Ok(blocked != 0)
}

// --- destinations / delivery ----------------------------------------------

pub struct DestinationRow {
    pub id: String,
    pub kind: String,
    pub config: String,
    pub enabled: bool,
}

pub async fn add_destination(
    db: &Db,
    user_id: &str,
    kind: &str,
    config: &str,
) -> Result<String, DbError> {
    let id = Uuid::now_v7().to_string();
    sqlx::query(
        "INSERT INTO destinations (id, user_id, kind, config, created_at)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(&id)
    .bind(user_id)
    .bind(kind)
    .bind(config)
    .bind(now())
    .execute(db.pool())
    .await?;
    Ok(id)
}

pub async fn user_destinations(db: &Db, user_id: &str) -> Result<Vec<DestinationRow>, DbError> {
    let rows: Vec<(String, String, String, i64)> =
        sqlx::query_as("SELECT id, kind, config, enabled FROM destinations WHERE user_id = $1")
            .bind(user_id)
            .fetch_all(db.pool())
            .await?;
    Ok(rows
        .into_iter()
        .map(|(id, kind, config, enabled)| DestinationRow {
            id,
            kind,
            config,
            enabled: enabled != 0,
        })
        .collect())
}

pub async fn enqueue_delivery(
    db: &Db,
    destination_id: &str,
    listen_id: Option<&str>,
    payload: &str,
) -> Result<(), DbError> {
    let ts = now();
    sqlx::query(
        "INSERT INTO delivery_queue (id, destination_id, listen_id, payload, next_attempt, created_at)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(Uuid::now_v7().to_string())
    .bind(destination_id)
    .bind(listen_id)
    .bind(payload)
    .bind(ts)
    .bind(ts)
    .execute(db.pool())
    .await?;
    Ok(())
}

/// One queued delivery row: (id, destination_id, listen_id, payload, attempts).
pub type DeliveryRow = (String, String, Option<String>, String, i64);

pub async fn due_deliveries(db: &Db, limit: i64) -> Result<Vec<DeliveryRow>, DbError> {
    sqlx::query_as(
        "SELECT id, destination_id, listen_id, payload, attempts FROM delivery_queue
         WHERE next_attempt <= $1 ORDER BY created_at LIMIT $2",
    )
    .bind(now())
    .bind(limit)
    .fetch_all(db.pool())
    .await
    .map_err(DbError::Sqlx)
}

pub async fn delivery_failed(
    db: &Db,
    id: &str,
    error: &str,
    retry_in_secs: Option<i64>,
) -> Result<(), DbError> {
    match retry_in_secs {
        Some(delay) => {
            sqlx::query(
                "UPDATE delivery_queue SET attempts = attempts + 1, next_attempt = $1 WHERE id = $2",
            )
            .bind(now() + delay)
            .bind(id)
            .execute(db.pool())
            .await?;
        }
        None => {
            let row: Option<(String, Option<String>, String)> = sqlx::query_as(
                "SELECT destination_id, listen_id, payload FROM delivery_queue WHERE id = $1",
            )
            .bind(id)
            .fetch_optional(db.pool())
            .await?;
            if let Some((dest, listen, payload)) = row {
                sqlx::query(
                    "INSERT INTO delivery_dlq (id, destination_id, listen_id, payload, last_error, created_at)
                     VALUES ($1, $2, $3, $4, $5, $6)",
                )
                .bind(Uuid::now_v7().to_string())
                .bind(dest)
                .bind(listen)
                .bind(payload)
                .bind(error)
                .bind(now())
                .execute(db.pool())
                .await?;
                sqlx::query("DELETE FROM delivery_queue WHERE id = $1")
                    .bind(id)
                    .execute(db.pool())
                    .await?;
            }
        }
    }
    Ok(())
}

pub async fn delivery_done(db: &Db, id: &str) -> Result<(), DbError> {
    sqlx::query("DELETE FROM delivery_queue WHERE id = $1")
        .bind(id)
        .execute(db.pool())
        .await?;
    Ok(())
}

/// App passwords for settings display (id, label, created_at).
pub async fn list_app_passwords(
    db: &Db,
    user_id: &str,
) -> Result<Vec<(String, String, i64)>, DbError> {
    sqlx::query_as(
        "SELECT id, label, created_at FROM app_passwords
         WHERE user_id = $1 AND revoked_at IS NULL ORDER BY created_at",
    )
    .bind(user_id)
    .fetch_all(db.pool())
    .await
    .map_err(DbError::Sqlx)
}

pub async fn revoke_app_password(db: &Db, user_id: &str, id: &str) -> Result<bool, DbError> {
    let n = sqlx::query(
        "UPDATE app_passwords SET revoked_at = $1
         WHERE id = $2 AND user_id = $3 AND revoked_at IS NULL",
    )
    .bind(chrono::Utc::now().timestamp())
    .bind(id)
    .bind(user_id)
    .execute(db.pool())
    .await?
    .rows_affected();
    Ok(n > 0)
}

/// Up to 5000 public listens for destination backfill:
/// (id, artist, track, album, listened_at), oldest first.
pub async fn backfill_listens(
    db: &Db,
    user_id: &str,
    since: i64,
) -> Result<Vec<(String, String, String, Option<String>, i64)>, DbError> {
    sqlx::query_as(
        "SELECT id, raw_artist, raw_track, raw_album, listened_at FROM listens
         WHERE user_id = $1 AND listened_at >= $2 AND visibility < 3
         ORDER BY listened_at LIMIT 5000",
    )
    .bind(user_id)
    .bind(since)
    .fetch_all(db.pool())
    .await
    .map_err(DbError::Sqlx)
}

/// Dead-letter rows for the admin panel, newest first:
/// (id, destination_id, listen_id, last_error, created_at).
pub async fn dlq_list(
    db: &Db,
    limit: i64,
) -> Result<Vec<(String, String, Option<String>, String, i64)>, DbError> {
    sqlx::query_as(
        "SELECT id, destination_id, listen_id, last_error, created_at FROM delivery_dlq
         ORDER BY created_at DESC LIMIT $1",
    )
    .bind(limit)
    .fetch_all(db.pool())
    .await
    .map_err(DbError::Sqlx)
}

/// All dead-letter rows with payloads for replay:
/// (id, destination_id, listen_id, payload).
pub async fn dlq_all(db: &Db) -> Result<Vec<(String, String, Option<String>, String)>, DbError> {
    sqlx::query_as("SELECT id, destination_id, listen_id, payload FROM delivery_dlq")
        .fetch_all(db.pool())
        .await
        .map_err(DbError::Sqlx)
}

pub async fn dlq_remove(db: &Db, id: &str) -> Result<(), DbError> {
    sqlx::query("DELETE FROM delivery_dlq WHERE id = $1")
        .bind(id)
        .execute(db.pool())
        .await?;
    Ok(())
}

// --- imports ----------------------------------------------------------------

pub async fn create_import(
    db: &Db,
    user_id: &str,
    source: &str,
    dry_run: bool,
) -> Result<String, DbError> {
    let id = Uuid::now_v7().to_string();
    sqlx::query(
        "INSERT INTO imports (id, user_id, source, dry_run, created_at)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(&id)
    .bind(user_id)
    .bind(source)
    .bind(i64::from(dry_run))
    .bind(now())
    .execute(db.pool())
    .await?;
    Ok(id)
}

pub async fn update_import(
    db: &Db,
    id: &str,
    status: &str,
    checkpoint: Option<&str>,
    report: Option<&str>,
) -> Result<(), DbError> {
    sqlx::query(
        "UPDATE imports SET status = $1, checkpoint = COALESCE($2, checkpoint),
             report = COALESCE($3, report)
         WHERE id = $4",
    )
    .bind(status)
    .bind(checkpoint)
    .bind(report)
    .bind(id)
    .execute(db.pool())
    .await?;
    Ok(())
}

pub async fn update_active_import(
    db: &Db,
    id: &str,
    status: &str,
    checkpoint: Option<&str>,
    report: Option<&str>,
) -> Result<bool, DbError> {
    let n = sqlx::query(
        "UPDATE imports SET status = $1, checkpoint = COALESCE($2, checkpoint),
             report = COALESCE($3, report)
         WHERE id = $4 AND status IN ('pending', 'running')",
    )
    .bind(status)
    .bind(checkpoint)
    .bind(report)
    .bind(id)
    .execute(db.pool())
    .await?
    .rows_affected();
    Ok(n > 0)
}

pub async fn resume_failed_import(db: &Db, id: &str, user_id: &str) -> Result<bool, DbError> {
    let n = sqlx::query(
        "UPDATE imports SET status = 'pending', report = '{}'
         WHERE id = $1 AND user_id = $2 AND status = 'failed'",
    )
    .bind(id)
    .bind(user_id)
    .execute(db.pool())
    .await?
    .rows_affected();
    Ok(n > 0)
}

/// Mark jobs left unfinished by a previous server process.
pub async fn recover_interrupted_imports(db: &Db) -> Result<usize, DbError> {
    let completed_dry_runs = sqlx::query(
        "UPDATE imports SET status = 'completed', report = COALESCE(report, $1)
         WHERE status = 'pending' AND dry_run = 1 AND checkpoint IS NULL",
    )
    .bind(r#"{"inserted":0,"duplicates":0,"skipped":0}"#)
    .execute(db.pool())
    .await?
    .rows_affected();
    let interrupted = sqlx::query(
        "UPDATE imports SET status = 'failed', report = $1
         WHERE status IN ('pending', 'running')",
    )
    .bind(r#"{"error":"Import interrupted by server restart"}"#)
    .execute(db.pool())
    .await?
    .rows_affected();
    Ok((completed_dry_runs + interrupted) as usize)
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
    async fn interrupted_imports_are_recovered_without_changing_completed_jobs() {
        let db = test_db().await;
        let user = users::create_user(&db, "u", "U", "password1", "user")
            .await
            .unwrap();
        let pending = create_import(&db, &user.id, "lastfm", false).await.unwrap();
        let running = create_import(&db, &user.id, "librefm", true).await.unwrap();
        update_import(
            &db,
            &running,
            "running",
            Some(r#"{"page":2,"total_pages":5}"#),
            None,
        )
        .await
        .unwrap();
        let completed = create_import(&db, &user.id, "csv", false).await.unwrap();
        update_import(&db, &completed, "completed", None, Some("{}"))
            .await
            .unwrap();
        let legacy_dry_run = create_import(&db, &user.id, "csv", true).await.unwrap();

        assert_eq!(recover_interrupted_imports(&db).await.unwrap(), 3);
        let status: String = sqlx::query_scalar("SELECT status FROM imports WHERE id = $1")
            .bind(&pending)
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(status, "failed");
        let status: String = sqlx::query_scalar("SELECT status FROM imports WHERE id = $1")
            .bind(&running)
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(status, "failed");
        let report: String = sqlx::query_scalar("SELECT report FROM imports WHERE id = $1")
            .bind(&running)
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert!(report.contains("Import interrupted"));
        let status: String = sqlx::query_scalar("SELECT status FROM imports WHERE id = $1")
            .bind(&completed)
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(status, "completed");
        let status: String = sqlx::query_scalar("SELECT status FROM imports WHERE id = $1")
            .bind(&legacy_dry_run)
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(status, "completed");
    }

    #[tokio::test]
    async fn failed_imports_resume_only_for_their_owner_and_keep_the_checkpoint() {
        let db = test_db().await;
        let user = users::create_user(&db, "u", "U", "password1", "user")
            .await
            .unwrap();
        let other_user = users::create_user(&db, "other", "Other", "password1", "user")
            .await
            .unwrap();
        let import_id = create_import(&db, &user.id, "lastfm", false).await.unwrap();
        let checkpoint = r#"{"page":2,"total_pages":5}"#;
        update_import(
            &db,
            &import_id,
            "failed",
            Some(checkpoint),
            Some(r#"{"error":"offline"}"#),
        )
        .await
        .unwrap();

        assert!(!resume_failed_import(&db, &import_id, &other_user.id)
            .await
            .unwrap());
        assert!(resume_failed_import(&db, &import_id, &user.id)
            .await
            .unwrap());
        assert!(!resume_failed_import(&db, &import_id, &user.id)
            .await
            .unwrap());

        let (status, saved_checkpoint, report): (String, String, String) =
            sqlx::query_as("SELECT status, checkpoint, report FROM imports WHERE id = $1")
                .bind(&import_id)
                .fetch_one(db.pool())
                .await
                .unwrap();
        assert_eq!(status, "pending");
        assert_eq!(saved_checkpoint, checkpoint);
        assert_eq!(report, "{}");
    }
}
