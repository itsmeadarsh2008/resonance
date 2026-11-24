//! Shared server state (SPEC §3.3: adapters are stateless; state lives here).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use rusqlite::Connection;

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
    pub db: Arc<Mutex<Connection>>,
    pub config: ResConfig,
    pub hub: Hub,
    /// AS 1.2 handshake sessions: token → user_id (§4.2).
    pub as12: Arc<Mutex<HashMap<String, String>>>,
    /// Mobile-auth failure counters: username → (failures, locked_until).
    pub lockouts: Arc<Mutex<HashMap<String, (u32, i64)>>>,
}

impl AppState {
    pub fn new(db: Connection, config: ResConfig) -> Self {
        Self {
            db: Arc::new(Mutex::new(db)),
            config,
            hub: Hub::new(),
            as12: Arc::new(Mutex::new(HashMap::new())),
            lockouts: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn lock_db(
        &self,
    ) -> Result<std::sync::MutexGuard<'_, Connection>, crate::ApiError> {
        self.db.lock().map_err(|_| crate::ApiError::Internal)
    }
}
