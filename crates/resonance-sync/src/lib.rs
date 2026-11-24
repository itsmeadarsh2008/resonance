//! Portability: importers, exporters, destination delivery (§11.2, §12).
//!
//! Imports are idempotent (dedupe key), resumable (checkpoints) and support
//! dry-run previews. Delivery is at-least-once with backoff and a DLQ.

pub mod delivery;
pub mod exporters;
pub mod importers;
