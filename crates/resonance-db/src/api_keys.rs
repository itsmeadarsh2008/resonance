//! Per-account API keys (SPEC §4.4, §9.2).
//!
//! Keys are shown once at mint time; only a SHA-256 hash is stored. They
//! authenticate native API calls via `Authorization: Bearer <key>` or
//! `X-API-Key: <key>` and carry a scope list like PATs.

use chrono::Utc;
use resonance_core::auth;
use uuid::Uuid;

use crate::{db::Db, DbError};

pub struct ApiKeyRow {
    pub id: String,
    pub label: String,
    pub prefix: String,
    pub scopes: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
}

fn now() -> i64 {
    Utc::now().timestamp()
}

/// Mint a key for `user_id`. Returns the plaintext key (shown once) and the
/// stored row metadata.
pub async fn mint_api_key(
    db: &Db,
    user_id: &str,
    label: &str,
    scopes: &str,
) -> Result<(String, ApiKeyRow), DbError> {
    if !crate::users::is_active_user(db, user_id).await? {
        return Err(DbError::NotFound);
    }
    let id = Uuid::now_v7().to_string();
    let key = format!("rk_{}", auth::new_token());
    // `rk_` + 8 characters is enough to recognize a key in the UI.
    let prefix: String = key.chars().take(11).collect();
    let created_at = now();
    sqlx::query(
        "INSERT INTO api_keys (id, user_id, label, prefix, key_hash, scopes, created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(&id)
    .bind(user_id)
    .bind(label)
    .bind(&prefix)
    .bind(auth::token_hash(&key))
    .bind(scopes)
    .bind(created_at)
    .execute(db.pool())
    .await?;
    Ok((
        key,
        ApiKeyRow {
            id,
            label: label.to_string(),
            prefix,
            scopes: scopes.to_string(),
            created_at,
            last_used_at: None,
        },
    ))
}

pub async fn list_api_keys(db: &Db, user_id: &str) -> Result<Vec<ApiKeyRow>, DbError> {
    let rows: Vec<(String, String, String, String, i64, Option<i64>)> = sqlx::query_as(
        "SELECT id, label, prefix, scopes, created_at, last_used_at FROM api_keys
         WHERE user_id = $1 AND revoked_at IS NULL ORDER BY created_at DESC",
    )
    .bind(user_id)
    .fetch_all(db.pool())
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(id, label, prefix, scopes, created_at, last_used_at)| ApiKeyRow {
                id,
                label,
                prefix,
                scopes,
                created_at,
                last_used_at,
            },
        )
        .collect())
}

pub async fn revoke_api_key(db: &Db, user_id: &str, id: &str) -> Result<bool, DbError> {
    let n = sqlx::query(
        "UPDATE api_keys SET revoked_at = $1
         WHERE user_id = $2 AND id = $3 AND revoked_at IS NULL",
    )
    .bind(now())
    .bind(user_id)
    .bind(id)
    .execute(db.pool())
    .await?
    .rows_affected();
    Ok(n > 0)
}

/// Resolve a plaintext key to `(user_id, scopes)` and record its use.
pub async fn user_for_api_key(db: &Db, key: &str) -> Result<(String, String), DbError> {
    let row: Option<(String, String, String)> = sqlx::query_as(
        "SELECT k.id, k.user_id, k.scopes FROM api_keys k
         JOIN users u ON u.id = k.user_id
         WHERE k.key_hash = $1 AND k.revoked_at IS NULL AND u.suspended_at IS NULL
           AND u.approved_at IS NOT NULL",
    )
    .bind(auth::token_hash(key))
    .fetch_optional(db.pool())
    .await?;
    let (id, user_id, scopes) = row.ok_or(DbError::NotFound)?;
    sqlx::query("UPDATE api_keys SET last_used_at = $1 WHERE id = $2")
        .bind(now())
        .bind(&id)
        .execute(db.pool())
        .await?;
    Ok((user_id, scopes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::Db, schema, users::create_user};

    async fn test_db() -> Db {
        let db = Db::connect("sqlite::memory:").await.unwrap();
        schema::setup_sqlite(&db).await.unwrap();
        db
    }

    #[tokio::test]
    async fn mint_list_resolve_revoke() {
        let db = test_db().await;
        let user = create_user(&db, "keyring", "Keyring", "password1", "user")
            .await
            .unwrap();
        let (key, row) = mint_api_key(&db, &user.id, "laptop", "read").await.unwrap();
        assert!(key.starts_with("rk_"));
        assert_eq!(row.label, "laptop");
        assert_eq!(row.scopes, "read");

        let listed = list_api_keys(&db, &user.id).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, row.id);
        assert_eq!(listed[0].last_used_at, None);

        let (uid, scopes) = user_for_api_key(&db, &key).await.unwrap();
        assert_eq!(uid, user.id);
        assert_eq!(scopes, "read");
        assert!(user_for_api_key(&db, "rk_wrong").await.is_err());
        assert!(list_api_keys(&db, &user.id).await.unwrap()[0]
            .last_used_at
            .is_some());

        assert!(revoke_api_key(&db, &user.id, &row.id).await.unwrap());
        assert!(user_for_api_key(&db, &key).await.is_err());
        assert!(list_api_keys(&db, &user.id).await.unwrap().is_empty());
    }
}
