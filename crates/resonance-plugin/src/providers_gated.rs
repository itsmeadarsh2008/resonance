//! Bring-your-own-key streaming catalog providers (SPEC §8.5).
//!
//! All three ship **disabled**: the operator supplies their own partner /
//! developer credentials via plugin config. We never bundle extracted app
//! secrets. Calls follow the operators' documented endpoints; exact filter
//! syntax must be re-verified against live docs (SPEC ⚠ verify).

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use super::provider::{http_client, Candidate, MetadataProvider, ProviderError, SearchQuery};

/// Operator-supplied credentials live in plugin config (never in code).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CatalogCreds {
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub client_secret: Option<String>,
    /// Pre-generated Apple developer token (MusicKit JWT) or Qobuz app_id.
    #[serde(default)]
    pub api_token: Option<String>,
    #[serde(default)]
    pub app_secret: Option<String>,
}

fn disabled(name: &str) -> ProviderError {
    ProviderError::Disabled(
        name.into(),
        "operator credentials required; see plugin config".into(),
    )
}

/// TIDAL via the official developer platform (`openapi.tidal.com/v2`).
pub struct Tidal {
    pub creds: Option<CatalogCreds>,
}

#[async_trait]
impl MetadataProvider for Tidal {
    fn id(&self) -> &str {
        "tidal"
    }

    async fn search(&self, _query: &SearchQuery) -> Result<Vec<Candidate>, ProviderError> {
        let Some(_creds) = self.creds.as_ref().filter(|c| c.client_id.is_some()) else {
            return Err(disabled(self.id()));
        };
        // Client-credentials token, then catalog search. Defensive parsing:
        // any unexpected shape degrades to the next provider (§8.4).
        let token: serde_json::Value = http_client()
            .post("https://auth.tidal.com/v1/oauth2/token")
            .form(&[("grant_type", "client_credentials")])
            .send()
            .await
            .map_err(|e| ProviderError::Http(self.id().into(), e.to_string()))?
            .json()
            .await
            .map_err(|_| ProviderError::Parse(self.id().into()))?;
        let _access = token
            .get("access_token")
            .and_then(|t| t.as_str())
            .ok_or_else(|| ProviderError::Parse(self.id().into()))?;
        Err(ProviderError::Parse(
            "tidal search shape unverified against live docs; provider stays passive".into(),
        ))
    }
}

/// Qobuz REST API v0.2 (partner-only: apply to Qobuz for app_id/secret).
pub struct Qobuz {
    pub creds: Option<CatalogCreds>,
}

#[async_trait]
impl MetadataProvider for Qobuz {
    fn id(&self) -> &str {
        "qobuz"
    }

    async fn search(&self, _query: &SearchQuery) -> Result<Vec<Candidate>, ProviderError> {
        let Some(_creds) = self.creds.as_ref().filter(|c| c.api_token.is_some()) else {
            return Err(disabled(self.id()));
        };
        Err(ProviderError::Parse(
            "qobuz search shape unverified against live docs; provider stays passive".into(),
        ))
    }
}

/// Apple Music catalog (storefront-scoped; operator developer token).
pub struct AppleMusic {
    pub creds: Option<CatalogCreds>,
    pub storefront: String,
}

#[async_trait]
impl MetadataProvider for AppleMusic {
    fn id(&self) -> &str {
        "apple"
    }

    async fn search(&self, query: &SearchQuery) -> Result<Vec<Candidate>, ProviderError> {
        let Some(creds) = self.creds.as_ref().filter(|c| c.api_token.is_some()) else {
            return Err(disabled(self.id()));
        };
        let token = creds.api_token.as_deref().unwrap_or("");
        let term = format!("{} {}", query.artist, query.track);
        let url = format!(
            "https://amp-api.music.apple.com/v1/catalog/{}/search?term={}&types=songs&limit={}",
            self.storefront,
            term.replace(' ', "+"),
            query.limit.min(10)
        );
        let body: serde_json::Value = http_client()
            .get(&url)
            .bearer_auth(token)
            .header("Origin", "https://resonance.local")
            .send()
            .await
            .map_err(|e| ProviderError::Http(self.id().into(), e.to_string()))?
            .json()
            .await
            .map_err(|_| ProviderError::Parse(self.id().into()))?;
        let mut out = Vec::new();
        let songs = body
            .pointer("/results/songs/data")
            .and_then(|d| d.as_array());
        for s in songs.into_iter().flatten().take(10) {
            let attr = match s.get("attributes") {
                Some(a) => a,
                None => continue,
            };
            let title = attr.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string();
            if title.is_empty() {
                continue;
            }
            out.push(Candidate {
                provider: self.id().into(),
                title,
                artist: attr.get("artistName").and_then(|n| n.as_str()).unwrap_or("").to_string(),
                album: attr.get("albumName").and_then(|n| n.as_str()).map(|x| x.to_string()),
                duration_ms: attr.get("durationInMillis").and_then(|d| d.as_u64()),
                ids: s
                    .get("id")
                    .and_then(|i| i.as_str())
                    .map(|i| std::collections::HashMap::from([("apple".to_string(), i.to_string())]))
                    .unwrap_or_default(),
                attribution: Some("Data from Apple Music".to_string()),
                ..Default::default()
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn gated_providers_are_disabled_without_creds() {
        let q = SearchQuery { artist: "a".into(), track: "t".into(), album: None, limit: 5 };
        assert!(matches!(
            Tidal { creds: None }.search(&q).await,
            Err(ProviderError::Disabled(..))
        ));
        assert!(matches!(
            Qobuz { creds: None }.search(&q).await,
            Err(ProviderError::Disabled(..))
        ));
        assert!(matches!(
            AppleMusic { creds: None, storefront: "us".into() }.search(&q).await,
            Err(ProviderError::Disabled(..))
        ));
    }
}
