//! Declarative providers: zero-code REST mappers (SPEC §7.9).
//!
//! A YAML manifest describes request templates (`{{var}}` substitution)
//! and response field maps (dot paths, `[*]` fan-out, `multiply`).
//! Safe by construction: only the declared host is ever fetched.

use std::collections::HashMap;

use async_trait::async_trait;
use serde::Deserialize;

use super::provider::{
    bounded, http_client, Candidate, MetadataProvider, ProviderError, SearchQuery,
};

#[derive(Debug, Clone, Deserialize)]
pub struct DeclarativeManifest {
    /// Optional when the host assigns the registry id (custom providers).
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub attribution: Option<String>,
    #[serde(default)]
    pub permissions: DeclarativePermissions,
    pub endpoints: HashMap<String, DeclarativeEndpoint>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DeclarativePermissions {
    #[serde(default)]
    pub network: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeclarativeEndpoint {
    pub request: DeclarativeRequest,
    pub map: DeclarativeMap,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeclarativeRequest {
    pub method: String,
    pub url: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeclarativeMap {
    pub items: String,
    pub fields: HashMap<String, FieldSpec>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum FieldSpec {
    Path(String),
    Detailed {
        path: String,
        #[serde(default)]
        multiply: Option<f64>,
        #[serde(default)]
        scheme: Option<String>,
    },
}

/// Render `{{var}}` placeholders from query variables.
pub fn render_template(template: &str, vars: &HashMap<String, String>) -> String {
    let mut out = template.to_string();
    for (k, v) in vars {
        out = out.replace(&format!("{{{{{k}}}}}"), v);
    }
    out
}

/// Evaluate a dot path (`$.a.b`) against a value.
pub fn eval_path(value: &serde_json::Value, path: &str) -> Option<serde_json::Value> {
    let path = path.strip_prefix("$.")?;
    let mut current = value;
    for seg in path.split('.') {
        current = current.get(seg)?;
    }
    Some(current.clone())
}

/// Evaluate an items path (`$.data[*]` or `$.data`).
pub fn eval_items(value: &serde_json::Value, path: &str) -> Vec<serde_json::Value> {
    if let Some(list) = path.strip_suffix("[*]") {
        return eval_path(value, list)
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
    }
    eval_path(value, path).map(|v| vec![v]).unwrap_or_default()
}

pub struct DeclarativeProvider {
    pub id: String,
    pub allowed_hosts: Vec<String>,
    pub endpoints: HashMap<String, DeclarativeEndpoint>,
    pub attribution: Option<String>,
    /// Minimum interval between calls (limits.rps enforcement).
    pub min_interval_ms: u64,
    last_call: std::sync::Mutex<Option<std::time::Instant>>,
}

impl DeclarativeProvider {
    pub fn from_manifest(text: &str) -> Result<Self, String> {
        let m: DeclarativeManifest =
            serde_yaml::from_str(text).map_err(|e| format!("bad declarative manifest: {e}"))?;
        let endpoint = m
            .endpoints
            .get("search_recording")
            .ok_or("missing search_recording")?;
        let _ = endpoint;
        Ok(Self {
            id: m.id,
            allowed_hosts: m.permissions.network,
            endpoints: m.endpoints,
            attribution: m.attribution,
            min_interval_ms: 100,
            last_call: std::sync::Mutex::new(None),
        })
    }

    fn throttle(&self) {
        if let Ok(mut last) = self.last_call.lock() {
            if let Some(t) = *last {
                let wait =
                    std::time::Duration::from_millis(self.min_interval_ms).checked_sub(t.elapsed());
                if let Some(w) = wait {
                    std::thread::sleep(w);
                }
            }
            *last = Some(std::time::Instant::now());
        }
    }
}

#[async_trait]
impl MetadataProvider for DeclarativeProvider {
    fn id(&self) -> &str {
        &self.id
    }

    async fn search(&self, query: &SearchQuery) -> Result<Vec<Candidate>, ProviderError> {
        let ep = self
            .endpoints
            .get("search_recording")
            .ok_or_else(|| ProviderError::Parse(self.id.clone()))?;
        if ep.request.method.to_uppercase() != "GET" {
            return Err(ProviderError::Parse(self.id.clone()));
        }
        let vars: HashMap<String, String> = HashMap::from([
            ("artist".to_string(), query.artist.clone()),
            ("track".to_string(), query.track.clone()),
            ("limit".to_string(), query.limit.to_string()),
        ]);
        let url = render_template(&ep.request.url, &vars);
        // SSRF-safe: only the declared host is ever fetched (§15).
        let host = url
            .split("://")
            .nth(1)
            .and_then(|rest| rest.split('/').next())
            .unwrap_or("");
        let host_root = host.split(':').next().unwrap_or(host);
        if !self.allowed_hosts.iter().any(|h| h == host_root) {
            return Err(ProviderError::Disabled(
                self.id.clone(),
                format!("host {host_root} not allow-listed"),
            ));
        }
        self.throttle();
        let body = http_client()
            .get(&url)
            .send()
            .await
            .map_err(|e| ProviderError::Http(self.id.clone(), e.to_string()))?
            .bytes()
            .await
            .map_err(|e| ProviderError::Http(self.id.clone(), e.to_string()))?;
        let value = bounded(body).map_err(|_| ProviderError::Parse(self.id.clone()))?;
        let mut out = Vec::new();
        for item in eval_items(&value, &ep.map.items).into_iter().take(10) {
            let mut title = String::new();
            let mut artist = String::new();
            let mut album: Option<String> = None;
            let mut duration_ms: Option<u64> = None;
            let mut cover_url: Option<String> = None;
            let mut ids: HashMap<String, String> = HashMap::new();
            for (name, spec) in &ep.map.fields {
                let (path, multiply, scheme) = match spec {
                    FieldSpec::Path(p) => (p.as_str(), None, None),
                    FieldSpec::Detailed {
                        path,
                        multiply,
                        scheme,
                    } => (path.as_str(), *multiply, scheme.clone()),
                };
                let Some(v) = eval_path(&item, path) else {
                    continue;
                };
                let s = match &v {
                    serde_json::Value::String(s) => s.clone(),
                    serde_json::Value::Number(n) => n.to_string(),
                    _ => continue,
                };
                match name.as_str() {
                    "title" => title = s,
                    "artist" => artist = s,
                    "album" => album = Some(s),
                    "cover_url" => cover_url = Some(s),
                    "duration_ms" => {
                        duration_ms = s
                            .parse::<f64>()
                            .ok()
                            .map(|n| (n * multiply.unwrap_or(1.0)) as u64);
                    }
                    "isrc" => {
                        ids.insert("isrc".to_string(), s);
                    }
                    "external_id" => {
                        if let Some(scheme) = scheme {
                            ids.insert(scheme, s);
                        }
                    }
                    _ => {}
                }
            }
            if title.is_empty() {
                continue;
            }
            out.push(Candidate {
                provider: self.id.clone(),
                title,
                artist,
                album,
                duration_ms,
                ids,
                cover_url,
                attribution: self.attribution.clone(),
                ..Default::default()
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#"
id: community.metadata.deezer
permissions: { network: [api.deezer.com] }
endpoints:
  search_recording:
    request: { method: GET, url: "https://api.deezer.com/search?q=artist:%22{{artist}}%22&limit={{limit}}" }
    map:
      items: "$.data[*]"
      fields:
        title: "$.title"
        artist: "$.artist.name"
        album: "$.album.title"
        duration_ms: { path: "$.duration", multiply: 1000 }
        isrc: "$.isrc"
        cover_url: "$.album.cover_xl"
"#;

    #[test]
    fn manifest_maps_deezer_shape() {
        let p = DeclarativeProvider::from_manifest(MANIFEST).unwrap();
        assert_eq!(p.allowed_hosts, vec!["api.deezer.com"]);
        let vars = HashMap::from([
            ("artist".to_string(), "Slowdive".to_string()),
            ("limit".to_string(), "5".to_string()),
        ]);
        let url = render_template(&p.endpoints["search_recording"].request.url, &vars);
        assert!(url.contains("Slowdive"), "{url}");
    }

    #[test]
    fn path_eval_handles_nesting_and_fanout() {
        let v: serde_json::Value =
            serde_json::from_str(r#"{"data": [{"title": "Alison"}]}"#).unwrap();
        assert_eq!(eval_items(&v, "$.data[*]").len(), 1);
        assert_eq!(eval_path(&v["data"][0], "$.title").unwrap(), "Alison");
    }

    #[test]
    fn manifest_can_omit_id_and_carry_attribution() {
        let yaml = r#"
attribution: Data from Example
permissions: { network: [api.example.invalid] }
endpoints:
  search_recording:
    request: { method: GET, url: "https://api.example.invalid/search" }
    map:
      items: "$.results[*]"
      fields: { title: "$.title" }
"#;
        let provider = DeclarativeProvider::from_manifest(yaml).unwrap();
        assert_eq!(provider.id, "");
        assert_eq!(provider.attribution.as_deref(), Some("Data from Example"));
    }
}
