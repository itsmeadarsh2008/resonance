//! Last.fm 2.0 request signing (SPEC §4.1, §9.2).
//!
//! `api_sig = md5(sorted(name + value for all params except
//! format/callback/api_sig) + shared_secret)`

use std::collections::BTreeMap;

/// Parameters excluded from signature calculation.
const EXCLUDED_PARAMS: [&str; 3] = ["format", "callback", "api_sig"];

/// Compute `api_sig` for a method call.
///
/// `params` maps parameter name → value. Entries named `format`,
/// `callback` or `api_sig` are ignored per SPEC §4.1.2. Remaining entries
/// are sorted by name (BTreeMap iteration order), concatenated as
/// `name + value`, suffixed with `shared_secret`, and MD5-hashed as
/// lowercase hex.
pub fn api_sig(params: &BTreeMap<String, String>, shared_secret: &str) -> String {
    let mut base = String::new();
    for (name, value) in params {
        if EXCLUDED_PARAMS.contains(&name.as_str()) {
            continue;
        }
        base.push_str(name);
        base.push_str(value);
    }
    base.push_str(shared_secret);
    format!("{:x}", md5::compute(base.as_bytes()))
}

/// Verify a client-supplied signature with a constant-time comparison.
///
/// Short-circuits on length mismatch (length is not secret); the byte
/// comparison itself runs in constant time to avoid leaking the expected
/// value via timing.
pub fn verify_sig(params: &BTreeMap<String, String>, shared_secret: &str, supplied: &str) -> bool {
    let expected = api_sig(params, shared_secret);
    constant_time_eq(expected.as_bytes(), supplied.as_bytes())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> BTreeMap<String, String> {
        BTreeMap::from([
            ("method".to_string(), "track.scrobble".to_string()),
            ("artist".to_string(), "Cher".to_string()),
            ("track".to_string(), "Believe".to_string()),
            ("api_key".to_string(), "key123".to_string()),
        ])
    }

    #[test]
    fn signature_is_deterministic_and_hex() {
        let s1 = api_sig(&params(), "secret");
        let s2 = api_sig(&params(), "secret");
        assert_eq!(s1, s2);
        assert_eq!(s1.len(), 32);
        assert!(s1.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn signature_sorts_params_and_appends_secret() {
        // Reorder the map; BTreeMap sorts anyway, but build the expected
        // digest by hand to pin the construction order.
        let expected = format!(
            "{:x}",
            md5::compute(
                "api_keykey123artistChermethodtrack.scrobbletrackBelievesecret".as_bytes()
            )
        );
        assert_eq!(api_sig(&params(), "secret"), expected);
    }

    #[test]
    fn format_callback_and_api_sig_are_excluded() {
        let mut with_noise = params();
        with_noise.insert("format".to_string(), "json".to_string());
        with_noise.insert("callback".to_string(), "cb".to_string());
        with_noise.insert("api_sig".to_string(), "old".to_string());
        assert_eq!(api_sig(&with_noise, "secret"), api_sig(&params(), "secret"));
    }

    #[test]
    fn verify_roundtrip_and_reject() {
        let p = params();
        let sig = api_sig(&p, "secret");
        assert!(verify_sig(&p, "secret", &sig));
        assert!(!verify_sig(&p, "secret", "0".repeat(32).as_str()));
        assert!(!verify_sig(&p, "wrong", &sig));
    }
}
