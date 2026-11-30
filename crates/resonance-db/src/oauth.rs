//! OAuth2 apps: authorization code + PKCE (SPEC §9.2, §11.7).
//!
//! Third-party apps register (client_id + secret), redirect the user to
//! `/oauth/authorize`, and exchange the code (+ PKCE verifier) for a scoped
//! PAT. Refresh tokens are out of scope for v1; codes are single-use with a
//! 10-minute TTL. Consumption is an atomic conditional update: exactly one
//! concurrent caller wins.

use chrono::Utc;
use resonance_core::auth;
use uuid::Uuid;

use crate::{db::Db, DbError};

fn now() -> i64 {
    Utc::now().timestamp()
}

pub struct OAuthClient {
    pub client_id: String,
    pub name: String,
    pub owner_id: String,
    pub redirect_uris: Vec<String>,
}

pub async fn register_client(
    db: &Db,
    owner_id: &str,
    name: &str,
    redirect_uris: &[String],
) -> Result<(String, String), DbError> {
    let client_id = format!("rc_{}", &auth::new_token()[..16]);
    let secret = auth::new_token();
    sqlx::query(
        "INSERT INTO oauth_clients (client_id, secret_hash, name, owner_id, redirect_uris, created_at)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(&client_id)
    .bind(auth::token_hash(&secret))
    .bind(name)
    .bind(owner_id)
    .bind(serde_json::to_string(redirect_uris).unwrap_or("[]".into()))
    .bind(now())
    .execute(db.pool())
    .await?;
    Ok((client_id, secret))
}

pub async fn find_client(db: &Db, client_id: &str) -> Result<OAuthClient, DbError> {
    let row: Option<(String, String, String, String)> = sqlx::query_as(
        "SELECT client_id, name, owner_id, redirect_uris FROM oauth_clients WHERE client_id = $1",
    )
    .bind(client_id)
    .fetch_optional(db.pool())
    .await?;
    let (client_id, name, owner_id, uris) = row.ok_or(DbError::NotFound)?;
    Ok(OAuthClient {
        client_id,
        name,
        owner_id,
        redirect_uris: serde_json::from_str(&uris).unwrap_or_default(),
    })
}

pub async fn verify_client_secret(db: &Db, client_id: &str, secret: &str) -> Result<(), DbError> {
    let found: Option<i64> =
        sqlx::query_scalar("SELECT 1 FROM oauth_clients WHERE client_id = $1 AND secret_hash = $2")
            .bind(client_id)
            .bind(auth::token_hash(secret))
            .fetch_optional(db.pool())
            .await?;
    found.ok_or(DbError::NotFound)?;
    Ok(())
}

/// Mint an authorization code bound to user + client + redirect + PKCE challenge.
pub async fn mint_code(
    db: &Db,
    client_id: &str,
    user_id: &str,
    redirect_uri: &str,
    challenge: Option<&str>,
    scopes: &str,
) -> Result<String, DbError> {
    let code = auth::new_token();
    sqlx::query(
        "INSERT INTO oauth_codes (code_hash, client_id, user_id, redirect_uri, challenge, scopes, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(auth::token_hash(&code))
    .bind(client_id)
    .bind(user_id)
    .bind(redirect_uri)
    .bind(challenge)
    .bind(scopes)
    .bind(now() + 600)
    .execute(db.pool())
    .await?;
    Ok(code)
}

pub struct CodeGrant {
    pub client_id: String,
    pub user_id: String,
    pub scopes: String,
    pub challenge: Option<String>,
}

/// Consume a code: the update is conditional and atomic (single-use,
/// expiry-checked, redirect-bound); exactly one concurrent caller wins.
/// A mismatched redirect never burns the code.
pub async fn consume_code(db: &Db, code: &str, redirect_uri: &str) -> Result<CodeGrant, DbError> {
    let hash = auth::token_hash(code);
    /// (client_id, user_id, scopes, challenge, expires_at, used_at, redirect_uri).
    type CodeRow = (
        String,
        String,
        String,
        Option<String>,
        i64,
        Option<i64>,
        String,
    );
    let row: Option<CodeRow> = sqlx::query_as(
        "SELECT client_id, user_id, scopes, challenge, expires_at, used_at, redirect_uri
         FROM oauth_codes WHERE code_hash = $1",
    )
    .bind(&hash)
    .fetch_optional(db.pool())
    .await?;
    let Some((_, _, _, _, expires_at, used_at, authorized_for)) = row else {
        return Err(DbError::NotFound);
    };
    if used_at.is_some() || expires_at < now() {
        return Err(DbError::NotFound);
    }
    if authorized_for != redirect_uri {
        return Err(DbError::Auth("redirect_uri mismatch".into()));
    }
    let now_ts = now();
    let granted: Option<(String, String, String, Option<String>)> = sqlx::query_as(
        "UPDATE oauth_codes SET used_at = $1
         WHERE code_hash = $2 AND used_at IS NULL AND expires_at >= $1 AND redirect_uri = $3
         RETURNING client_id, user_id, scopes, challenge",
    )
    .bind(now_ts)
    .bind(&hash)
    .bind(redirect_uri)
    .fetch_optional(db.pool())
    .await?;
    let Some((client_id, user_id, scopes, challenge)) = granted else {
        return Err(DbError::NotFound);
    };
    let _ = Uuid::now_v7();
    Ok(CodeGrant {
        client_id,
        user_id,
        scopes,
        challenge,
    })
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
    use crate::{db::Db, schema, users};

    async fn test_db() -> Db {
        let db = Db::connect("sqlite::memory:").await.unwrap();
        schema::setup_sqlite(&db).await.unwrap();
        db
    }

    #[tokio::test]
    async fn code_flow_with_pkce() {
        let db = test_db().await;
        let uid = users::create_user(&db, "u", "U", "password1", "user")
            .await
            .unwrap()
            .id;
        let (cid, secret) =
            register_client(&db, &uid, "app", &["https://app.example/cb".to_string()])
                .await
                .unwrap();
        verify_client_secret(&db, &cid, &secret).await.unwrap();
        assert!(verify_client_secret(&db, &cid, "wrong").await.is_err());

        let challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        let code = mint_code(
            &db,
            &cid,
            &uid,
            "https://app.example/cb",
            Some(challenge),
            "scrobble",
        )
        .await
        .unwrap();
        assert!(verify_pkce(
            "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk",
            challenge
        ));
        assert!(!verify_pkce("wrong", challenge));
        let grant = consume_code(&db, &code, "https://app.example/cb")
            .await
            .unwrap();
        assert_eq!(grant.user_id, uid);
        assert!(consume_code(&db, &code, "https://app.example/cb")
            .await
            .is_err());
        assert!(consume_code(&db, &code, "https://evil.example/cb")
            .await
            .is_err());
    }
}
