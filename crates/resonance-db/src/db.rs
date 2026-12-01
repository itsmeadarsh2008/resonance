//! Async database handle shared by the Solo (SQLite) and Community/Public
//! (PostgreSQL) profiles (migration plan §4.1).
//!
//! One `sqlx::AnyPool` serves both backends with a single portable query set:
//! `$N` placeholders, `ON CONFLICT`, no SQLite-only SQL. SQLite pools use a
//! single connection (preserving Solo's single-writer semantics); Postgres
//! pools use up to 20.

use std::time::Duration;

use crate::DbError;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dialect {
    Sqlite,
    Postgres,
}

#[derive(Clone, Debug)]
pub struct Db {
    pool: sqlx::AnyPool,
    dialect: Dialect,
}

/// Numbered `$N` placeholders for statements assembled at runtime.
///
/// sqlx 0.9's `QueryBuilder::push_bind` emits `?` through the `Any` driver
/// without translating to `$N`, which Postgres rejects — so any dynamic
/// statement must number its own placeholders and `.bind()` values in the
/// same order. `$N` is valid on both backends (SQLite accepts the `$NNN`
/// form; the Phase-0 gate below pins it), keeping one portable query set.
#[derive(Debug, Default)]
pub struct Placeholders {
    next: usize,
}

impl Placeholders {
    /// Append the next `$N` placeholder to `sql`.
    pub fn push_sql(&mut self, sql: &mut String) {
        self.next += 1;
        use std::fmt::Write;
        write!(sql, "${}", self.next).expect("writing to a String cannot fail");
    }
}

/// Versioned DDL for the Community/Public (PostgreSQL) profile.
static POSTGRES_MIGRATIONS: sqlx::migrate::Migrator = sqlx::migrate!("./migrations/postgres");

impl Db {
    /// Connect to `sqlite:…`/`sqlite://…` (Solo) or `postgres://…`/`postgresql://…`
    /// (Community/Public). Applies the per-dialect session setup from the plan.
    pub async fn connect(url: &str) -> Result<Self, DbError> {
        sqlx::any::install_default_drivers();
        let lower = url.to_ascii_lowercase();
        let dialect = if lower.starts_with("postgres") {
            Dialect::Postgres
        } else {
            Dialect::Sqlite
        };
        let pool = sqlx::any::AnyPoolOptions::new()
            .max_connections(if dialect == Dialect::Postgres { 20 } else { 1 })
            .acquire_timeout(Duration::from_secs(5))
            .connect(url)
            .await
            .map_err(DbError::Sqlx)?;
        match dialect {
            Dialect::Sqlite => {
                sqlx::query("PRAGMA foreign_keys = ON")
                    .execute(&pool)
                    .await
                    .map_err(DbError::Sqlx)?;
                sqlx::query("PRAGMA busy_timeout = 5000")
                    .execute(&pool)
                    .await
                    .map_err(DbError::Sqlx)?;
            }
            Dialect::Postgres => {
                POSTGRES_MIGRATIONS
                    .run(&pool)
                    .await
                    .map_err(DbError::Migrate)?;
                sqlx::query("SET statement_timeout = '30s'")
                    .execute(&pool)
                    .await
                    .map_err(DbError::Sqlx)?;
                sqlx::query("SET lock_timeout = '5s'")
                    .execute(&pool)
                    .await
                    .map_err(DbError::Sqlx)?;
            }
        }
        Ok(Self { pool, dialect })
    }

    pub fn pool(&self) -> &sqlx::AnyPool {
        &self.pool
    }

    pub fn dialect(&self) -> Dialect {
        self.dialect
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Phase 0 exit gate: the same SQL string — repeated `$1`, integers,
    /// text, nulls, transactions, `rows_affected`, `ON CONFLICT DO NOTHING` —
    /// must work through the `Any` driver. Postgres runs the identical
    /// strings in CI (`TEST_DATABASE_URL`).
    #[tokio::test]
    async fn any_placeholders_and_transactions_work() {
        let db = Db::connect("sqlite::memory:").await.unwrap();
        assert_eq!(db.dialect(), Dialect::Sqlite);

        let row: (i64, String, i64) = sqlx::query_as("SELECT $1, $2, $1")
            .bind(41_i64)
            .bind("answer".to_string())
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(row, (41, "answer".to_string(), 41));

        let none: Option<String> = sqlx::query_scalar("SELECT $1")
            .bind(None::<String>)
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(none, None);

        sqlx::query("CREATE TABLE probe (id TEXT PRIMARY KEY, n INTEGER NOT NULL)")
            .execute(db.pool())
            .await
            .unwrap();

        // A rolled-back transaction leaves nothing behind.
        let mut tx = db.pool().begin().await.unwrap();
        sqlx::query("INSERT INTO probe (id, n) VALUES ($1, $2)")
            .bind("a")
            .bind(1_i64)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.rollback().await.unwrap();
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM probe")
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(count, 0);

        // Committed insert + idempotent re-insert via ON CONFLICT.
        let mut tx = db.pool().begin().await.unwrap();
        let affected = sqlx::query("INSERT INTO probe (id, n) VALUES ($1, $2)")
            .bind("a")
            .bind(1_i64)
            .execute(&mut *tx)
            .await
            .unwrap()
            .rows_affected();
        assert_eq!(affected, 1);
        let affected =
            sqlx::query("INSERT INTO probe (id, n) VALUES ($1, $2) ON CONFLICT DO NOTHING")
                .bind("a")
                .bind(2_i64)
                .execute(&mut *tx)
                .await
                .unwrap()
                .rows_affected();
        assert_eq!(affected, 0);
        tx.commit().await.unwrap();
        let kept: i64 = sqlx::query_scalar("SELECT n FROM probe WHERE id = $1")
            .bind("a")
            .fetch_one(db.pool())
            .await
            .unwrap();
        assert_eq!(kept, 1);
    }
}
