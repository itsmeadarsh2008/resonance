//! Solo-profile storage (SPEC §5.2, §16): SQLite schema + repositories.
//!
//! The SQL avoids Postgres-only constructs so the same statements run on
//! Postgres in the Community/Public profiles.

pub mod api_keys;
pub mod db;
pub mod listens;
pub mod oauth;
pub mod recommendations;
pub mod schema;
pub mod settings;
pub mod social;
pub mod stats;
pub mod users;

use rusqlite::Connection;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DbError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("database error: {0}")]
    Sqlx(#[from] sqlx::Error),
    #[error("migration error: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    #[error("not found")]
    NotFound,
    #[error("already exists")]
    Conflict,
    #[error("auth error: {0}")]
    Auth(String),
}

/// Open (or create) a database and apply the schema. `:memory:` is valid.
pub fn open(path: &str) -> Result<Connection, DbError> {
    let conn = Connection::open(path)?;
    conn.execute_batch("PRAGMA foreign_keys = ON")?;
    conn.execute_batch(schema::SCHEMA_SQL)?;
    migrate(&conn)?;
    Ok(conn)
}

/// Additive migrations for databases created before a column existed.
/// `SCHEMA_SQL` only runs `CREATE TABLE IF NOT EXISTS`, so new columns must
/// be backfilled here. Every step is idempotent.
fn migrate(conn: &Connection) -> Result<(), DbError> {
    add_column_if_missing(conn, "users", "avatar", "TEXT")?;
    add_column_if_missing(conn, "users", "suspended_at", "INTEGER")?;
    if add_column_if_missing(conn, "users", "approved_at", "INTEGER")? {
        // Accounts created before approval existed are grandfathered in.
        // This runs exactly once (when the column is created), so later
        // pending signups (approved_at NULL) are never auto-approved.
        conn.execute_batch(
            "UPDATE users SET approved_at = created_at WHERE approved_at IS NULL",
        )?;
    }
    add_column_if_missing(conn, "users", "appearance_font", "TEXT NOT NULL DEFAULT ''")?;
    add_column_if_missing(
        conn,
        "users",
        "appearance_font_provider",
        "TEXT NOT NULL DEFAULT 'coollabs'",
    )?;
    add_column_if_missing(conn, "users", "appearance_background_url", "TEXT")?;
    add_column_if_missing(
        conn,
        "users",
        "appearance_background_kind",
        "TEXT NOT NULL DEFAULT 'image'",
    )?;
    add_column_if_missing(
        conn,
        "users",
        "appearance_background_dim",
        "INTEGER NOT NULL DEFAULT 60",
    )?;
    add_column_if_missing(
        conn,
        "users",
        "appearance_card_transparency",
        "INTEGER NOT NULL DEFAULT 0",
    )?;
    add_column_if_missing(
        conn,
        "users",
        "appearance_align",
        "TEXT NOT NULL DEFAULT 'center'",
    )?;
    Ok(())
}

/// Adds the column when missing; returns true when it was created.
fn add_column_if_missing(
    conn: &Connection,
    table: &str,
    column: &str,
    ty: &str,
) -> Result<bool, DbError> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let exists = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .filter_map(Result::ok)
        .any(|name| name == column);
    drop(stmt);
    if !exists {
        conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {ty}"))?;
        return Ok(true);
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_applies_cleanly() {
        let conn = open(":memory:").unwrap();
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(count >= 15, "expected tables, got {count}");
    }
}
