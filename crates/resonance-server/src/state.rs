//! Shared server state (SPEC §3.3: adapters are stateless; state lives here).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::sse::Hub;

/// Instance configuration (SPEC §4.1.3, §9.1).
#[derive(Debug, Clone)]
pub struct ResConfig {
    /// Accept any api_key and skip api_sig (self-host convenience, loud warning).
    pub relaxed_signature: bool,
    /// Community client-key registry: public api_key → secret (§4.1.3).
    pub client_keys: HashMap<String, String>,
    /// Open registration for native API + web.
    pub registration_open: bool,
    /// Base URL used to build AS 1.2 np/submit URLs.
    pub base_url: String,
}

impl Default for ResConfig {
    fn default() -> Self {
        Self {
            relaxed_signature: false,
            client_keys: HashMap::from([("demo-key".to_string(), "demo-secret".to_string())]),
            registration_open: true,
            base_url: "http://127.0.0.1:4040".to_string(),
        }
    }
}

#[derive(Clone)]
pub struct AppState {
    pub db: resonance_db::db::Db,
    pub config: ResConfig,
    pub hub: Hub,
    /// AS 1.2 handshake sessions: token → user_id (§4.2).
    pub as12: Arc<Mutex<HashMap<String, String>>>,
    /// Mobile-auth failure counters: username → (failures, locked_until).
    pub lockouts: Arc<Mutex<HashMap<String, (u32, i64)>>>,
    /// In-process counters for `/metrics` (SPEC §17).
    pub metrics: Arc<Mutex<HashMap<String, u64>>>,
    /// Edge rate limiter (SPEC §15).
    pub ratelimit: crate::ratelimit::RateLimit,
}

impl AppState {
    pub fn new(db: resonance_db::db::Db, config: ResConfig) -> Self {
        Self {
            db,
            config,
            hub: Hub::new(),
            as12: Arc::new(Mutex::new(HashMap::new())),
            lockouts: Arc::new(Mutex::new(HashMap::new())),
            metrics: Arc::new(Mutex::new(HashMap::new())),
            ratelimit: crate::ratelimit::RateLimit::default(),
        }
    }

    /// Increment an in-process counter (never panics on lock failure).
    pub fn inc_metric(&self, key: &str) {
        if let Ok(mut map) = self.metrics.lock() {
            *map.entry(key.to_string()).or_insert(0) += 1;
        }
    }

    /// Render counters in Prometheus text exposition format.
    pub fn render_metrics(&self) -> String {
        let mut out = String::from("# HELP resonance_requests Requests by path segment.\n# TYPE resonance_requests counter\n");
        if let Ok(map) = self.metrics.lock() {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for key in keys {
                let name = key.replace(['.', '-'], "_");
                out.push_str(&format!("resonance_{name} {}\n", map[key]));
            }
        }
        out
    }
}

/// Open a database for serving: connect, apply the Solo schema or run the
/// Postgres migrations, reconcile interrupted imports, and seed the
/// registration switch (the CLI flag only wins on first startup).
pub async fn open_db(
    url: &str,
    registration_open: bool,
) -> Result<resonance_db::db::Db, crate::ApiError> {
    let db = resonance_db::db::Db::connect(url)
        .await
        .map_err(|_| crate::ApiError::Internal)?;
    if db.dialect() == resonance_db::db::Dialect::Sqlite {
        resonance_db::schema::setup_sqlite(&db)
            .await
            .map_err(|_| crate::ApiError::Internal)?;
    }
    match resonance_db::social::recover_interrupted_imports(&db).await {
        Ok(0) => {}
        Ok(count) => eprintln!("reconciled {count} unfinished import(s) during startup"),
        Err(error) => eprintln!("could not recover interrupted imports: {error}"),
    }
    // The CLI flag seeds the registration switch once; afterwards the
    // admin panel owns it at runtime (INSERT OR IGNORE keeps edits).
    if let Err(error) = resonance_db::settings::seed_defaults(&db, registration_open).await {
        eprintln!("could not seed instance settings: {error}");
    }
    Ok(db)
}
