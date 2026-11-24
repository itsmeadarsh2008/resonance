//! OAuth2 apps: authorization code + PKCE (SPEC §9.2, §11.7).
//!
//! Third-party apps register (client_id + secret), redirect the user to
//! `/oauth/authorize`, and exchange the code (+ PKCE verifier) for a scoped
//! PAT. Refresh tokens are out of scope for v1; codes are single-use with a
//! 10-minute TTL.

use chrono::Utc;
use resonance_core::auth;
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use crate::DbError;

fn now() -> i64 {
    Utc::now().timestamp()
}

pub struct OAuthClient {
    pub client_id: String,
    pub name: String,
    pub owner_id: String,
    pub redirect_uris: Vec<String>,
}

pub fn register_client(
    conn: &Connection,
    owner_id: &str,
    name: &str,
    redirect_uris: &[String],
) -> Result<(String, String), DbError> {
    let client_id = format!("rc_{}", &auth::new_token()[..16]);
    let secret = auth::new_token();
    conn.execute(
        "INSERT INTO oauth_clients (client_id, secret_hash, name, owner_id, redirect_uris, created_at)
         VALUES (?1,?2,?3,?4,?5,?6)",
        params![
            client_id,
            auth::token_hash(&secret),
            name,
            owner_id,
            serde_json::to_string(redirect_uris).unwrap_or("[]".into()),
            now()
        ],
    )?;
    Ok((client_id, secret))
}

pub fn find_client(conn: &Connection, client_id: &str) -> Result<OAuthClient, DbError> {
    conn.query_row(
        "SELECT client_id, name, owner_id, redirect_uris FROM oauth_clients WHERE client_id = ?1",
        params![client_id],
        |r| {
            let uris: String = r.get(3)?;
            Ok(OAuthClient {
                client_id: r.get(0)?,
                name: r.get(1)?,
                owner_id: r.get(2)?,
                redirect_uris: serde_json::from_str(&uris).unwrap_or_default(),
            })
        },
    )
    .optional()?
    .ok_or(DbError::NotFound)
}

pub fn verify_client_secret(
    conn: &Connection,
    client_id: &str,
    secret: &str,
) -> Result<(), DbError> {
    conn.query_row(
        "SELECT 1 FROM oauth_clients WHERE client_id = ?1 AND secret_hash = ?2",
        params![client_id, auth::token_hash(secret)],
        |_| Ok(()),
    )
    .optional()?
    .ok_or(DbError::NotFound)?;
    Ok(())
}

/// Mint an authorization code bound to user + client + redirect + PKCE challenge.
pub fn mint_code(
    conn: &Connection,
    client_id: &str,
    user_id: &str,
    redirect_uri: &str,
    challenge: Option<&str>,
    scopes: &str,
) -> Result<String, DbError> {
    let code = auth::new_token();
    conn.execute(
        "INSERT INTO oauth_codes (code_hash, client_id, user_id, redirect_uri, challenge, scopes, expires_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7)",
        params![
            auth::token_hash(&code),
            client_id,
            user_id,
            redirect_uri,
            challenge,
            scopes,
            now() + 600
        ],
    )?;
    Ok(code)
}

pub struct CodeGrant {
    pub client_id: String,
    pub user_id: String,
    pub scopes: String,
    pub challenge: Option<String>,
}

/// Consume a code: single-use, expiry-checked, redirect-bound.
pub fn consume_code(
    conn: &Connection,
    code: &str,
    redirect_uri: &str,
) -> Result<CodeGrant, DbError> {
    /// (client_id, user_id, scopes, challenge, expires_at, used_at).
    type CodeRow = (String, String, String, Option<String>, i64, Option<i64>);
    let row: Option<CodeRow> = conn
        .query_row(
            "SELECT client_id, user_id, scopes, challenge, expires_at, used_at FROM oauth_codes WHERE code_hash = ?1",
            params![auth::token_hash(code)],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
        )
        .optional()?;
    let Some((client_id, user_id, scopes, challenge, expires_at, used_at)) = row else {
        return Err(DbError::NotFound);
    };
    if used_at.is_some() || expires_at < now() {
        return Err(DbError::NotFound);
    }
    // Redirect must match the one the code was issued for.
    let authorized_for: String = conn
        .query_row(
            "SELECT redirect_uri FROM oauth_codes WHERE code_hash = ?1",
            params![auth::token_hash(code)],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(DbError::NotFound)?;
    if authorized_for != redirect_uri {
        return Err(DbError::Auth("redirect_uri mismatch".into()));
    }
    conn.execute(
        "UPDATE oauth_codes SET used_at = ?1 WHERE code_hash = ?2",
        params![now(), auth::token_hash(code)],
    )?;
    let _ = Uuid::now_v7();
    Ok(CodeGrant { client_id, user_id, scopes, challenge })
}

/// PKCE S256: verifier → BASE64URL(SHA256(verifier)) == challenge.
pub fn verify_pkce(verifier: &str, challenge: &str) -> bool {
    use base64::Engine;
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(verifier.as_bytes());
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest) == challenge
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{open, users};

    #[test]
    fn code_flow_with_pkce() {
        let conn = open(":memory:").unwrap();
        let uid = users::create_user(&conn, "u", "U", "password1", "user").unwrap().id;
        let (cid, secret) = register_client(
            &conn,
            &uid,
            "app",
            &["https://app.example/cb".to_string()],
        )
        .unwrap();
        verify_client_secret(&conn, &cid, &secret).unwrap();
        assert!(verify_client_secret(&conn, &cid, "wrong").is_err());

        let challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        let code = mint_code(&conn, &cid, &uid, "https://app.example/cb", Some(challenge), "scrobble").unwrap();
        assert!(verify_pkce("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk", challenge));
        assert!(!verify_pkce("wrong", challenge));
        let grant = consume_code(&conn, &code, "https://app.example/cb").unwrap();
        assert_eq!(grant.user_id, uid);
        assert!(consume_code(&conn, &code, "https://app.example/cb").is_err());
        assert!(consume_code(&conn, &code, "https://evil.example/cb").is_err());
    }
}
