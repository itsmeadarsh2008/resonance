# resonance

[![Discord](https://img.shields.io/badge/Discord-Join%20the%20server-5865F2?logo=discord&logoColor=white)](https://discord.gg/eEtpb2pzCM)

Your last music scrobbler. A self-hostable, plugin-based listening-history
platform: a drop-in server for existing scrobbling clients (Last.fm,
Libre.fm/GNU FM, ListenBrainz), written in Rust. Full specification lives in
[references/SPEC.md](references/SPEC.md).

## Community

Questions, self-hosting help, and development chat: join the
[Resonance Discord Server](https://discord.gg/eEtpb2pzCM).

## Run it

The [justfile](justfile) covers every workflow (`just --list`); highlights:

```sh
just setup && just build            # install deps, build backend
just dev-api                        # backend on :4040 (blocking)
just dev-web                        # Next.js UI on :3000 (blocking, needs backend)
just seed                           # demo user + scrobbles
just e2e                            # headless-browser pass on temp ports
```

Or raw cargo:

```sh
cargo run -p resonance -- admin create-user you hunter2
cargo run -p resonance -- all-in-one --db resonance.sqlite
# or: docker compose up -d   # http://localhost:4040
```

Point clients at the host: Last.fm 2.0 → `/2.0/`, AS 1.2 → `/scrobbler/`,
ListenBrainz → `/1/`, native REST+JSON → `/api/v1/*`, web login → `/web/*`.
See [docs/OPERATORS.md](docs/OPERATORS.md) for clients, backups, and jobs.
Self-hosters: see the [self-hosting guide](resonance-docs/self-hosting.md).
Audra embeddings and recommendation profile rebuilds: see
[docs/audra-recommendations.md](docs/audra-recommendations.md).
Extension contributors: see the [Resonance developer docs](resonance-docs/README.md).

## Layout

- `crates/resonance-core` — domain model, ingest validation, signatures,
  handshake math, password/token crypto
- `crates/resonance-db` — Solo-profile SQLite storage (Postgres-compatible
  SQL): users, sessions, listens, loves, recommendation catalog and vectors,
  social, delivery queue, OAuth
- `crates/resonance-plugin` — plugin manifests, host (lifecycle, circuit
  breaker), declarative providers, metadata providers
  (MusicBrainz/iTunes/Deezer + bring-your-own-key TIDAL/Qobuz/Apple),
  resolver with confidence scoring
- `crates/resonance-recommender` — Audra v2: phase-aware signal scoring,
  weight profiles, diversity gate
- `crates/resonance-sync` — importers (Last.fm pull, ListenBrainz,
  Spotify, CSV), exporters (JSONL/CSV/LB/Last.fm), destination fan-out
- `crates/resonance-server` — protocol adapters + native API + OAuth2
- `crates/resonance` — the `resonance` binary (`all-in-one`, `admin …`)
- `web/` — Next.js + shadcn UI (dashboard, history, friends, Wrapped,
  import/export, settings, admin) with an islandcn Dynamic Island for
  now-playing; `web/e2e/smoke.mjs` is the browser harness

## Status

M0–M4 + metadata/intelligence surfaces done and covered by tests
(`cargo test --workspace`, incl. the `api_smoke` conformance harness).
Deliberately later: Postgres/ClickHouse profiles, WASM/sidecar plugin
runtimes (declarative + native work today), WebAuthn/OIDC/TOTP (password
auth via `axum-login` today), federation. `wrappedfm/` is a separate
Remotion side project, not part of this server.
