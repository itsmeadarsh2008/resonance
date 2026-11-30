//! Plugin registry: lifecycle, circuit breaker, resource governor (§7.6).
//!
//! Hot enable/disable without restart; crashed plugins back off and are
//! quarantined; every call runs under per-plugin rps + failure budgets.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::Manifest;

const FAILURE_THRESHOLD: u32 = 5;
const OPEN_SECS: u64 = 60;

/// Per-plugin circuit state (§8.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Circuit {
    Closed,
    Open { retry_after: u64 },
}

pub struct InstalledPlugin {
    pub manifest: Manifest,
    pub enabled: bool,
    failures: u32,
    open_until: Option<Instant>,
    last_call: Option<Instant>,
}

impl InstalledPlugin {
    pub fn circuit(&self) -> Circuit {
        match self.open_until {
            Some(t) if Instant::now() < t => Circuit::Open {
                retry_after: t.duration_since(Instant::now()).as_secs(),
            },
            _ => Circuit::Closed,
        }
    }

    pub fn record_success(&mut self) {
        self.failures = 0;
        self.open_until = None;
    }

    pub fn record_failure(&mut self) {
        self.failures += 1;
        if self.failures >= FAILURE_THRESHOLD {
            self.open_until = Some(Instant::now() + Duration::from_secs(OPEN_SECS));
            self.failures = 0;
        }
    }

    /// Minimum interval between calls, derived from `limits.rps`.
    pub fn min_interval(&self) -> Duration {
        let rps = self
            .manifest
            .limits
            .as_ref()
            .map(|l| l.rps)
            .unwrap_or(5)
            .max(1);
        Duration::from_secs(1) / rps
    }

    pub fn throttle(&mut self) {
        if let Some(t) = self.last_call {
            if let Some(wait) = self.min_interval().checked_sub(t.elapsed()) {
                std::thread::sleep(wait);
            }
        }
        self.last_call = Some(Instant::now());
    }
}

#[derive(Default)]
pub struct Registry {
    plugins: HashMap<String, InstalledPlugin>,
}

impl Registry {
    pub fn install(&mut self, manifest: Manifest, enabled: bool) {
        self.plugins.insert(
            manifest.plugin.id.clone(),
            InstalledPlugin {
                manifest,
                enabled,
                failures: 0,
                open_until: None,
                last_call: None,
            },
        );
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> bool {
        match self.plugins.get_mut(id) {
            Some(p) => {
                p.enabled = enabled;
                true
            }
            None => false,
        }
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut InstalledPlugin> {
        self.plugins.get_mut(id)
    }

    pub fn enabled_ids(&self) -> Vec<String> {
        self.plugins
            .iter()
            .filter(|(_, p)| p.enabled)
            .map(|(id, _)| id.clone())
            .collect()
    }

    pub fn len(&self) -> usize {
        self.plugins.len()
    }

    pub fn is_empty(&self) -> bool {
        self.plugins.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(id: &str) -> Manifest {
        Manifest::parse(&format!(
            "[plugin]\nid = \"{id}\"\nname = \"X\"\nversion = \"0.1.0\"\napi_version = \"1\"\n\
             [[provides]]\ncapability = \"destination\"\n"
        ))
        .unwrap()
    }

    #[test]
    fn lifecycle_and_breaker() {
        let mut reg = Registry::default();
        reg.install(manifest("a"), true);
        assert_eq!(reg.enabled_ids(), vec!["a"]);
        assert!(reg.set_enabled("a", false));
        assert!(reg.enabled_ids().is_empty());

        let p = reg.get_mut("a").unwrap();
        for _ in 0..5 {
            p.record_failure();
        }
        assert!(matches!(p.circuit(), Circuit::Open { .. }));
        p.record_success();
        assert_eq!(p.circuit(), Circuit::Closed);
    }
}
