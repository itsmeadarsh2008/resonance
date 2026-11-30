//! Request authentication for the 2.0 adapter (SPEC §4.1.3, §9.2).
//!
//! Key resolution order: registered `api_clients` row → community
//! client-key registry → relaxed-signature mode (opt-in, sk still required).

use std::collections::{BTreeMap, HashMap};

use resonance_core::{error::LastFmError, signature};
use resonance_db::{db::Db, users};

use crate::errors::ApiError;

/// Authenticated 2.0 caller.
pub struct Caller {
    pub user_id: String,
    pub api_key: String,
}

/// Look up the secret for an api_key: DB row first, then registry.
pub async fn key_secret(
    db: &Db,
    api_key: &str,
    registry: &HashMap<String, String>,
) -> Option<String> {
    let row: Option<(String, Option<i64>)> =
        sqlx::query_as("SELECT secret, disabled_at FROM api_clients WHERE api_key = $1")
            .bind(api_key)
            .fetch_optional(db.pool())
            .await
            .ok()?;
    match row {
        Some((secret, None)) => Some(secret),
        _ => registry.get(api_key).cloned(),
    }
}

/// Authenticate a 2.0 method call. `needs_session` is false for the three
/// `auth.*` methods; every write/read otherwise requires `sk`.
pub async fn authenticate(
    db: &Db,
    params: &BTreeMap<String, String>,
    relaxed: bool,
    registry: &HashMap<String, String>,
    needs_session: bool,
) -> Result<Caller, ApiError> {
    let api_key = params
        .get("api_key")
        .ok_or_else(|| ApiError::LastFm(LastFmError::invalid_api_key("Missing api_key")))?;
    match key_secret(db, api_key, registry).await {
        Some(secret) => {
            let supplied = params.get("api_sig").map(|s| s.as_str()).unwrap_or("");
            if !signature::verify_sig(params, &secret, supplied) {
                return Err(ApiError::LastFm(LastFmError::invalid_signature(
                    "Invalid signature",
                )));
            }
        }
        None if relaxed => {}
        None => {
            return Err(ApiError::LastFm(LastFmError::invalid_api_key(
                "Invalid API key",
            )))
        }
    }
    if !needs_session {
        return Ok(Caller {
            user_id: String::new(),
            api_key: api_key.clone(),
        });
    }
    let sk = params
        .get("sk")
        .ok_or_else(|| ApiError::LastFm(LastFmError::invalid_session_key("Missing sk")))?;
    let user_id = users::user_for_session(db, sk)
        .await
        .map_err(|_| ApiError::LastFm(LastFmError::invalid_session_key("Invalid session key")))?;
    Ok(Caller {
        user_id,
        api_key: api_key.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use resonance_db::{db::Db, schema};

    async fn test_key() -> (Db, HashMap<String, String>) {
        let db = Db::connect("sqlite::memory:").await.unwrap();
        schema::setup_sqlite(&db).await.unwrap();
        sqlx::query("INSERT INTO api_clients (api_key, secret, name) VALUES ('k','s','t')")
            .execute(db.pool())
            .await
            .unwrap();
        (db, HashMap::new())
    }

    fn signed(method: &str, extra: &[(&str, &str)], secret: &str) -> BTreeMap<String, String> {
        let mut p = BTreeMap::from([
            ("method".to_string(), method.to_string()),
            ("api_key".to_string(), "k".to_string()),
        ]);
        for (k, v) in extra {
            p.insert(k.to_string(), v.to_string());
        }
        let sig = signature::api_sig(&p, secret);
        p.insert("api_sig".to_string(), sig);
        p
    }

    #[tokio::test]
    async fn db_key_verified_and_bad_sig_rejected() {
        let (db, reg) = test_key().await;
        let good = signed("auth.getToken", &[], "s");
        assert!(authenticate(&db, &good, false, &reg, false).await.is_ok());
        let bad = signed("auth.getToken", &[], "wrong");
        assert!(matches!(
            authenticate(&db, &bad, false, &reg, false).await,
            Err(ApiError::LastFm(_))
        ));
    }

    #[tokio::test]
    async fn registry_key_works_and_unknown_key_needs_relaxed() {
        let db = Db::connect("sqlite::memory:").await.unwrap();
        schema::setup_sqlite(&db).await.unwrap();
        let reg = HashMap::from([("pub".to_string(), "sec".to_string())]);
        let mut p = BTreeMap::from([
            ("method".to_string(), "m".to_string()),
            ("api_key".to_string(), "pub".to_string()),
        ]);
        let sig = signature::api_sig(&p, "sec");
        p.insert("api_sig".to_string(), sig);
        assert!(authenticate(&db, &p, false, &reg, false).await.is_ok());

        let unknown = BTreeMap::from([
            ("method".to_string(), "m".to_string()),
            ("api_key".to_string(), "nope".to_string()),
        ]);
        assert!(authenticate(&db, &unknown, false, &reg, false)
            .await
            .is_err());
        assert!(authenticate(&db, &unknown, true, &reg, false).await.is_ok());
    }
}
