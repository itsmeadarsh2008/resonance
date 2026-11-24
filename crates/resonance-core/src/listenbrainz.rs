//! ListenBrainz-compatible submission validation (SPEC §4.3).
//!
//! Listen types: `single`, `import`, `playing_now`. `playing_now` must omit
//! the timestamp and is stored only temporarily; the other two require it.

use thiserror::Error;

/// Listen type from `POST /1/submit-listens`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListenType {
    Single,
    Import,
    PlayingNow,
}

/// Payload validation failures (limits themselves are configurable per
/// instance; counts are validated at the adapter layer).
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ListenBrainzError {
    #[error("playing_now must not include a timestamp")]
    PlayingNowHasTimestamp,
    #[error("single/import listens require listened_at")]
    MissingTimestamp,
    #[error("unknown listen_type")]
    UnknownListenType,
}

impl ListenType {
    /// Parse the `listen_type` field.
    pub fn parse(raw: &str) -> Result<Self, ListenBrainzError> {
        match raw {
            "single" => Ok(Self::Single),
            "import" => Ok(Self::Import),
            "playing_now" => Ok(Self::PlayingNow),
            _ => Err(ListenBrainzError::UnknownListenType),
        }
    }

    /// Validate the timestamp contract for this listen type.
    pub fn check_timestamp(
        &self,
        listened_at: Option<i64>,
    ) -> Result<(), ListenBrainzError> {
        match (self, listened_at) {
            (Self::PlayingNow, Some(_)) => Err(ListenBrainzError::PlayingNowHasTimestamp),
            (Self::Single | Self::Import, None) => Err(ListenBrainzError::MissingTimestamp),
            _ => Ok(()),
        }
    }
}

/// Extract a user token from `Authorization: Token <token>`.
pub fn bearer_token(header: &str) -> Option<&str> {
    header.strip_prefix("Token ").filter(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listen_type_contracts() {
        assert!(ListenType::Single.check_timestamp(Some(1)).is_ok());
        assert!(ListenType::Import.check_timestamp(Some(1)).is_ok());
        assert_eq!(
            ListenType::Single.check_timestamp(None),
            Err(ListenBrainzError::MissingTimestamp)
        );
        assert!(ListenType::PlayingNow.check_timestamp(None).is_ok());
        assert_eq!(
            ListenType::PlayingNow.check_timestamp(Some(1)),
            Err(ListenBrainzError::PlayingNowHasTimestamp)
        );
        assert_eq!(
            ListenType::parse("bogus"),
            Err(ListenBrainzError::UnknownListenType)
        );
    }

    #[test]
    fn token_header_parsing() {
        assert_eq!(bearer_token("Token abc123"), Some("abc123"));
        assert_eq!(bearer_token("Bearer abc123"), None);
        assert_eq!(bearer_token("Token "), None);
    }
}
