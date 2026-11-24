//! Realtime hub (SPEC §14): in-process broadcast; topics
//! `nowplaying:<user>`, `feed:<user>`, `import:<id>`.

use tokio::sync::broadcast;

#[derive(Clone)]
pub struct Hub {
    tx: broadcast::Sender<(String, String)>,
}

impl Hub {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(1024);
        Self { tx }
    }

    pub fn publish(&self, topic: impl Into<String>, payload: impl Into<String>) {
        let _ = self.tx.send((topic.into(), payload.into()));
    }

    pub fn subscribe(&self) -> broadcast::Receiver<(String, String)> {
        self.tx.subscribe()
    }
}

impl Default for Hub {
    fn default() -> Self {
        Self::new()
    }
}
