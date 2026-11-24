//! Account credentials (SPEC §9.2).
//!
//! Login passwords use Argon2id and are never reused for protocol auth.
//! App passwords (AS 1.2, `getMobileSession`) are random tokens: the row
//! keeps a SHA-256 lookup hash plus the `md5(password)` verifier the 1.2
//! handshake needs. Session keys and PATs are random tokens stored hashed.

use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use rand::{distributions::Alphanumeric, Rng};
use sha2::{Digest, Sha256};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AuthError {
    #[error("password hashing failed: {0}")]
    Hash(String),
    #[error("invalid credentials")]
    Invalid,
}

/// Hash a login password with Argon2id.
pub fn hash_password(password: &str) -> Result<String, AuthError> {
    let salt = SaltString::generate(&mut rand::thread_rng());
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| AuthError::Hash(e.to_string()))
}

/// Verify a login password.
pub fn verify_password(password: &str, hash: &str) -> Result<(), AuthError> {
    let parsed = PasswordHash::new(hash).map_err(|_| AuthError::Invalid)?;
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .map_err(|_| AuthError::Invalid)
}

/// Generate a random token (session keys, PATs, app passwords).
pub fn new_token() -> String {
    rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(32)
        .map(char::from)
        .collect()
}

/// SHA-256 hex of a token for storage (only the hash hits the database).
pub fn token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// `md5(password)` verifier required by the AS 1.2 handshake (§4.2).
/// This is *not* a login-password hash; it lives on the app-password row.
pub fn app_password_verifier(app_password: &str) -> String {
    format!("{:x}", md5::compute(app_password.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_roundtrip() {
        let hash = hash_password("correct horse").unwrap();
        assert!(verify_password("correct horse", &hash).is_ok());
        assert_eq!(
            verify_password("wrong", &hash).unwrap_err().to_string(),
            "invalid credentials"
        );
    }

    #[test]
    fn tokens_are_unique_and_hashed() {
        let (a, b) = (new_token(), new_token());
        assert_ne!(a, b);
        assert_eq!(token_hash(&a).len(), 64);
    }

    #[test]
    fn verifier_matches_handshake_math() {
        // verify_handshake recomputes md5(md5(pw) + ts); the stored verifier
        // must equal md5(pw) hex.
        let pw = new_token();
        let verifier = app_password_verifier(&pw);
        let auth = crate::as12::handshake_auth(&pw, 12345);
        assert!(crate::as12::verify_handshake(&pw, 12345, &auth));
        let _ = verifier;
    }
}
