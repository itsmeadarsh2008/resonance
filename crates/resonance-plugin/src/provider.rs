//! Metadata provider capability (SPEC §7.4, §8).
//!
//! Providers return candidates; the resolver scores and merges them.
//! Streaming-catalog providers ship disabled until the operator supplies
//! their own credentials (§8.5).

use std::collections::HashMap;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// What the resolver is looking for.
#[derive(Debug, Clone)]
pub struct SearchQuery {
    pub artist: String,
    pub track: String,
    pub album: Option<String>,
    pub limit: u8,
}

/// One provider's guess at an entity.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Candidate {
    pub provider: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub release_year: Option<i32>,
    #[serde(default)]
    pub ids: HashMap<String, String>,
    #[serde(default)]
    pub genres: Vec<String>,
    pub cover_url: Option<String>,
    /// Set by the resolver, not the provider.
    #[serde(default)]
    pub confidence: f64,
    pub attribution: Option<String>,
}

#[derive(Debug, Error)]
pub enum ProviderError {
    #[error("provider {0}: http error: {1}")]
    Http(String, String),
    #[error("provider {0} is disabled: {1}")]
    Disabled(String, String),
    #[error("provider {0}: could not parse response")]
    Parse(String),
    #[error("provider {0}: rate limited")]
    RateLimited(String),
}

pub fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .user_agent("resonance/0.1.0 (+https://github.com/itsmeadarsh2008/resonance)")
        .build()
        .expect("http client")
}

#[async_trait]
pub trait MetadataProvider: Send + Sync {
    fn id(&self) -> &str;
    async fn search(&self, query: &SearchQuery) -> Result<Vec<Candidate>, ProviderError>;
    async fn lookup_isrc(&self, _isrc: &str) -> Result<Vec<Candidate>, ProviderError> {
        Ok(vec![])
    }
}

/// Truncate a response body for ToS-friendly bounded reads.
pub fn bounded(bytes: bytes::Bytes) -> Result<serde_json::Value, ProviderError> {
    const MAX: usize = 256 * 1024;
    if bytes.len() > MAX {
        return Err(ProviderError::Parse("response too large".into()));
    }
    serde_json::from_slice(&bytes).map_err(|_| ProviderError::Parse("bad json".into()))
}
