//! Plugin-first platform core (SPEC §7).
//!
//! Tiers: declarative (zero code), WASM, sidecar, native. Every tier speaks
//! the same capability interfaces; the host picks the transport.

pub mod artwork;
pub mod declarative;
pub mod host;
pub mod provider;
pub mod providers_gated;
pub mod providers_musicbrainz;
pub mod providers_public;
pub mod resolver;

pub use artwork::{artwork_for, Artwork, ArtworkResult};
pub use host::{Circuit, Registry};
pub use provider::{Candidate, MetadataProvider, ProviderError, SearchQuery};
pub use resolver::{confidence, merge, resolve, ResolvedEntity, RESOLVE_THRESHOLD};

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Errors loading a manifest.
#[derive(Debug, Error)]
pub enum ManifestError {
    #[error("invalid plugin.toml: {0}")]
    Parse(String),
    #[error("manifest validation failed: {0}")]
    Validation(String),
}

/// Execution tier (SPEC §7.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    Declarative,
    Wasm,
    Sidecar,
    Native,
}

/// Capability a plugin provides (SPEC §7.4 catalogue, M0 subset).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    #[serde(rename = "metadata.provider")]
    MetadataProvider,
    #[serde(rename = "metadata.cover")]
    MetadataCover,
    #[serde(rename = "source.poll")]
    SourcePoll,
    #[serde(rename = "source.push")]
    SourcePush,
    #[serde(rename = "destination")]
    Destination,
    #[serde(rename = "importer")]
    Importer,
    #[serde(rename = "exporter")]
    Exporter,
    #[serde(rename = "recommender")]
    Recommender,
    #[serde(rename = "similarity")]
    Similarity,
    #[serde(rename = "hook")]
    Hook,
    #[serde(rename = "stats.widget")]
    StatsWidget,
    #[serde(rename = "ui.widget")]
    UiWidget,
    #[serde(rename = "api.extension")]
    ApiExtension,
    #[serde(rename = "auth.provider")]
    AuthProvider,
    #[serde(rename = "notifier")]
    Notifier,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProvidedCapability {
    pub capability: Capability,
    #[serde(default)]
    pub entity_types: Vec<String>,
    #[serde(default)]
    pub identifiers: Vec<String>,
    #[serde(default)]
    pub languages: Vec<String>,
    #[serde(default)]
    pub slot: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginMeta {
    pub id: String,
    pub name: String,
    pub version: String,
    pub api_version: String,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub tier: Option<Tier>,
    #[serde(default)]
    pub entry: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Permissions {
    #[serde(default)]
    pub network: Vec<String>,
    #[serde(default)]
    pub kv: bool,
    #[serde(default)]
    pub secrets: Vec<String>,
    #[serde(default)]
    pub user_data: Vec<String>,
    #[serde(default)]
    pub events: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Limits {
    #[serde(default = "default_rps")]
    pub rps: u32,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
    #[serde(default = "default_memory")]
    pub memory_mb: u64,
    #[serde(default = "default_concurrency")]
    pub concurrency: u32,
}

fn default_rps() -> u32 {
    5
}
fn default_timeout() -> u64 {
    3000
}
fn default_memory() -> u64 {
    64
}
fn default_concurrency() -> u32 {
    8
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CachePolicy {
    #[serde(default = "default_ttl")]
    pub ttl_seconds: u64,
    #[serde(default)]
    pub store_metadata: bool,
    #[serde(default)]
    pub attribution: Option<String>,
}

fn default_ttl() -> u64 {
    86400
}

/// Parsed `plugin.toml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub plugin: PluginMeta,
    #[serde(default)]
    pub provides: Vec<ProvidedCapability>,
    #[serde(default)]
    pub permissions: Permissions,
    #[serde(default)]
    pub limits: Option<Limits>,
    #[serde(default)]
    pub cache_policy: Option<CachePolicy>,
}

impl Manifest {
    /// Parse and validate a `plugin.toml` document.
    pub fn parse(toml_text: &str) -> Result<Self, ManifestError> {
        let manifest: Self =
            toml::from_str(toml_text).map_err(|e| ManifestError::Parse(e.to_string()))?;
        manifest.validate()?;
        Ok(manifest)
    }

    fn validate(&self) -> Result<(), ManifestError> {
        if self.plugin.id.trim().is_empty() {
            return Err(ManifestError::Validation("plugin.id is required".into()));
        }
        if self.plugin.name.trim().is_empty() {
            return Err(ManifestError::Validation("plugin.name is required".into()));
        }
        if self.provides.is_empty() {
            return Err(ManifestError::Validation(
                "at least one [[provides]] capability is required".into(),
            ));
        }
        Ok(())
    }

    /// Is `host` on the network egress allow-list (exact match, SPEC §15)?
    pub fn allows_host(&self, host: &str) -> bool {
        self.permissions
            .network
            .iter()
            .any(|h| h.eq_ignore_ascii_case(host))
    }

    /// Does the plugin request a user-data scope requiring consent (§7.6)?
    pub fn requests_user_data(&self, scope: &str) -> bool {
        self.permissions.user_data.iter().any(|s| s == scope)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = r#"
[plugin]
id = "dev.resonance.metadata.tidal"
name = "TIDAL Metadata"
version = "1.2.0"
api_version = "1"
license = "Apache-2.0"
tier = "wasm"
entry = "tidal.wasm"

[[provides]]
capability = "metadata.provider"
entity_types = ["artist", "release", "recording"]
identifiers = ["isrc", "upc", "tidal"]

[permissions]
network = ["openapi.tidal.com", "auth.tidal.com"]
kv = true
secrets = ["client_id", "client_secret"]

[limits]
rps = 5
timeout_ms = 3000
memory_mb = 64
concurrency = 8

[cache_policy]
ttl_seconds = 86400
store_metadata = false
attribution = "Data from TIDAL"
"#;

    #[test]
    fn parses_spec_example_manifest() {
        let m = Manifest::parse(EXAMPLE).unwrap();
        assert_eq!(m.plugin.id, "dev.resonance.metadata.tidal");
        assert_eq!(m.plugin.tier, Some(Tier::Wasm));
        assert_eq!(m.provides.len(), 1);
        assert_eq!(
            m.provides[0].capability,
            Capability::MetadataProvider
        );
        assert!(m.allows_host("openapi.tidal.com"));
        assert!(!m.allows_host("evil.example.com"));
        assert!(!m.cache_policy.as_ref().unwrap().store_metadata);
    }

    #[test]
    fn rejects_manifest_without_capabilities() {
        let bad = "[plugin]\nid = \"x\"\nname = \"X\"\nversion = \"0.1.0\"\napi_version = \"1\"\n";
        assert!(matches!(
            Manifest::parse(bad),
            Err(ManifestError::Validation(_))
        ));
    }
}
