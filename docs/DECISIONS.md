# Architecture Decision Records (SPEC §21)

Decisions below follow the SPEC's ADR backlog. Status: accepted unless noted.

## ADR-001 — Core language: Rust

Accepted. The SPEC recommends Go (alt: Rust). Rust chosen for fearless
concurrency in the ingest fan-out, a strong WASM story for the plugin host,
and single-binary distribution. Trade-off: smaller contributor pool than Go.

## ADR-002 — Storage: SQLite Solo profile first, Postgres-compatible SQL

Accepted (phased). Solo profile runs SQLite. All DDL/DML avoids
Postgres-only constructs so the same statements run on Postgres in the
Community/Public profiles. Monthly partitioning and ClickHouse (§5.3) are
explicitly deferred to those profiles.

## ADR-003 — Event bus: in-process broadcast first, NATS later

Accepted (phased). A `tokio::broadcast` hub covers Solo needs (now-playing,
feeds). NATS JetStream adopts the same topic shape at Community scale.

## ADR-004 — Plugin runtimes: declarative + native first, WASM/sidecar later

Accepted (phased). The capability interfaces are tier-agnostic from day one;
the declarative tier (zero code) and native providers ship first. WASM
sandboxing and sidecar processes follow in M7.

## ADR-005 — Relaxed-signature mode default

Off. The client-key registry ships with a demo entry; self-hosters opt into
relaxed mode with a loud startup warning. `sk` remains the real credential.

## ADR-006 — Session key lifetime

Infinite by default (Last.fm compat), revocable at any time. Per-instance
expiry policy is future work.

## ADR-007 — Plaintext `getMobileSession`

Supported over HTTPS, accepts login or app passwords; instances are advised
to prefer app passwords. Strict per-username lockout (5 failures → 15 min).

## ADR-008 — GraphQL

Deferred. Native REST v1 + SSE cover v1; a plugin-provided GraphQL surface
may come later.

## ADR-009 — Tag/similarity data

We never scrape Last.fm. Tags are our own (user-applied); similarity stays
empty until the recommender plugin lands.

## ADR-010 — Daily caps and age windows

Off in the Solo profile (configurable later). The realtime timestamp window
(now ± 14 days / +5 min) always applies; imports bypass it.

## ADR-011 — Public metadata redistribution

Instance-internal by default. Every metadata response carries provenance and
attribution; streaming-catalog providers require operator keys and stay
disabled until configured.

## ADR-012 — Federation protocol

Undecided (M7). No code yet; the friends graph is deliberately shaped so a
later ActivityPub or custom protocol slots in without schema changes.

## ADR-013 — License

AGPL-3.0-or-later for the server (see LICENSE). No separate SDK crate yet;
when SDKs split out they will be permissively licensed per SPEC §19.

## ADR-014 — Identity: MBID-first with raw preservation

Accepted. Resolution improves entity links over time; raw submission strings
are never destroyed.
