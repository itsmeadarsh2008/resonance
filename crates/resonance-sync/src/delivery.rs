//! Outbound destination delivery (SPEC §11.2, §12.3).
//!
//! `listen.accepted → router → per-destination queue → sender` with exp
//! backoff + jitter and a DLQ with manual replay. Idempotency key =
//! `listen_id + destination_id`; batches honour destination limits.

use std::collections::HashMap;

use async_trait::async_trait;
use resonance_db::{db::Db, social};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone)]
pub struct PumpStats {
    pub delivered: u64,
    pub retried: u64,
    pub dead_lettered: u64,
}

/// Destination configuration (stored per user, §12.3).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DestConfig {
    #[serde(default = "default_url")]
    pub url: String,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub secret: Option<String>,
    #[serde(default)]
    pub sk: Option<String>,
    /// e.g. ["private"] sources to skip; destinations never get private listens by default.
    #[serde(default)]
    pub skip_private: bool,
}

fn default_url() -> String {
    String::new()
}

#[async_trait]
pub trait DestinationSender: Send + Sync {
    async fn send(&self, config: &DestConfig, payload: &serde_json::Value) -> Result<(), String>;
}

/// True when an IP is publicly routable. Manual ranges only (no unstable
/// `is_global`): private, loopback, link-local, unspecified, broadcast,
/// multicast, reserved and documentation space are all rejected.
pub fn is_public_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v) => {
            use std::net::Ipv4Addr;
            if v.is_private()
                || v.is_loopback()
                || v.is_link_local()
                || v.is_multicast()
                || v.is_unspecified()
                || v == Ipv4Addr::BROADCAST
            {
                return false;
            }
            let o = v.octets();
            if o[0] == 0 // current network
                || (o[0] == 192 && o[1] == 0 && o[2] == 2) // TEST-NET-1
                || (o[0] == 198 && o[1] == 51 && o[2] == 100) // TEST-NET-2
                || (o[0] == 203 && o[1] == 0 && o[2] == 113) // TEST-NET-3
                || (o[0] == 198 && (o[1] & 0xfe) == 18) // benchmarking 198.18/15
                || (o[0] == 192 && o[1] == 0) // IETF assignments 192.0.0.0/24
                || o[0] >= 224
            // multicast + future use
            {
                return false;
            }
            true
        }
        std::net::IpAddr::V6(v) => {
            if v.is_loopback() || v.is_multicast() || v.is_unspecified() {
                return false;
            }
            let s = v.segments();
            if (s[0] & 0xfe00) == 0xfc00 {
                return false; // unique-local fc00::/7
            }
            if (s[0] & 0xffc0) == 0xfe80 {
                return false; // link-local fe80::/10
            }
            if s[0] == 0x2001 && s[1] == 0x0db8 {
                return false; // documentation 2001:db8::/32
            }
            true
        }
    }
}

/// Reject non-global destinations: webhook URLs are operator/user-supplied,
/// so the host must resolve exclusively to public IPs (SPEC §15 SSRF rules).
/// Returns false (fail closed) on parse or resolution errors.
pub fn url_is_global(url_str: &str) -> bool {
    use std::net::ToSocketAddrs;
    let url = match reqwest::Url::parse(url_str) {
        Ok(u) => u,
        Err(_) => return false,
    };
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    let host = match url.host_str() {
        Some(h) => h,
        None => return false,
    };
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return is_public_ip(ip);
    }
    let port = match url.port_or_known_default() {
        Some(p) => p,
        None => return false,
    };
    let mut any = false;
    let Ok(addrs) = format!("{host}:{port}").to_socket_addrs() else {
        return false;
    };
    for addr in addrs {
        if !is_public_ip(addr.ip()) {
            return false;
        }
        any = true;
    }
    any
}

/// Generic webhook: POST JSON, 2xx succeeds.
pub struct WebhookSender;

#[async_trait]
impl DestinationSender for WebhookSender {
    async fn send(&self, config: &DestConfig, payload: &serde_json::Value) -> Result<(), String> {
        if !url_is_global(&config.url) {
            return Err(format!(
                "webhook url rejected (non-global host): {}",
                config.url
            ));
        }
        let mut req = reqwest::Client::new().post(&config.url).json(payload);
        if let Some(token) = &config.token {
            req = req.bearer_auth(token);
        }
        let resp = req.send().await.map_err(|e| e.to_string())?;
        if resp.status().is_success() {
            Ok(())
        } else {
            Err(format!("webhook status {}", resp.status()))
        }
    }
}

/// Last.fm-compatible endpoint (Last.fm, Libre.fm, Maloja): `track.scrobble`.
pub struct LastFmCompatSender {
    pub base_url: String,
}

#[async_trait]
impl DestinationSender for LastFmCompatSender {
    async fn send(&self, config: &DestConfig, payload: &serde_json::Value) -> Result<(), String> {
        let (api_key, secret, sk) = match (&config.api_key, &config.secret, &config.sk) {
            (Some(k), Some(s), Some(sk)) => (k.clone(), s.clone(), sk.clone()),
            _ => return Err("lastfm destination needs api_key + secret + sk".into()),
        };
        let artist = payload["artist"].as_str().unwrap_or("");
        let track = payload["track"].as_str().unwrap_or("");
        let timestamp = payload["listened_at"].as_i64().unwrap_or(0);
        let mut params = std::collections::BTreeMap::from([
            ("method".to_string(), "track.scrobble".to_string()),
            ("api_key".to_string(), api_key),
            ("sk".to_string(), sk),
            ("artist[0]".to_string(), artist.to_string()),
            ("track[0]".to_string(), track.to_string()),
            ("timestamp[0]".to_string(), timestamp.to_string()),
        ]);
        if let Some(album) = payload["album"].as_str() {
            params.insert("album[0]".to_string(), album.to_string());
        }
        let sig = resonance_core::signature::api_sig(&params, &secret);
        params.insert("api_sig".to_string(), sig);
        let resp = reqwest::Client::new()
            .post(format!("{}/2.0/", self.base_url.trim_end_matches('/')))
            .form(&params)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let text = resp.text().await.map_err(|e| e.to_string())?;
        if text.contains("status=\"ok\"") {
            Ok(())
        } else {
            Err(format!("remote rejected: {}", &text[..text.len().min(200)]))
        }
    }
}

/// ListenBrainz endpoint: `submit-listens` with a user token.
pub struct ListenBrainzSender {
    pub base_url: String,
}

#[async_trait]
impl DestinationSender for ListenBrainzSender {
    async fn send(&self, config: &DestConfig, payload: &serde_json::Value) -> Result<(), String> {
        let token = config.token.clone().unwrap_or_default();
        let body = serde_json::json!({
            "listen_type": "single",
            "payload": [{
                "listened_at": payload["listened_at"],
                "track_metadata": {
                    "artist_name": payload["artist"],
                    "track_name": payload["track"],
                    "release_name": payload["album"],
                }
            }]
        });
        let resp = reqwest::Client::new()
            .post(format!(
                "{}/1/submit-listens",
                self.base_url.trim_end_matches('/')
            ))
            .header("Authorization", format!("Token {token}"))
            .json(&body)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if resp.status().is_success() {
            Ok(())
        } else {
            Err(format!("listenbrainz status {}", resp.status()))
        }
    }
}

/// Backoff: 60s × 2^attempts capped at 6h; DLQ after 20 attempts (≈14d tail).
pub fn backoff_secs(attempts: i64) -> Option<i64> {
    if attempts >= 20 {
        return None;
    }
    Some((60 * 2_i64.pow(attempts.min(10) as u32)).min(6 * 3600))
}

/// Pump due deliveries once. Senders are keyed by destination kind.
pub async fn pump_once(db: &Db) -> PumpStats {
    let senders: HashMap<&str, Box<dyn DestinationSender>> = HashMap::from([
        (
            "webhook",
            Box::new(WebhookSender) as Box<dyn DestinationSender>,
        ),
        (
            "lastfm",
            Box::new(LastFmCompatSender {
                base_url: "https://ws.audioscrobbler.com".into(),
            }) as Box<dyn DestinationSender>,
        ),
        (
            "listenbrainz",
            Box::new(ListenBrainzSender {
                base_url: "https://api.listenbrainz.org".into(),
            }) as Box<dyn DestinationSender>,
        ),
    ]);
    let mut stats = PumpStats {
        delivered: 0,
        retried: 0,
        dead_lettered: 0,
    };
    let due = social::due_deliveries(db, 100).await.unwrap_or_default();
    for (id, dest_id, _listen, payload, attempts) in due {
        let dest: Option<(String, String)> =
            sqlx::query_as("SELECT kind, config FROM destinations WHERE id = $1 AND enabled = 1")
                .bind(&dest_id)
                .fetch_optional(db.pool())
                .await
                .ok()
                .flatten();
        let Some((kind, config)) = dest else {
            let _ = social::delivery_failed(db, &id, "destination gone", None).await;
            stats.dead_lettered += 1;
            continue;
        };
        let config: DestConfig = serde_json::from_str(&config).unwrap_or(DestConfig {
            url: String::new(),
            token: None,
            api_key: None,
            secret: None,
            sk: None,
            skip_private: true,
        });
        let payload: serde_json::Value = serde_json::from_str(&payload).unwrap_or_default();
        let sender = senders.get(kind.as_str());
        let result = match sender {
            Some(s) => s.send(&config, &payload).await,
            None => Err(format!("unknown destination kind {kind}")),
        };
        match result {
            Ok(()) => {
                let _ = social::delivery_done(db, &id).await;
                stats.delivered += 1;
            }
            Err(e) => match backoff_secs(attempts) {
                Some(delay) => {
                    let _ = social::delivery_failed(db, &id, &e, Some(delay)).await;
                    stats.retried += 1;
                }
                None => {
                    let _ = social::delivery_failed(db, &id, &e, None).await;
                    stats.dead_lettered += 1;
                }
            },
        }
    }
    stats
}

/// Enqueue a listen to every enabled destination of a user (§11.2 fan-out).
pub async fn fanout(db: &Db, user_id: &str, payload: &serde_json::Value) {
    let dests = social::user_destinations(db, user_id)
        .await
        .unwrap_or_default();
    for d in dests.into_iter().filter(|d| d.enabled) {
        // Private listens never leave the instance (§9.3).
        if payload
            .get("private")
            .and_then(|p| p.as_bool())
            .unwrap_or(false)
        {
            continue;
        }
        let _ = social::enqueue_delivery(
            db,
            &d.id,
            payload.get("id").and_then(|v| v.as_str()),
            &payload.to_string(),
        )
        .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssrf_guard_blocks_private_hosts() {
        assert!(!url_is_global("http://127.0.0.1:9/hook"));
        assert!(!url_is_global("http://10.0.0.5/x"));
        assert!(!url_is_global("http://[::1]/x"));
        assert!(!url_is_global("ftp://example.com/x"));
        assert!(!url_is_global("not a url"));
        // Documentation IPs (TEST-NET-1) are not global.
        assert!(!url_is_global("http://192.0.2.1/x"));
    }

    #[test]
    fn backoff_grows_and_dlqs() {
        assert_eq!(backoff_secs(0), Some(60));
        assert_eq!(backoff_secs(1), Some(120));
        assert_eq!(backoff_secs(10), Some(6 * 3600));
        assert_eq!(backoff_secs(19), Some(6 * 3600));
        assert_eq!(backoff_secs(20), None);
        assert_eq!(backoff_secs(100), None);
    }

    #[tokio::test]
    async fn fanout_skips_private_and_disabled() {
        let db = resonance_db::db::Db::connect("sqlite::memory:")
            .await
            .unwrap();
        resonance_db::schema::setup_sqlite(&db).await.unwrap();
        let uid = resonance_db::users::create_user(&db, "u", "U", "password1", "user")
            .await
            .unwrap()
            .id;
        let d1 = social::add_destination(&db, &uid, "webhook", "{}")
            .await
            .unwrap();
        let _d2 = social::add_destination(&db, &uid, "webhook", "{}")
            .await
            .unwrap();
        sqlx::query("UPDATE destinations SET enabled = 0 WHERE id = $1")
            .bind(&d1)
            .execute(db.pool())
            .await
            .unwrap();
        fanout(
            &db,
            &uid,
            &serde_json::json!({"id": "l1", "private": false}),
        )
        .await;
        assert_eq!(social::due_deliveries(&db, 10).await.unwrap().len(), 1);
        fanout(&db, &uid, &serde_json::json!({"id": "l2", "private": true})).await;
        assert_eq!(social::due_deliveries(&db, 10).await.unwrap().len(), 1);
    }
}
