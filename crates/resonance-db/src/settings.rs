//! Instance-level server controls (admin panel): registration switch, user
//! cap, and signup-approval requirement. Stored in `instance_settings` so an
//! admin can change them at runtime; the `--registration-open` CLI flag only
//! seeds the initial value on first startup.

use crate::{db::Db, DbError};

const KEY_REGISTRATION_OPEN: &str = "registration_open";
const KEY_MAX_USERS: &str = "max_users";
const KEY_REQUIRE_APPROVAL: &str = "require_approval";

/// Snapshot of the runtime server controls plus the live user count.
pub struct InstanceSettings {
    pub registration_open: bool,
    pub max_users: Option<i64>,
    pub require_approval: bool,
    pub user_count: i64,
}

async fn get_raw(db: &Db, key: &str) -> Result<Option<String>, DbError> {
    sqlx::query_scalar::<_, Option<String>>("SELECT value FROM instance_settings WHERE key = $1")
        .bind(key)
        .fetch_optional(db.pool())
        .await
        .map(|row| row.flatten())
        .map_err(DbError::Sqlx)
}

fn parse_bool(raw: Option<String>, default: bool) -> bool {
    match raw.as_deref() {
        Some("1") | Some("true") => true,
        Some("0") | Some("false") => false,
        _ => default,
    }
}

fn parse_cap(raw: Option<String>) -> Option<i64> {
    let value: i64 = raw?.trim().parse().ok()?;
    (value >= 1).then_some(value)
}

/// Seed defaults on first startup. `INSERT … ON CONFLICT DO NOTHING` keeps
/// panel edits: the CLI flag only wins when the row does not exist yet.
pub async fn seed_defaults(db: &Db, registration_open: bool) -> Result<(), DbError> {
    let open = if registration_open { "1" } else { "0" };
    for (key, value) in [
        (KEY_REGISTRATION_OPEN, open),
        (KEY_MAX_USERS, "0"),
        (KEY_REQUIRE_APPROVAL, "0"),
    ] {
        sqlx::query(
            "INSERT INTO instance_settings (key, value) VALUES ($1, $2)
             ON CONFLICT(key) DO NOTHING",
        )
        .bind(key)
        .bind(value)
        .execute(db.pool())
        .await
        .map_err(DbError::Sqlx)?;
    }
    Ok(())
}

pub async fn user_count(db: &Db) -> Result<i64, DbError> {
    sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM users")
        .fetch_one(db.pool())
        .await
        .map_err(DbError::Sqlx)
}

/// Read the full runtime settings snapshot.
pub async fn get_all(db: &Db) -> Result<InstanceSettings, DbError> {
    Ok(InstanceSettings {
        registration_open: parse_bool(get_raw(db, KEY_REGISTRATION_OPEN).await?, true),
        max_users: parse_cap(get_raw(db, KEY_MAX_USERS).await?),
        require_approval: parse_bool(get_raw(db, KEY_REQUIRE_APPROVAL).await?, false),
        user_count: user_count(db).await?,
    })
}

/// True when a new signup would exceed the configured user cap.
pub async fn cap_reached(db: &Db) -> Result<bool, DbError> {
    let settings = get_all(db).await?;
    Ok(settings
        .max_users
        .is_some_and(|max| settings.user_count >= max))
}

/// Patch runtime settings. `None` keeps the current value; `Some(None)` on
/// the cap lifts it (unlimited).
pub async fn update(
    db: &Db,
    registration_open: Option<bool>,
    max_users: Option<Option<i64>>,
    require_approval: Option<bool>,
) -> Result<InstanceSettings, DbError> {
    if let Some(open) = registration_open {
        sqlx::query(
            "INSERT INTO instance_settings (key, value) VALUES ($1, $2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )
        .bind(KEY_REGISTRATION_OPEN)
        .bind(if open { "1" } else { "0" })
        .execute(db.pool())
        .await
        .map_err(DbError::Sqlx)?;
    }
    if let Some(cap) = max_users {
        match cap {
            Some(n) if n < 1 => {
                return Err(DbError::Auth("user cap must be at least 1".into()));
            }
            Some(n) => {
                sqlx::query(
                    "INSERT INTO instance_settings (key, value) VALUES ($1, $2)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                )
                .bind(KEY_MAX_USERS)
                .bind(n.to_string())
                .execute(db.pool())
                .await
                .map_err(DbError::Sqlx)?;
            }
            None => {
                sqlx::query(
                    "INSERT INTO instance_settings (key, value) VALUES ($1, '0')
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                )
                .bind(KEY_MAX_USERS)
                .execute(db.pool())
                .await
                .map_err(DbError::Sqlx)?;
            }
        }
    }
    if let Some(approval) = require_approval {
        sqlx::query(
            "INSERT INTO instance_settings (key, value) VALUES ($1, $2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        )
        .bind(KEY_REQUIRE_APPROVAL)
        .bind(if approval { "1" } else { "0" })
        .execute(db.pool())
        .await
        .map_err(DbError::Sqlx)?;
    }
    get_all(db).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::Db, schema};

    async fn test_db() -> Db {
        let db = Db::connect("sqlite::memory:").await.unwrap();
        schema::setup_sqlite(&db).await.unwrap();
        db
    }

    #[tokio::test]
    async fn defaults_seed_once_and_cli_flag_only_seeds() {
        let db = test_db().await;
        seed_defaults(&db, false).await.unwrap();
        let settings = get_all(&db).await.unwrap();
        assert!(!settings.registration_open);
        assert_eq!(settings.max_users, None);
        assert!(!settings.require_approval);
        // A later seed (e.g. restart with a different flag) must not clobber.
        seed_defaults(&db, true).await.unwrap();
        assert!(!get_all(&db).await.unwrap().registration_open);
    }

    #[tokio::test]
    async fn cap_round_trip_and_rejection() {
        let db = test_db().await;
        seed_defaults(&db, true).await.unwrap();
        assert!(!cap_reached(&db).await.unwrap());
        update(&db, None, Some(Some(2)), None).await.unwrap();
        assert_eq!(get_all(&db).await.unwrap().max_users, Some(2));
        assert!(update(&db, None, Some(Some(0)), None).await.is_err());
        assert!(update(&db, None, Some(Some(-3)), None).await.is_err());
        update(&db, None, Some(None), None).await.unwrap();
        assert_eq!(get_all(&db).await.unwrap().max_users, None);
        update(&db, Some(false), None, Some(true)).await.unwrap();
        let settings = get_all(&db).await.unwrap();
        assert!(!settings.registration_open);
        assert!(settings.require_approval);
    }
}
