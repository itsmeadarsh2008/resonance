//! Per-account API keys (SPEC §4.4, §9.2).
//!
//! Keys are shown once at mint time; only a SHA-256 hash is stored. They
//! authenticate native API calls via `Authorization: Bearer <key>` or
//! `X-API-Key: <key>` and carry a scope list like PATs.

use chrono::Utc;
use resonance_core::auth;
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use crate::DbError;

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
pub fn mint_api_key(
    conn: &Connection,
    user_id: &str,
    label: &str,
    scopes: &str,
) -> Result<(String, ApiKeyRow), DbError> {
    if !crate::users::is_active_user(conn, user_id)? {
        return Err(DbError::NotFound);
    }
    let id = Uuid::now_v7().to_string();
    let key = format!("rk_{}", auth::new_token());
    // `rk_` + 8 characters is enough to recognize a key in the UI.
    let prefix: String = key.chars().take(11).collect();
    let created_at = now();
    conn.execute(
        "INSERT INTO api_keys (id, user_id, label, prefix, key_hash, scopes, created_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7)",
        params![
            id,
            user_id,
            label,
            prefix,
            auth::token_hash(&key),
            scopes,
            created_at
        ],
    )?;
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

pub fn list_api_keys(conn: &Connection, user_id: &str) -> Result<Vec<ApiKeyRow>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT id, label, prefix, scopes, created_at, last_used_at FROM api_keys
         WHERE user_id = ?1 AND revoked_at IS NULL ORDER BY created_at DESC",
    )?;
    let rows = stmt.query_map(params![user_id], |r| {
        Ok(ApiKeyRow {
            id: r.get(0)?,
            label: r.get(1)?,
            prefix: r.get(2)?,
            scopes: r.get(3)?,
            created_at: r.get(4)?,
            last_used_at: r.get(5)?,
        })
    })?;
    rows.collect::<Result<Vec<_>, _>>().map_err(DbError::from)
}

pub fn revoke_api_key(conn: &Connection, user_id: &str, id: &str) -> Result<bool, DbError> {
    Ok(conn.execute(
        "UPDATE api_keys SET revoked_at = ?1
         WHERE user_id = ?2 AND id = ?3 AND revoked_at IS NULL",
        params![now(), user_id, id],
    )? > 0)
}

/// Resolve a plaintext key to `(user_id, scopes)` and record its use.
pub fn user_for_api_key(conn: &Connection, key: &str) -> Result<(String, String), DbError> {
    let row: Option<(String, String, String)> = conn
        .query_row(
            "SELECT k.id, k.user_id, k.scopes FROM api_keys k
             JOIN users u ON u.id = k.user_id
             WHERE k.key_hash = ?1 AND k.revoked_at IS NULL AND u.suspended_at IS NULL
               AND u.approved_at IS NOT NULL",
            params![auth::token_hash(key)],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let (id, user_id, scopes) = row.ok_or(DbError::NotFound)?;
    conn.execute(
        "UPDATE api_keys SET last_used_at = ?1 WHERE id = ?2",
        params![now(), id],
    )?;
    Ok((user_id, scopes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::open;
    use crate::users::create_user;

    #[test]
    fn mint_list_resolve_revoke() {
        let conn = open(":memory:").unwrap();
        let user = create_user(&conn, "keyring", "Keyring", "password1", "user").unwrap();
        let (key, row) = mint_api_key(&conn, &user.id, "laptop", "read").unwrap();
        assert!(key.starts_with("rk_"));
        assert_eq!(row.label, "laptop");
        assert_eq!(row.scopes, "read");

        let listed = list_api_keys(&conn, &user.id).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, row.id);
        assert_eq!(listed[0].last_used_at, None);

        let (uid, scopes) = user_for_api_key(&conn, &key).unwrap();
        assert_eq!(uid, user.id);
        assert_eq!(scopes, "read");
        assert!(user_for_api_key(&conn, "rk_wrong").is_err());
        assert!(list_api_keys(&conn, &user.id).unwrap()[0]
            .last_used_at
            .is_some());

        assert!(revoke_api_key(&conn, &user.id, &row.id).unwrap());
        assert!(user_for_api_key(&conn, &key).is_err());
        assert!(list_api_keys(&conn, &user.id).unwrap().is_empty());
    }
}
