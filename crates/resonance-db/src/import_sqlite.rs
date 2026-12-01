//! One-shot SQLite → database copy (migration plan §7).
//!
//! Reads every row from a Solo SQLite file and inserts it into the target
//! [`Db`] (a fresh Postgres database or another SQLite file) with
//! `ON CONFLICT DO NOTHING`, so reruns are safe. Only columns present on
//! both sides are copied, so files written by older releases import cleanly;
//! the runtime setup/migrations backfill whatever is missing.

use crate::{db::Db, DbError};

#[derive(Clone, Copy)]
enum ColKind {
    Int,
    Text,
}

struct TableSpec {
    name: &'static str,
    cols: &'static [(&'static str, ColKind)],
}

use ColKind::{Int, Text};

/// Must stay in sync with `schema::SCHEMA_SQL` and
/// `migrations/postgres/0001_core.sql`.
const TABLES: &[TableSpec] = &[
    TableSpec {
        name: "users",
        cols: &[
            ("id", Text),
            ("username", Text),
            ("display_name", Text),
            ("avatar", Text),
            ("password_hash", Text),
            ("email", Text),
            ("country", Text),
            ("timezone", Text),
            ("privacy_profile", Int),
            ("privacy_history", Int),
            ("privacy_nowplaying", Int),
            ("scrobble_count", Int),
            ("phase", Text),
            ("role", Text),
            ("suspended_at", Int),
            ("created_at", Int),
            ("approved_at", Int),
            ("appearance_font", Text),
            ("appearance_font_provider", Text),
            ("appearance_background_url", Text),
            ("appearance_background_kind", Text),
            ("appearance_background_dim", Int),
            ("appearance_card_transparency", Int),
            ("appearance_align", Text),
        ],
    },
    TableSpec {
        name: "instance_settings",
        cols: &[("key", Text), ("value", Text)],
    },
    TableSpec {
        name: "app_passwords",
        cols: &[
            ("id", Text),
            ("user_id", Text),
            ("label", Text),
            ("token_hash", Text),
            ("md5_verifier", Text),
            ("created_at", Int),
            ("revoked_at", Int),
        ],
    },
    TableSpec {
        name: "auth_tokens",
        cols: &[
            ("token_hash", Text),
            ("user_id", Text),
            ("api_key", Text),
            ("created_at", Int),
            ("expires_at", Int),
            ("consumed_at", Int),
        ],
    },
    TableSpec {
        name: "sessions",
        cols: &[
            ("sk_hash", Text),
            ("user_id", Text),
            ("api_key", Text),
            ("created_at", Int),
            ("revoked_at", Int),
        ],
    },
    TableSpec {
        name: "api_clients",
        cols: &[
            ("api_key", Text),
            ("secret", Text),
            ("name", Text),
            ("disabled_at", Int),
        ],
    },
    TableSpec {
        name: "personal_access_tokens",
        cols: &[
            ("token_hash", Text),
            ("user_id", Text),
            ("label", Text),
            ("scopes", Text),
            ("created_at", Int),
            ("revoked_at", Int),
        ],
    },
    TableSpec {
        name: "api_keys",
        cols: &[
            ("id", Text),
            ("user_id", Text),
            ("label", Text),
            ("prefix", Text),
            ("key_hash", Text),
            ("scopes", Text),
            ("created_at", Int),
            ("last_used_at", Int),
            ("revoked_at", Int),
        ],
    },
    TableSpec {
        name: "listens",
        cols: &[
            ("id", Text),
            ("user_id", Text),
            ("listened_at", Int),
            ("recording_id", Text),
            ("raw_artist", Text),
            ("raw_track", Text),
            ("raw_album", Text),
            ("raw_album_artist", Text),
            ("duration_ms", Int),
            ("source", Text),
            ("client", Text),
            ("additional", Text),
            ("dedupe_key", Text),
            ("visibility", Int),
            ("created_at", Int),
        ],
    },
    TableSpec {
        name: "recommendation_seeds",
        cols: &[
            ("user_id", Text),
            ("genres_json", Text),
            ("artists_json", Text),
            ("updated_at", Int),
        ],
    },
    TableSpec {
        name: "recommendation_tracks",
        cols: &[
            ("track_key", Text),
            ("artist", Text),
            ("title", Text),
            ("album", Text),
            ("genres_json", Text),
            ("tags_json", Text),
            ("release_year", Int),
            ("duration_ms", Int),
            ("first_seen_at", Int),
            ("metadata_source", Text),
        ],
    },
    TableSpec {
        name: "recommendation_embeddings",
        cols: &[
            ("track_key", Text),
            ("model", Text),
            ("vector_json", Text),
            ("updated_at", Int),
        ],
    },
    TableSpec {
        name: "recommendation_profiles",
        cols: &[
            ("user_id", Text),
            ("model", Text),
            ("vector_json", Text),
            ("source_count", Int),
            ("updated_at", Int),
        ],
    },
    TableSpec {
        name: "recommendation_cache",
        cols: &[
            ("user_id", Text),
            ("response_json", Text),
            ("expires_at", Int),
        ],
    },
    TableSpec {
        name: "loves",
        cols: &[
            ("user_id", Text),
            ("artist", Text),
            ("track", Text),
            ("recording_id", Text),
            ("created_at", Int),
        ],
    },
    TableSpec {
        name: "nowplaying",
        cols: &[
            ("user_id", Text),
            ("artist", Text),
            ("track", Text),
            ("album", Text),
            ("started_at", Int),
            ("expires_at", Int),
        ],
    },
    TableSpec {
        name: "follows",
        cols: &[
            ("follower_id", Text),
            ("followed_id", Text),
            ("approved_at", Int),
            ("created_at", Int),
        ],
    },
    TableSpec {
        name: "blocks",
        cols: &[
            ("blocker_id", Text),
            ("blocked_id", Text),
            ("created_at", Int),
        ],
    },
    TableSpec {
        name: "user_rules",
        cols: &[
            ("id", Text),
            ("user_id", Text),
            ("name", Text),
            ("field", Text),
            ("pattern", Text),
            ("action", Text),
            ("replacement", Text),
            ("position", Int),
            ("enabled", Int),
            ("created_at", Int),
        ],
    },
    TableSpec {
        name: "user_tags",
        cols: &[
            ("user_id", Text),
            ("entity_type", Text),
            ("entity_artist", Text),
            ("entity_name", Text),
            ("tag", Text),
            ("created_at", Int),
        ],
    },
    TableSpec {
        name: "entity_aliases",
        cols: &[("canonical", Text), ("alias", Text), ("kind", Text)],
    },
    TableSpec {
        name: "destinations",
        cols: &[
            ("id", Text),
            ("user_id", Text),
            ("kind", Text),
            ("config", Text),
            ("enabled", Int),
            ("created_at", Int),
        ],
    },
    TableSpec {
        name: "delivery_queue",
        cols: &[
            ("id", Text),
            ("destination_id", Text),
            ("listen_id", Text),
            ("payload", Text),
            ("attempts", Int),
            ("next_attempt", Int),
            ("created_at", Int),
        ],
    },
    TableSpec {
        name: "delivery_dlq",
        cols: &[
            ("id", Text),
            ("destination_id", Text),
            ("listen_id", Text),
            ("payload", Text),
            ("last_error", Text),
            ("created_at", Int),
        ],
    },
    TableSpec {
        name: "imports",
        cols: &[
            ("id", Text),
            ("user_id", Text),
            ("source", Text),
            ("status", Text),
            ("checkpoint", Text),
            ("dry_run", Int),
            ("report", Text),
            ("created_at", Int),
        ],
    },
    TableSpec {
        name: "aggregate_daily",
        cols: &[
            ("user_id", Text),
            ("day", Text),
            ("artist", Text),
            ("track", Text),
            ("plays", Int),
        ],
    },
    TableSpec {
        name: "plugin_installs",
        cols: &[
            ("plugin_id", Text),
            ("enabled", Int),
            ("config", Text),
            ("installed_at", Int),
        ],
    },
    TableSpec {
        name: "web_sessions",
        cols: &[("id", Text), ("data", Text), ("expiry", Int)],
    },
    TableSpec {
        name: "notifications",
        cols: &[
            ("id", Text),
            ("user_id", Text),
            ("kind", Text),
            ("text", Text),
            ("read_at", Int),
            ("created_at", Int),
        ],
    },
    TableSpec {
        name: "oauth_clients",
        cols: &[
            ("client_id", Text),
            ("secret_hash", Text),
            ("name", Text),
            ("owner_id", Text),
            ("redirect_uris", Text),
            ("created_at", Int),
        ],
    },
    TableSpec {
        name: "oauth_codes",
        cols: &[
            ("code_hash", Text),
            ("client_id", Text),
            ("user_id", Text),
            ("redirect_uri", Text),
            ("challenge", Text),
            ("scopes", Text),
            ("expires_at", Int),
            ("used_at", Int),
        ],
    },
    TableSpec {
        name: "audit_log",
        cols: &[
            ("id", Text),
            ("user_id", Text),
            ("action", Text),
            ("detail", Text),
            ("created_at", Int),
        ],
    },
];

#[derive(Debug)]
pub struct CopyStats {
    pub tables: Vec<(String, i64)>,
    pub total_rows: i64,
}

async fn source_columns(src: &Db, table: &str) -> Result<Vec<String>, DbError> {
    // Audited: table is a hardcoded TABLES entry, never user input.
    let cols: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT name FROM pragma_table_info('{table}')"
    )))
    .fetch_all(src.pool())
    .await
    .map_err(DbError::Sqlx)?;
    Ok(cols)
}

/// Copy one table's common columns from `src` to `dst`.
async fn copy_table(src: &Db, dst: &Db, spec: &TableSpec) -> Result<i64, DbError> {
    let src_cols = match source_columns(src, spec.name).await {
        Ok(cols) if !cols.is_empty() => cols,
        _ => return Ok(0), // table missing in this (older) file: nothing to copy.
    };
    let cols: Vec<(&str, ColKind)> = spec
        .cols
        .iter()
        .filter(|(name, _)| src_cols.iter().any(|c| c == name))
        .map(|(name, kind)| (*name, *kind))
        .collect();
    if cols.is_empty() {
        return Ok(0);
    }
    // Audited: identifiers come from the hardcoded TABLES spec (filtered by
    // what the source actually has); only values are bound.
    let select = format!(
        "SELECT {} FROM {}",
        cols.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", "),
        spec.name,
    );
    let rows: Vec<sqlx::any::AnyRow> = sqlx::query(sqlx::AssertSqlSafe(select))
        .fetch_all(src.pool())
        .await
        .map_err(DbError::Sqlx)?;
    use sqlx::Row;
    let mut copied = 0i64;
    for chunk in rows.chunks(200) {
        // Numbered placeholders: `QueryBuilder::push_bind` emits `?`
        // through the `Any` driver, which Postgres rejects (see `Placeholders`).
        let mut sql = format!(
            "INSERT INTO {} ({}) VALUES ",
            spec.name,
            cols.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ")
        );
        let mut ph = crate::db::Placeholders::default();
        for (i, _) in chunk.iter().enumerate() {
            if i > 0 {
                sql.push_str(", ");
            }
            sql.push('(');
            for (j, _) in cols.iter().enumerate() {
                if j > 0 {
                    sql.push_str(", ");
                }
                ph.push_sql(&mut sql);
            }
            sql.push(')');
        }
        sql.push_str(" ON CONFLICT DO NOTHING");
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql));
        for row in chunk {
            for (i, (_, kind)) in cols.iter().enumerate() {
                match kind {
                    ColKind::Int => {
                        query = query.bind(row.try_get::<Option<i64>, usize>(i).unwrap_or(None));
                    }
                    ColKind::Text => {
                        query = query.bind(row.try_get::<Option<String>, usize>(i).unwrap_or(None));
                    }
                }
            }
        }
        copied += query
            .execute(dst.pool())
            .await
            .map_err(DbError::Sqlx)?
            .rows_affected() as i64;
    }
    Ok(copied)
}

/// Copy a whole Solo SQLite file into the target database.
pub async fn import_sqlite_file(src: &Db, dst: &Db) -> Result<CopyStats, DbError> {
    let mut tables = Vec::new();
    let mut total_rows = 0i64;
    for spec in TABLES {
        let n = copy_table(src, dst, spec).await?;
        total_rows += n;
        tables.push((spec.name.to_string(), n));
    }
    Ok(CopyStats { tables, total_rows })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{schema, users};

    #[tokio::test]
    async fn copies_a_solo_file_into_a_fresh_database() {
        let dir =
            std::env::temp_dir().join(format!("resonance-import-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src_path = dir.join("src.sqlite");
        let src_url = format!("sqlite://{}?mode=rwc", src_path.display());
        let src = Db::connect(&src_url).await.unwrap();
        schema::setup_sqlite(&src).await.unwrap();
        let uid = users::create_user(&src, "mover", "Mover", "password1", "user")
            .await
            .unwrap()
            .id;
        crate::listens::insert_listen(
            &src,
            &crate::listens::ListenInsert {
                user_id: uid.clone(),
                listened_at: 1_700_000_000,
                raw_artist: "Slowdive".into(),
                raw_track: "Alison".into(),
                raw_album: None,
                raw_album_artist: None,
                duration_ms: None,
                source: "test".into(),
                client: None,
                additional: "{}".into(),
                visibility: 0,
            },
        )
        .await
        .unwrap();
        drop(src);

        let dst = Db::connect("sqlite::memory:").await.unwrap();
        schema::setup_sqlite(&dst).await.unwrap();
        let src = Db::connect(&format!("sqlite://{}?mode=ro", src_path.display()))
            .await
            .unwrap();
        let stats = import_sqlite_file(&src, &dst).await.unwrap();
        assert!(stats.total_rows >= 2, "copied {stats:?}");
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM listens WHERE user_id = $1")
            .bind(&uid)
            .fetch_one(dst.pool())
            .await
            .unwrap();
        assert_eq!(count, 1);
        let name: String = sqlx::query_scalar("SELECT username FROM users WHERE id = $1")
            .bind(&uid)
            .fetch_one(dst.pool())
            .await
            .unwrap();
        assert_eq!(name, "mover");
        // Reruns are safe (idempotent).
        let again = import_sqlite_file(&src, &dst).await.unwrap();
        assert_eq!(again.total_rows, 0);
        std::fs::remove_dir_all(&dir).ok();
    }
}
