//! Audioscrobbler 1.2 handshake (SPEC §4.2).
//!
//! `auth = md5(md5(password) + timestamp)`. The "password" here is the
//! user's app password (§9.2): the server never stores `md5(password)`,
//! it stores an encrypted app-password verifier and recomputes the same
//! function for comparison.

/// Compute the AS 1.2 handshake token for an app password and timestamp.
///
/// Both hashes are lowercase hex; the outer hash covers `inner_hex + ts`.
pub fn handshake_auth(app_password: &str, timestamp_secs: i64) -> String {
    let inner = format!("{:x}", md5::compute(app_password.as_bytes()));
    let outer = format!("{}{}", inner, timestamp_secs);
    format!("{:x}", md5::compute(outer.as_bytes()))
}

/// Verify a client-supplied `auth` value against the stored app password.
pub fn verify_handshake(app_password: &str, timestamp_secs: i64, supplied: &str) -> bool {
    constant_time_eq(
        handshake_auth(app_password, timestamp_secs).as_bytes(),
        supplied.as_bytes(),
    )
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

/// Plain-text protocol responses, `\n` terminated (§4.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandshakeResponse {
    Ok {
        session: String,
        np_url: String,
        submit_url: String,
    },
    BadAuth,
    BadTime,
    Banned,
    BadSession,
    Failed(String),
}

impl HandshakeResponse {
    /// Render the wire format.
    pub fn render(&self) -> String {
        match self {
            Self::Ok {
                session,
                np_url,
                submit_url,
            } => format!("OK\n{session}\n{np_url}\n{submit_url}\n"),
            Self::BadAuth => "BADAUTH\n".to_string(),
            Self::BadTime => "BADTIME\n".to_string(),
            Self::Banned => "BANNED\n".to_string(),
            Self::BadSession => "BADSESSION\n".to_string(),
            Self::Failed(reason) => format!("FAILED {reason}\n"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handshake_vector() {
        // inner = md5("secret"), outer = md5(inner + "12345").
        let inner = format!("{:x}", md5::compute(b"secret"));
        let expected = format!("{:x}", md5::compute(format!("{inner}12345").as_bytes()));
        assert_eq!(handshake_auth("secret", 12345), expected);
        assert!(verify_handshake("secret", 12345, &expected));
        assert!(!verify_handshake("secret", 12345, "0".repeat(32).as_str()));
    }

    #[test]
    fn response_shapes_have_trailing_newlines() {
        let ok = HandshakeResponse::Ok {
            session: "s".to_string(),
            np_url: "np".to_string(),
            submit_url: "sub".to_string(),
        };
        assert_eq!(ok.render(), "OK\ns\nnp\nsub\n");
        assert_eq!(HandshakeResponse::BadAuth.render(), "BADAUTH\n");
        assert!(HandshakeResponse::Failed("boom".to_string())
            .render()
            .starts_with("FAILED "));
    }
}
