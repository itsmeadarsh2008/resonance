//! User + credential repositories (SPEC §9).

use chrono::Utc;
use resonance_core::auth;
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use crate::DbError;

pub struct UserRow {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub avatar: Option<String>,
    pub password_hash: String,
    pub role: String,
    pub scrobble_count: i64,
    pub phase: String,
}

fn now() -> i64 {
    Utc::now().timestamp()
}

pub fn create_user(
    conn: &Connection,
    username: &str,
    display_name: &str,
    password: &str,
    role: &str,
) -> Result<UserRow, DbError> {
    create_user_with_avatar(conn, username, display_name, password, role, None)
}

pub fn create_user_with_avatar(
    conn: &Connection,
    username: &str,
    display_name: &str,
    password: &str,
    role: &str,
    avatar: Option<&str>,
) -> Result<UserRow, DbError> {
    let id = Uuid::now_v7().to_string();
    let hash = auth::hash_password(password).map_err(|e| DbError::Auth(e.to_string()))?;
    match conn.execute(
        "INSERT INTO users (id, username, display_name, avatar, password_hash, role, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7)",
        params![id, username, display_name, avatar, hash, role, now()],
    ) {
        Ok(_) => find_user_by_id(conn, &id),
        Err(rusqlite::Error::SqliteFailure(e, _))
            if e.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            Err(DbError::Conflict)
        }
        Err(e) => Err(DbError::Sqlite(e)),
    }
}

/// Update the self-service profile fields. `avatar` is a patch: `None`
/// keeps the current picture, `Some(None)` removes it, `Some(Some(url))`
/// replaces it.
pub fn update_profile(
    conn: &Connection,
    user_id: &str,
    display_name: Option<&str>,
    avatar: Option<Option<&str>>,
) -> Result<UserRow, DbError> {
    let current = find_user_by_id(conn, user_id)?;
    let name = display_name.unwrap_or(&current.display_name);
    let picture = match avatar {
        Some(next) => next,
        None => current.avatar.as_deref(),
    };
    conn.execute(
        "UPDATE users SET display_name = ?1, avatar = ?2 WHERE id = ?3",
        params![name, picture, user_id],
    )?;
    find_user_by_id(conn, user_id)
}

pub fn find_user_by_id(conn: &Connection, id: &str) -> Result<UserRow, DbError> {
    conn.query_row(
        "SELECT id, username, display_name, avatar, password_hash, role, scrobble_count, phase FROM users WHERE id = ?1",
        params![id],
        row_user,
    )
    .optional()?
    .ok_or(DbError::NotFound)
}

pub fn find_user_by_name(conn: &Connection, username: &str) -> Result<UserRow, DbError> {
    conn.query_row(
        "SELECT id, username, display_name, avatar, password_hash, role, scrobble_count, phase FROM users WHERE username = ?1",
        params![username],
        row_user,
    )
    .optional()?
    .ok_or(DbError::NotFound)
}

fn row_user(r: &rusqlite::Row) -> Result<UserRow, rusqlite::Error> {
    Ok(UserRow {
        id: r.get(0)?,
        username: r.get(1)?,
        display_name: r.get(2)?,
        avatar: r.get(3)?,
        password_hash: r.get(4)?,
        role: r.get(5)?,
        scrobble_count: r.get(6)?,
        phase: r.get(7)?,
    })
}

/// Mint a single-use auth token (web/desktop flow, 60 min TTL).
/// Unbound until the user approves it (browser step, §4.1 web auth).
pub fn mint_auth_token(conn: &Connection, api_key: &str) -> Result<String, DbError> {
    let token = auth::new_token();
    conn.execute(
        "INSERT INTO auth_tokens (token_hash, user_id, api_key, created_at, expires_at) VALUES (?1,NULL,?2,?3,?4)",
        params![auth::token_hash(&token), api_key, now(), now() + 3600],
    )?;
    Ok(token)
}

/// Bind a token to the approving user (the `cb` browser step).
pub fn approve_auth_token(conn: &Connection, token: &str, user_id: &str) -> Result<(), DbError> {
    let n = conn.execute(
        "UPDATE auth_tokens SET user_id = ?1 WHERE token_hash = ?2 AND consumed_at IS NULL",
        params![user_id, auth::token_hash(token)],
    )?;
    if n == 0 {
        return Err(DbError::NotFound);
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub enum TokenState {
    Unapproved,
    Gone,
}

/// Consume a token into a session key. Single-use, expiry-checked; the
/// token must have been approved by the user first.
pub fn consume_auth_token(conn: &Connection, token: &str) -> Result<(String, String), TokenState> {
    let hash = auth::token_hash(token);
    let row: Option<(Option<String>, String, i64, Option<i64>)> = conn
        .query_row(
            "SELECT user_id, api_key, expires_at, consumed_at FROM auth_tokens WHERE token_hash = ?1",
            params![hash],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(|_| TokenState::Gone)?;
    let (user_id, api_key, expires_at, consumed_at) = match row {
        None => return Err(TokenState::Gone),
        Some(r) => r,
    };
    if consumed_at.is_some() || expires_at < now() {
        return Err(TokenState::Gone);
    }
    let user_id = match user_id {
        Some(u) => u,
        None => return Err(TokenState::Unapproved),
    };
    conn.execute(
        "UPDATE auth_tokens SET consumed_at = ?1 WHERE token_hash = ?2",
        params![now(), hash],
    )
    .map_err(|_| TokenState::Gone)?;
    let sk = auth::new_token();
    conn.execute(
        "INSERT INTO sessions (sk_hash, user_id, api_key, created_at) VALUES (?1,?2,?3,?4)",
        params![auth::token_hash(&sk), user_id, api_key, now()],
    )
    .map_err(|_| TokenState::Gone)?;
    Ok((user_id, sk))
}

/// Password/mobile login straight to a session key.
pub fn login_session(conn: &Connection, user_id: &str, api_key: &str) -> Result<String, DbError> {
    let sk = auth::new_token();
    conn.execute(
        "INSERT INTO sessions (sk_hash, user_id, api_key, created_at) VALUES (?1,?2,?3,?4)",
        params![auth::token_hash(&sk), user_id, api_key, now()],
    )?;
    Ok(sk)
}

/// Resolve a session key to its user (revocation-checked).
pub fn user_for_session(conn: &Connection, sk: &str) -> Result<String, DbError> {
    conn.query_row(
        "SELECT user_id FROM sessions WHERE sk_hash = ?1 AND revoked_at IS NULL",
        params![auth::token_hash(sk)],
        |r| r.get(0),
    )
    .optional()?
    .ok_or(DbError::NotFound)
}

/// Create an app password; returns the plaintext once (never stored).
pub fn create_app_password(
    conn: &Connection,
    user_id: &str,
    label: &str,
) -> Result<String, DbError> {
    let pw = auth::new_token();
    conn.execute(
        "INSERT INTO app_passwords (id, user_id, label, token_hash, md5_verifier, created_at) VALUES (?1,?2,?3,?4,?5,?6)",
        params![
            Uuid::now_v7().to_string(),
            user_id,
            label,
            auth::token_hash(&pw),
            auth::app_password_verifier(&pw),
            now()
        ],
    )?;
    Ok(pw)
}

/// Find the md5 verifier for an app password by trying all of a user's rows
/// (token hashes are salted by randomness, so compare hashes).
pub fn md5_verifier_for(
    conn: &Connection,
    user_id: &str,
    app_password: &str,
) -> Result<String, DbError> {
    let hash = auth::token_hash(app_password);
    conn.query_row(
        "SELECT md5_verifier FROM app_passwords WHERE user_id = ?1 AND token_hash = ?2 AND revoked_at IS NULL",
        params![user_id, hash],
        |r| r.get(0),
    )
    .optional()?
    .ok_or(DbError::NotFound)
}

/// Mint a personal access / ListenBrainz token.
pub fn mint_pat(
    conn: &Connection,
    user_id: &str,
    label: &str,
    scopes: &str,
) -> Result<String, DbError> {
    let token = auth::new_token();
    conn.execute(
        "INSERT INTO personal_access_tokens (token_hash, user_id, label, scopes, created_at) VALUES (?1,?2,?3,?4,?5)",
        params![auth::token_hash(&token), user_id, label, scopes, now()],
    )?;
    Ok(token)
}

pub struct PatRow {
    pub prefix: String,
    pub label: String,
    pub scopes: String,
    pub created_at: i64,
}

/// List a user's tokens (prefix only — the secret is shown once at mint).
pub fn list_pats(conn: &Connection, user_id: &str) -> Result<Vec<PatRow>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT substr(token_hash, 1, 12), label, scopes, created_at FROM personal_access_tokens
         WHERE user_id = ?1 AND revoked_at IS NULL ORDER BY created_at DESC",
    )?;
    let mut out = Vec::new();
    for row in stmt.query_map(params![user_id], |r| {
        Ok(PatRow {
            prefix: r.get(0)?,
            label: r.get(1)?,
            scopes: r.get(2)?,
            created_at: r.get(3)?,
        })
    })? {
        out.push(row?);
    }
    Ok(out)
}

/// Revoke a token by hash prefix.
pub fn revoke_pat(conn: &Connection, user_id: &str, prefix: &str) -> Result<bool, DbError> {
    Ok(conn.execute(
        "UPDATE personal_access_tokens SET revoked_at = ?1
         WHERE user_id = ?2 AND token_hash LIKE ?3 || '%' AND revoked_at IS NULL",
        params![now(), user_id, prefix],
    )? > 0)
}

/// Resolve a PAT to (user, scopes).
pub fn user_for_pat(conn: &Connection, token: &str) -> Result<(String, String), DbError> {
    conn.query_row(
        "SELECT user_id, scopes FROM personal_access_tokens WHERE token_hash = ?1 AND revoked_at IS NULL",
        params![auth::token_hash(token)],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()?
    .ok_or(DbError::NotFound)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::open;

    #[test]
    fn user_and_auth_flows() {
        let conn = open(":memory:").unwrap();
        let user = create_user(&conn, "adarsh", "Adarsh", "s3cret", "user").unwrap();
        assert!(create_user(&conn, "Adarsh", "Dup", "x", "user").is_err());
        assert_eq!(user.avatar, None);

        // Optional profile picture round-trips, and avatar is patchable.
        let pic = "data:image/jpeg;base64,AAAA";
        let pictured =
            create_user_with_avatar(&conn, "pico", "Pico", "s3cret", "user", Some(pic)).unwrap();
        assert_eq!(pictured.avatar.as_deref(), Some(pic));
        let renamed = update_profile(&conn, &pictured.id, Some("Pico Jr"), None).unwrap();
        assert_eq!(renamed.display_name, "Pico Jr");
        assert_eq!(renamed.avatar.as_deref(), Some(pic));
        let cleared = update_profile(&conn, &pictured.id, None, Some(None)).unwrap();
        assert_eq!(cleared.avatar, None);

        let token = mint_auth_token(&conn, "key").unwrap();
        // Unapproved tokens cannot be consumed (web auth step pending).
        assert_eq!(
            consume_auth_token(&conn, &token),
            Err(TokenState::Unapproved)
        );
        approve_auth_token(&conn, &token, &user.id).unwrap();
        let (uid, sk) = consume_auth_token(&conn, &token).unwrap();
        assert_eq!(uid, user.id);
        assert_eq!(user_for_session(&conn, &sk).unwrap(), user.id);
        // Single-use: second consume fails.
        assert!(consume_auth_token(&conn, &token).is_err());

        let pat = mint_pat(&conn, &user.id, "lb", "scrobble").unwrap();
        let (puser, scopes) = user_for_pat(&conn, &pat).unwrap();
        assert_eq!(
            (puser.as_str(), scopes.as_str()),
            (user.id.as_str(), "scrobble")
        );

        let pw = create_app_password(&conn, &user.id, "vlc").unwrap();
        assert!(md5_verifier_for(&conn, &user.id, &pw).is_ok());
        assert!(md5_verifier_for(&conn, &user.id, "nope").is_err());
    }
}
