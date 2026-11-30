//! Instance-level server controls (admin panel): registration switch, user
//! cap, and signup-approval requirement. Stored in `instance_settings` so an
//! admin can change them at runtime; the `--registration-open` CLI flag only
//! seeds the initial value on first startup.

use rusqlite::{params, Connection, OptionalExtension};

use crate::DbError;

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

fn get_raw(conn: &Connection, key: &str) -> Result<Option<String>, DbError> {
    Ok(conn
        .query_row(
            "SELECT value FROM instance_settings WHERE key = ?1",
            params![key],
            |r| r.get(0),
        )
        .optional()
        .map_err(DbError::from)?
        .flatten())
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

/// Seed defaults on first startup. `INSERT OR IGNORE` keeps panel edits: the
/// CLI flag only wins when the row does not exist yet.
pub fn seed_defaults(conn: &Connection, registration_open: bool) -> Result<(), DbError> {
    conn.execute(
        "INSERT OR IGNORE INTO instance_settings (key, value) VALUES (?1, ?2)",
        params![KEY_REGISTRATION_OPEN, if registration_open { "1" } else { "0" }],
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO instance_settings (key, value) VALUES (?1, '0')",
        params![KEY_MAX_USERS],
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO instance_settings (key, value) VALUES (?1, '0')",
        params![KEY_REQUIRE_APPROVAL],
    )?;
    Ok(())
}

pub fn user_count(conn: &Connection) -> Result<i64, DbError> {
    Ok(conn.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))?)
}

/// Read the full runtime settings snapshot.
pub fn get_all(conn: &Connection) -> Result<InstanceSettings, DbError> {
    Ok(InstanceSettings {
        registration_open: parse_bool(get_raw(conn, KEY_REGISTRATION_OPEN)?, true),
        max_users: parse_cap(get_raw(conn, KEY_MAX_USERS)?),
        require_approval: parse_bool(get_raw(conn, KEY_REQUIRE_APPROVAL)?, false),
        user_count: user_count(conn)?,
    })
}

/// True when a new signup would exceed the configured user cap.
pub fn cap_reached(conn: &Connection) -> Result<bool, DbError> {
    let settings = get_all(conn)?;
    Ok(settings.max_users.is_some_and(|max| settings.user_count >= max))
}

/// Patch runtime settings. `None` keeps the current value; `Some(None)` on
/// the cap lifts it (unlimited).
pub fn update(
    conn: &Connection,
    registration_open: Option<bool>,
    max_users: Option<Option<i64>>,
    require_approval: Option<bool>,
) -> Result<InstanceSettings, DbError> {
    if let Some(open) = registration_open {
        conn.execute(
            "INSERT INTO instance_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![KEY_REGISTRATION_OPEN, if open { "1" } else { "0" }],
        )?;
    }
    if let Some(cap) = max_users {
        match cap {
            Some(n) if n < 1 => {
                return Err(DbError::Auth("user cap must be at least 1".into()));
            }
            Some(n) => {
                conn.execute(
                    "INSERT INTO instance_settings (key, value) VALUES (?1, ?2)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![KEY_MAX_USERS, n.to_string()],
                )?;
            }
            None => {
                conn.execute(
                    "INSERT INTO instance_settings (key, value) VALUES (?1, '0')
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![KEY_MAX_USERS],
                )?;
            }
        }
    }
    if let Some(approval) = require_approval {
        conn.execute(
            "INSERT INTO instance_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![KEY_REQUIRE_APPROVAL, if approval { "1" } else { "0" }],
        )?;
    }
    get_all(conn)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::open;

    #[test]
    fn defaults_seed_once_and_cli_flag_only_seeds() {
        let conn = open(":memory:").unwrap();
        seed_defaults(&conn, false).unwrap();
        let settings = get_all(&conn).unwrap();
        assert!(!settings.registration_open);
        assert_eq!(settings.max_users, None);
        assert!(!settings.require_approval);
        // A later seed (e.g. restart with a different flag) must not clobber.
        seed_defaults(&conn, true).unwrap();
        assert!(!get_all(&conn).unwrap().registration_open);
    }

    #[test]
    fn cap_round_trip_and_rejection() {
        let conn = open(":memory:").unwrap();
        seed_defaults(&conn, true).unwrap();
        assert!(!cap_reached(&conn).unwrap());
        update(&conn, None, Some(Some(2)), None).unwrap();
        assert_eq!(get_all(&conn).unwrap().max_users, Some(2));
        assert!(update(&conn, None, Some(Some(0)), None).is_err());
        assert!(update(&conn, None, Some(Some(-3)), None).is_err());
        update(&conn, None, Some(None), None).unwrap();
        assert_eq!(get_all(&conn).unwrap().max_users, None);
        update(&conn, Some(false), None, Some(true)).unwrap();
        let settings = get_all(&conn).unwrap();
        assert!(!settings.registration_open);
        assert!(settings.require_approval);
    }
}
