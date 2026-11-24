//! Solo-profile storage (SPEC §5.2, §16): SQLite schema + repositories.
//!
//! The SQL avoids Postgres-only constructs so the same statements run on
//! Postgres in the Community/Public profiles.

pub mod listens;
pub mod oauth;
pub mod schema;
pub mod stats;
pub mod social;
pub mod users;

use rusqlite::Connection;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum DbError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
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
    Ok(conn)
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
