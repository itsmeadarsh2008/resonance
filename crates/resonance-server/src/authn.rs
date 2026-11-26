//! Request authentication for the 2.0 adapter (SPEC §4.1.3, §9.2).
//!
//! Key resolution order: registered `api_clients` row → community
//! client-key registry → relaxed-signature mode (opt-in, sk still required).

use std::collections::{BTreeMap, HashMap};

use resonance_core::{error::LastFmError, signature};
use resonance_db::users;
use rusqlite::{params, Connection};

use crate::errors::ApiError;

/// Authenticated 2.0 caller.
pub struct Caller {
    pub user_id: String,
    pub api_key: String,
}

/// Look up the secret for an api_key: DB row first, then registry.
pub fn key_secret(
    conn: &Connection,
    api_key: &str,
    registry: &HashMap<String, String>,
) -> Option<String> {
    let row: Option<(String, Option<i64>)> = conn
        .query_row(
            "SELECT secret, disabled_at FROM api_clients WHERE api_key = ?1",
            params![api_key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();
    match row {
        Some((secret, None)) => Some(secret),
        _ => registry.get(api_key).cloned(),
    }
}

/// Authenticate a 2.0 method call. `needs_session` is false for the three
/// `auth.*` methods; every write/read otherwise requires `sk`.
pub fn authenticate(
    conn: &Connection,
    params: &BTreeMap<String, String>,
    relaxed: bool,
    registry: &HashMap<String, String>,
    needs_session: bool,
) -> Result<Caller, ApiError> {
    let api_key = params
        .get("api_key")
        .ok_or_else(|| ApiError::LastFm(LastFmError::invalid_api_key("Missing api_key")))?;
    match key_secret(conn, api_key, registry) {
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
    let user_id = users::user_for_session(conn, sk)
        .map_err(|_| ApiError::LastFm(LastFmError::invalid_session_key("Invalid session key")))?;
    Ok(Caller {
        user_id,
        api_key: api_key.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use resonance_db::open;

    fn test_key() -> (Connection, HashMap<String, String>) {
        let conn = open(":memory:").unwrap();
        conn.execute(
            "INSERT INTO api_clients (api_key, secret, name) VALUES ('k','s','t')",
            [],
        )
        .unwrap();
        (conn, HashMap::new())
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

    #[test]
    fn db_key_verified_and_bad_sig_rejected() {
        let (conn, reg) = test_key();
        let good = signed("auth.getToken", &[], "s");
        assert!(authenticate(&conn, &good, false, &reg, false).is_ok());
        let bad = signed("auth.getToken", &[], "wrong");
        assert!(matches!(
            authenticate(&conn, &bad, false, &reg, false),
            Err(ApiError::LastFm(_))
        ));
    }

    #[test]
    fn registry_key_works_and_unknown_key_needs_relaxed() {
        let conn = open(":memory:").unwrap();
        let reg = HashMap::from([("pub".to_string(), "sec".to_string())]);
        let mut p = BTreeMap::from([
            ("method".to_string(), "m".to_string()),
            ("api_key".to_string(), "pub".to_string()),
        ]);
        let sig = signature::api_sig(&p, "sec");
        p.insert("api_sig".to_string(), sig);
        assert!(authenticate(&conn, &p, false, &reg, false).is_ok());

        let unknown = BTreeMap::from([
            ("method".to_string(), "m".to_string()),
            ("api_key".to_string(), "nope".to_string()),
        ]);
        assert!(authenticate(&conn, &unknown, false, &reg, false).is_err());
        assert!(authenticate(&conn, &unknown, true, &reg, false).is_ok());
    }
}
