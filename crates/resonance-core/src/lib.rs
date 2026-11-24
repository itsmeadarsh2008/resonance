//! Resonance core: domain model, scrobble ingest pipeline, protocol auth.
//!
//! Implements SPEC §4.1 (Last.fm 2.0 signatures, error codes, acceptance
//! rules), §4.2 (Audioscrobbler 1.2 handshake), §4.3 (ListenBrainz payload
//! validation), §5 (canonical listen model) and §6 (validate → normalize →
//! dedupe → persist).

pub mod as12;
pub mod auth;
pub mod dedupe;
pub mod domain;
pub mod error;
pub mod listenbrainz;
pub mod normalize;
pub mod scrobble;
pub mod signature;
