//! Async storage for the Solo (SQLite) and Community/Public (Postgres)
//! profiles (migration plan §4).
//!
//! One portable query set (`$N` placeholders, `ON CONFLICT`, no SQLite-only
//! SQL) runs on both backends through `sqlx::Any`. See [`db::Db`].

pub mod api_keys;
pub mod db;
pub mod import_sqlite;
pub mod listens;
pub mod oauth;
pub mod recommendations;
pub mod schema;
pub mod settings;
pub mod social;
pub mod stats;
pub mod users;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum DbError {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn schema_applies_cleanly() {
        let db = db::Db::connect("sqlite::memory:").await.unwrap();
        schema::setup_sqlite(&db).await.unwrap();
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table'")
                .fetch_one(db.pool())
                .await
                .unwrap();
        assert!(count >= 15, "expected tables, got {count}");
        // Idempotent: a second run must not fail.
        schema::setup_sqlite(&db).await.unwrap();
    }
}
