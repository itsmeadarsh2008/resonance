//! Last.fm 2.0 error codes (SPEC §4.1.2).
//!
//! Numeric codes are part of the wire contract: real clients switch on them.
//! Items marked ⚠ verify in the SPEC were re-checked against the documented
//! method table; unknown upstream codes are still rejected with `1`-style
//! generic failures at the adapter layer, never invented here.

use std::fmt;

/// A Last.fm 2.0 API error: numeric code + human message.
///
/// Serialized by the adapter as
/// `<lfm status="failed"><error code="N">msg</error></lfm>`
/// or the JSON mirror of that shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastFmError {
    /// Numeric error code from the upstream table.
    pub code: u16,
    /// Human-readable message.
    pub message: String,
}

impl LastFmError {
    /// Build an error from a known code and message.
    pub fn new(code: u16, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn invalid_service(msg: impl Into<String>) -> Self {
        Self::new(2, msg)
    }
    pub fn invalid_method(msg: impl Into<String>) -> Self {
        Self::new(3, msg)
    }
    pub fn authentication_failed(msg: impl Into<String>) -> Self {
        Self::new(4, msg)
    }
    pub fn invalid_format(msg: impl Into<String>) -> Self {
        Self::new(5, msg)
    }
    pub fn invalid_parameters(msg: impl Into<String>) -> Self {
        Self::new(6, msg)
    }
    pub fn invalid_resource(msg: impl Into<String>) -> Self {
        Self::new(7, msg)
    }
    pub fn operation_failed(msg: impl Into<String>) -> Self {
        Self::new(8, msg)
    }
    pub fn invalid_session_key(msg: impl Into<String>) -> Self {
        Self::new(9, msg)
    }
    pub fn invalid_api_key(msg: impl Into<String>) -> Self {
        Self::new(10, msg)
    }
    pub fn service_offline(msg: impl Into<String>) -> Self {
        Self::new(11, msg)
    }
    pub fn invalid_signature(msg: impl Into<String>) -> Self {
        Self::new(13, msg)
    }
    pub fn unauthorized_token(msg: impl Into<String>) -> Self {
        Self::new(14, msg)
    }
    pub fn token_expired(msg: impl Into<String>) -> Self {
        Self::new(15, msg)
    }
    pub fn temporary_error(msg: impl Into<String>) -> Self {
        Self::new(16, msg)
    }
    pub fn suspended_api_key(msg: impl Into<String>) -> Self {
        Self::new(26, msg)
    }
    pub fn rate_limit_exceeded(msg: impl Into<String>) -> Self {
        Self::new(29, msg)
    }
}

impl fmt::Display for LastFmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "error {}: {}", self.code, self.message)
    }
}

impl std::error::Error for LastFmError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_codes_match_spec_table() {
        assert_eq!(LastFmError::invalid_api_key("x").code, 10);
        assert_eq!(LastFmError::invalid_signature("x").code, 13);
        assert_eq!(LastFmError::rate_limit_exceeded("x").code, 29);
        assert_eq!(LastFmError::authentication_failed("x").code, 4);
        assert_eq!(LastFmError::temporary_error("x").code, 16);
    }
}
