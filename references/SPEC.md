# SPEC: Resonance — Open, Plugin-Based Scrobbling Platform

> **Status:** Draft v0.1 · **Codename:** `Resonance` (placeholder — pick a name that does not use the "Last.fm" trademark)
> **Audience:** core maintainers, plugin authors, self-hosters
> **Normative language:** MUST / SHOULD / MAY are used as in RFC 2119.
> Items marked **⚠ verify** are based on research or memory that should be re-checked against live upstream docs before implementation.

---

## 0. Table of Contents

1. Vision & Goals
2. Research Findings (what exists, what constrains us)
3. Architecture Overview
4. Compatibility Surfaces (Last.fm 2.0, Audioscrobbler 1.2, Libre.fm/GNU FM, ListenBrainz, Native API)
5. Domain Model & Data Storage
6. Scrobble Ingest Pipeline
7. Plugin System
8. Metadata Providers (MusicBrainz, iTunes, Deezer, Tidal, Qobuz, Apple Music)
9. Accounts, Auth, Privacy
10. Social / Friends
11. Features Beyond Last.fm (proposed)
12. Import / Export / Outbound Forwarding
13. Stats & Aggregation
14. Realtime
15. Security & Abuse Prevention
16. Deployment Profiles & Scalability
17. Observability & Operations
18. Testing & Conformance
19. Repository Layout, Licensing, Governance
20. Roadmap
21. Open Questions & ADR Backlog
22. Sources

---

## 1. Vision & Goals

Resonance is a **self-hostable, federated-ready listening-history platform**. It is a drop-in server for existing scrobbling clients (anything that talks to Last.fm, Libre.fm/GNU FM or ListenBrainz), and a platform on which contributors can add features as plugins instead of forking the core.

### 1.1 Goals

| # | Goal | Measurable target (proposal) |
|---|------|------------------------------|
| G1 | **Drop-in compatibility** — existing clients work by changing a host/URL | Top-20 popular scrobbler clients pass conformance suite (§18) |
| G2 | **Near-complete Last.fm API 2.0 parity** (read + write) | ≥ 95% of currently documented methods implemented (§4.1) |
| G3 | **Plugin-first** — metadata, sources, destinations, recommenders, UI widgets are plugins | All non-core catalogs/integrations ship as plugins, including first-party ones |
| G4 | **Never lose a scrobble** | Durable write before ACK; at-least-once downstream delivery; idempotent everywhere |
| G5 | **Fast** | p99 scrobble ACK < 100 ms (server-side) at 5k scrobbles/s/node; p99 read < 300 ms for cached stats |
| G6 | **Own your data** | Full export in open formats; delete = real delete; per-field privacy |
| G7 | **Social layer** (friends, feeds, compat) as the foundation for later features | See §10 and the reserved "friends-unlocked" slots in §11.9 |
| G8 | **Easy to contribute** | A metadata provider plugin can be written in < 150 lines; a declarative plugin in 0 lines of code |

### 1.2 Non-Goals

- Not a streaming service; no audio is stored or served.
- Not a clone of Last.fm's proprietary content (artist wikis/bios, user-generated tag content). We use open sources (MusicBrainz, Wikidata, Wikipedia).
- No reverse-engineering of private streaming-service APIs (see §8.5 for the policy).
- Last.fm's discontinued features (e.g. personalised radio) are out of scope for the core.

---

## 2. Research Findings

### 2.1 Last.fm protocols (the compatibility target)

- **Scrobbling 2.0** uses `track.updateNowPlaying` (optional but recommended, send as soon as playback starts) and `track.scrobble`. Writes are HTTP POST to `/2.0/` with form-urlencoded UTF-8 bodies and must be authenticated. It is *not* backward compatible with the older **Submissions Protocol 1.2.1**, which Last.fm considers deprecated.
- **Auth flows:** web (`last.fm/api/auth?api_key=…&cb=…` → token → `auth.getSession`), desktop (token + browser), and **mobile** (`auth.getMobileSession` with username + plaintext password, POST over HTTPS only). Session keys have **infinite lifetime** by default and are revocable by the user.
- **Signature:** `api_sig = md5(sorted(name+value for all params except format/callback) + shared_secret)`.
- **Documented method groups:** album, artist, auth, chart, geo, library, tag, track, user. Older wrappers also list event/venue/tasteometer/shouts/buylinks/etc.; many are deprecated upstream (**⚠ verify** which ones the live docs still list).
- Last.fm API ToS requires clients to honour HTTP caching headers (relevant to how our *own* clients/plugins cache responses).

### 2.2 Libre.fm / GNU FM

- Libre.fm historically exposed both the old Submissions Protocol and a partial 2.0-style API. Real-world client reports show that **2.0 scrobbling did not work reliably on Libre.fm** (e.g., Nuvola had to use the deprecated 1.2 API for Libre.fm), so **we MUST implement both** the 1.2 submission protocol *and* the 2.0 API, and expose a GNU-FM-style base URL ("Gnukebox URL") for clients that ask for one.
- Self-hosted servers such as Maloja show the de-facto pattern: expose **GNU FM**, **ListenBrainz** and **Audioscrobbler v1.2** compatible endpoints side-by-side under one host, using an API key in the "password" field.

### 2.3 ListenBrainz

- Core submit endpoint: `POST /1/submit-listens` with `Authorization: Token <user token>`. Listen types: `single`, `import`, `playing_now` (playing_now must omit timestamp and is stored only temporarily). Request/listen size caps apply.
- Listens may carry rich `additional_info`: MBIDs, ISRC, `media_player`, `submission_client`, duration, tags, etc.
- ListenBrainz itself ships a **Last.fm-compatible proxy** (AS 1.2 + 2.0), proving the "one server, many protocols" approach is workable.
- Also relevant: feedback (love/hate), recommendations and stats endpoints, user token validation (`/1/validate-token`).

### 2.4 Public catalog APIs (as extensions)

| Provider | Access model (researched) | Implication |
|----------|---------------------------|-------------|
| **TIDAL** | Unified JSON:API web API (`openapi.tidal.com/v2`): catalog, search, recommendations, playlists, user collections. Developer credentials are issued via the TIDAL developer dashboard; official surface does not cover every consumer workflow. | First-class plugin; OAuth2 client-credentials for catalog, user OAuth for library/playlist features. |
| **Qobuz** | REST API v0.2 is **partner-only**: `app_id`/`app_secret` are issued by Qobuz on request (api@qobuz.com), and API Terms of Use apply. Track objects include ISRC. | Plugin ships **disabled by default** and requires the operator to supply *their own* partner credentials. We MUST NOT bundle scraped/extracted app secrets. |
| **Apple Music** | Developer token (JWT, ES256, signed with a MusicKit/Media Services key, Apple Developer Program required); optional Music-User-Token for personal library. Catalog is storefront-scoped. Developer forums show intermittent 401/500s on catalog endpoints with fresh tokens. | Plugin needs circuit breaker + graceful degradation; operator supplies key; token rotation job (tokens are long-lived but bounded). |
| **MusicBrainz / Cover Art Archive** | Open data; rate-limit (≈1 req/s) and descriptive User-Agent required (**⚠ verify**). | Canonical identity backbone (MBIDs). Support a self-hosted mirror. |
| **iTunes Search / Deezer public API** | Key-less public search endpoints (**⚠ verify** current limits/terms). | Zero-setup fallback providers for covers & basic metadata. |
| **Spotify** | Web API restricted for new apps since late 2024 (related-artists/recommendations/audio-features) (**⚠ verify**). | Source plugin (recently-played) is feasible; metadata plugin low priority. |

### 2.5 Key constraints discovered

1. **Signature verification needs the shared secret.** A server that verifies `api_sig` must know the secret for each `api_key` clients send. Existing clients ship hard-coded Last.fm keys. → §4.1.3 defines a *client-key registry* and a *relaxed-signature mode*.
2. **AS 1.2 handshake uses `md5(md5(password)+timestamp)`** — it forces the server to know `md5(password)`, which we refuse to store. → Users get a separate **app password / token** (§9.2).
3. **Streaming-catalog ToS often limit caching/storage.** → Metadata entities carry provenance + `cache_policy`; we store *IDs* by default and metadata only where the provider allows (§8.3).

---

## 3. Architecture Overview

### 3.1 Principles

1. **Modular monolith first, distributable by design.** Each service below is a Go/Rust module with an enforced interface boundary and its own message contracts; `resonance all-in-one` runs them in one process, `resonance <service>` runs one in isolation.
2. **Event-sourced listen log.** The append-only listen log is the source of truth; stats, feeds, destinations and recommendations are derived and rebuildable.
3. **Everything optional is a plugin**, including first-party features. Core = protocols, identity, storage, auth, plugin host.
4. **Contracts over code:** protobuf/OpenAPI/JSON-Schema define every boundary (plugin ↔ host, service ↔ service, client ↔ API).
5. **Idempotency & backpressure everywhere** (idempotency keys, bounded queues, retry with jittered exponential backoff, dead-letter queues).

### 3.2 Component diagram

```mermaid
flowchart LR
  subgraph Clients
    C1[Last.fm 2.0 clients]
    C2[AS 1.2 / GNU FM clients]
    C3[ListenBrainz clients]
    C4[Web UI / Mobile / CLI]
    C5[Third-party apps - OAuth2]
  end

  subgraph Edge
    GW[API Gateway<br/>TLS, rate-limit, authN]
    P1[Protocol Adapter: lastfm2]
    P2[Protocol Adapter: as12]
    P3[Protocol Adapter: listenbrainz]
    P4[Native API v1 REST + SSE/WS]
  end

  subgraph Core
    ING[Ingest Service]
    RES[Identity & Resolver]
    LOG[(Listen Store)]
    BUS{{Event Bus}}
    STAT[Stats / Aggregation Workers]
    SOC[Social Service]
    RT[Realtime Hub]
    DLV[Delivery Workers - outbound]
    ACC[Accounts & Auth]
    PH[Plugin Host]
  end

  subgraph Plugins
    MP[Metadata Providers<br/>MB, Tidal, Qobuz, Apple, iTunes, Deezer]
    SRC[Sources<br/>Spotify poller, Navidrome, Jellyfin, Plex, MPD]
    DST[Destinations<br/>Last.fm, Libre.fm, ListenBrainz, webhooks]
    REC[Recommenders]
    UIX[UI extensions]
    IMP[Importers / Exporters]
  end

  C1 & C2 & C3 & C4 & C5 --> GW
  GW --> P1 & P2 & P3 & P4
  P1 & P2 & P3 & P4 --> ACC
  P1 & P2 & P3 & P4 --> ING
  ING --> RES --> LOG
  ING --> BUS
  LOG --> BUS
  BUS --> STAT & SOC & RT & DLV & PH
  PH <--> MP & SRC & DST & REC & UIX & IMP
  RES <--> PH
```

### 3.3 Services

| Service | Responsibility | State | Scales by |
|---------|----------------|-------|-----------|
| **gateway** | TLS termination, routing, global + per-key rate limiting, request-ID, protocol detection | stateless | replicas |
| **protocol adapters** | Translate wire protocols ⇄ internal `Listen`/query commands. *No business logic.* | stateless | replicas |
| **accounts** | Users, sessions, API keys, app passwords, OAuth2/OIDC, WebAuthn | Postgres | replicas |
| **ingest** | Validate → normalize → dedupe → persist → emit events (§6) | Postgres + bus | replicas, partition by `user_id` |
| **resolver** | Map raw `(artist, track, album)` → canonical entities (MBID/ISRC); queries metadata plugins | cache + Postgres | replicas |
| **listen store** | Append-only partitioned listens + loves | Postgres (→ optional ClickHouse) | partitions / shards |
| **stats workers** | Incremental aggregates, charts, year-in-review | Postgres/ClickHouse | consumer groups |
| **social** | Follow/friend graph, feeds, compat | Postgres | replicas |
| **realtime hub** | Now-playing + feed fan-out via SSE/WebSocket | Redis/NATS | replicas |
| **delivery workers** | Outbound forwarding to destinations w/ retry/DLQ | bus + Postgres | consumer groups |
| **plugin host** | Plugin lifecycle, sandboxing, capability enforcement, RPC | Postgres + runtime | one per node |
| **web UI / admin** | SPA (+ SSR for public profiles & SEO) | — | CDN |

### 3.4 Technology choices (recommended; see ADR backlog)

| Concern | Choice | Rationale |
|---------|--------|-----------|
| Core language | **Go** (alt: Rust) | Contributor accessibility, mature HTTP/Postgres/gRPC ecosystem, single static binary, good WASM host libs |
| System of record | **PostgreSQL 16+** (monthly-partitioned `listens`; optional TimescaleDB) | One DB for self-hosters; strong JSONB, FTS, partitioning |
| Analytics at scale | **ClickHouse** (optional profile) | Cheap wide scans for charts at 10⁹+ rows |
| Event bus | **NATS JetStream** (embedded mode for single-node; alt: Redpanda/Kafka at large scale) | Light, durable, embeddable |
| Cache / rate-limit | **Redis/Valkey** (or in-process LRU for single-node) | |
| Object storage | S3-compatible (exports, imports, avatars) | |
| API contracts | OpenAPI 3.1 (public), protobuf + Connect/gRPC (internal & sidecar plugins) | |
| Frontend | TypeScript, SPA + SSR for public pages | |
| Auth | Argon2id, WebAuthn passkeys, OIDC | |
| Telemetry | OpenTelemetry (traces, metrics, logs) | |

---

## 4. Compatibility Surfaces

All adapters live under one host (path-based) and map into the same internal command model. Suggested routes:

| Surface | Route(s) | Notes |
|---------|----------|-------|
| Last.fm API 2.0 | `/2.0/` (also `/2.0` and `/2.0/?method=…`) | XML default, `format=json` supported, **quirk-compatible** |
| Audioscrobbler 1.2 | `/scrobbler/` (handshake `?hs=true`), `/scrobbler/np`, `/scrobbler/submit` | For VLC-era / embedded clients |
| GNU FM / Libre.fm | `/2.0/` + `/radio/`, `/scrobbler/`, handshake at `/` for "Gnukebox URL" clients | Libre.fm-flavoured aliases |
| ListenBrainz | `/1/*` | `submit-listens`, `validate-token`, listens read, delete-listen, feedback, stats basics |
| Native | `/api/v1/*` (REST+JSON), `/api/v1/stream` (SSE), `/api/v1/ws` | Superset; OpenAPI published |
| OAuth2 | `/oauth/*` | For third-party apps |
| Web auth (Last.fm-style) | `/api/auth/?api_key=…&cb=…` | So existing "authorise in browser" clients work |

### 4.1 Last.fm API 2.0 Compatibility

#### 4.1.1 Method matrix

Priority: **P0** = launch, **P1** = shortly after, **P2** = later, **—** = deprecated upstream/not planned (return the upstream-equivalent error). Source data for read methods is noted.

| Group | Method | Pri | Data source / notes |
|-------|--------|-----|---------------------|
| **auth** | `getToken`, `getSession`, `getMobileSession` | P0 | See §9.2 |
| **track** | `scrobble` (batch ≤ 50), `updateNowPlaying` | P0 | Ingest pipeline |
| | `love`, `unlove` | P0 | Loves table |
| | `getInfo`, `search`, `getCorrection` | P0 | Resolver + metadata plugins |
| | `getSimilar`, `getTopTags`, `getTags`, `addTags`, `removeTag` | P1 | Similarity plugin; user tags |
| | `getTopFans`, `getBuylinks`, `getShouts`, `ban`, `unban`, `share` | — / P2 | Deprecated upstream (**⚠ verify**); `ban`/`share` optional |
| **user** | `getInfo`, `getRecentTracks`, `getLovedTracks`, `getFriends` | P0 | Listen store, social |
| | `getTopArtists`, `getTopAlbums`, `getTopTracks`, `getTopTags` | P0 | Aggregates; periods `overall/7day/1month/3month/6month/12month` |
| | `getWeeklyChartList`, `getWeeklyArtistChart`, `getWeeklyAlbumChart`, `getWeeklyTrackChart` | P1 | Aggregates |
| | `getPersonalTags` | P1 | Tags |
| | `getNeighbours`, `getRecommended*`, `getShouts`, `getEvents` | — / P2 | Neighbours can be revived via taste-match plugin |
| **artist** | `getInfo`, `search`, `getTopTracks`, `getTopAlbums`, `getSimilar` | P0/P1 | MusicBrainz + providers; similarity from plugin |
| | `getTopTags`, `getTags`, `addTags`, `removeTag`, `getCorrection` | P1 | |
| **album** | `getInfo`, `search`, `getTopTags`, `getTags`, `addTags`, `removeTag` | P0/P1 | |
| **tag** | `getInfo`, `getTopArtists`, `getTopAlbums`, `getTopTracks`, `getTopTags`, `getSimilar`, `getWeeklyChartList` | P1 | Tag data is *our own* (user + MB genres), not Last.fm's |
| **chart** | `getTopArtists`, `getTopTracks`, `getTopTags` | P1 | Instance-wide charts |
| **geo** | `getTopArtists`, `getTopTracks` | P2 | Needs country on user profile |
| **library** | `getArtists` | P1 | Derived from listens |
| **tasteometer** | `compare` | P2 | Friend compat engine (§11.4) |
| **event / venue** | — | — | Not planned |

> Compatibility rule: **if a documented method cannot be served with real data, return a well-formed, empty-but-valid response rather than a protocol error**, except where upstream itself returns an error.

#### 4.1.2 Wire-format fidelity

The adapter MUST reproduce Last.fm's response quirks, since real clients depend on them:

- XML envelope `<lfm status="ok">…</lfm>`; errors `<lfm status="failed"><error code="N">msg</error></lfm>`.
- JSON mirrors XML-to-JSON conversion: attributes under `@attr`, text nodes under `#text`, **single-element collections are objects rather than arrays**, numbers as strings in most fields. A per-method *shape table* + golden fixtures (§18) pin this down.
- `track.scrobble` response: `scrobbles: { @attr: {accepted, ignored}, scrobble: [ {artist, track, album, albumArtist, timestamp, ignoredMessage:{code,#text}} ] }`, with `corrected` attributes on corrected fields.
- Error codes (**⚠ verify** against the live table): `2` invalid service, `3` invalid method, `4` authentication failed, `5` invalid format, `6` invalid params, `7` invalid resource, `8` operation failed, `9` invalid session key, `10` invalid API key, `11` service offline, `13` invalid signature, `14` unauthorized token, `15` token expired, `16` temporary error, `26` suspended API key, `29` rate limit exceeded.
- Ignored-scrobble codes (`ignoredMessage`): `1` artist ignored, `2` track ignored, `3` timestamp too old, `4` timestamp too new, `5` daily limit exceeded (**⚠ verify** and make thresholds configurable).
- `format` and `callback` are excluded from signature calculation.
- Pagination envelope `@attr: {page, perPage, totalPages, total, user}`.

#### 4.1.3 API keys & signatures (important design decision)

Clients are hard-coded with *Last.fm's* `api_key` + secret. To be a drop-in server we need to verify their `api_sig`:

| Mode | Behaviour | Default |
|------|-----------|---------|
| **Own keys** | Users/developers register apps in the dashboard → we issue `api_key` + secret | ✅ always on |
| **Client-key registry** | Admin-importable table of *publicly known* `api_key → secret` pairs for popular open-source clients (these keys are public in client source code). Shipped as a community-maintained, signed data file (a plugin: `compat-client-keys`) | ✅ on |
| **Relaxed-signature mode** | For self-hosters: accept *any* `api_key`; skip `api_sig` verification **only for session-authenticated calls over HTTPS**; the `sk` remains the real credential | ❌ off (opt-in per instance; warn in admin UI) |

Rationale: the `sk` (session key) is the real secret; the shared secret mostly identifies app vendors. Relaxed mode is pragmatic for personal servers and MUST be clearly labelled as weaker.

Constant-time comparison for signatures; reject `format`-only replay without timestamp for write methods (log + metric, don't break clients).

#### 4.1.4 Scrobble acceptance rules (server side)

Servers don't judge "should this have been scrobbled", clients do — but the server enforces sanity:

- Reference client rule (documented for clients & used by our own sources): track length > 30 s; scrobble after `min(duration/2, 4 min)`.
- Batch ≤ 50 scrobbles per request.
- Timestamp window: reject `> now + 5 min` (code 4) and optionally `< now − 14 days` for 2.0 realtime path (code 3). **Import path (native/ListenBrainz `import`) has no age limit.**
- Daily limit: configurable (default off for self-host; on for public instances).
- Required fields: `artist`, `track`, `timestamp`; optional `album`, `albumArtist`, `trackNumber`, `mbid`, `duration`, `chosenByUser`, `context`, `streamId`.

### 4.2 Audioscrobbler 1.2 / GNU FM

Implement the classic 3-step flow:

1. **Handshake** `GET /scrobbler/?hs=true&p=1.2.1&c=<client>&v=<ver>&u=<user>&t=<ts>&a=<auth>[&api_key&sk]` → `OK\n<session>\n<np-url>\n<submit-url>\n`. Also support the Last.fm "2.0-session handshake" variant (`api_key` + `sk`) which some clients use.
2. **Now playing** `POST np-url` (`s,a,t,b,l,n,m`).
3. **Submit** `POST submit-url` with indexed fields (`a[0]`, `t[0]`, `i[0]`, `o[0]`, `r[0]`, `l[0]`, `b[0]`, `n[0]`, `m[0]`).

Responses: `OK`, `BADSESSION`, `FAILED <reason>`, `BADAUTH`, `BANNED`, `BADTIME`, `HARD FAILURE` semantics preserved; plain-text, `\n` terminated.

**Auth note:** `auth = md5(md5(password) + timestamp)`. We never store `md5(password)`; the "password" for AS 1.2 is the user's **app password** (§9.2). Handshake validates `md5(md5(app_password)+ts)` using the stored *app-password verifier*, a per-credential secret kept as an encrypted blob (separate from the login password hash) and revocable independently.

### 4.3 ListenBrainz-compatible API

| Endpoint | Pri |
|----------|-----|
| `POST /1/submit-listens` (`single`, `import`, `playing_now`) | P0 |
| `GET /1/validate-token` | P0 |
| `GET /1/user/{name}/listens`, `/listen-count`, `/playing-now` | P0 |
| `POST /1/delete-listen` | P0 |
| `POST /1/feedback/recording-feedback` (love/hate) | P1 |
| `GET /1/stats/user/{name}/*` (artists/releases/recordings/listening-activity) | P1 |
| `GET /1/user/{name}/services`, user search | P2 |

Auth header `Authorization: Token <token>`; tokens map to native **personal access tokens** with `scrobble` scope. `additional_info` is stored verbatim (JSONB) and normalized fields (MBIDs, ISRC, duration, `media_player`, `submission_client`) are promoted into first-class columns.

Payload size, per-listen size and listens-per-request limits are configuration values and MUST be documented in `/1/` error text (mirroring upstream behaviour).

### 4.4 Native API v1

- REST + JSON, OpenAPI 3.1, cursor pagination (`?cursor=&limit=`), RFC 3339 times, RFC 9457 problem+json errors.
- OpenAPI is generated from the handlers (`utoipa`) and served at `/api/v1/openapi.json`; Swagger UI lives at `/docs`, so the document cannot drift from the route table.
- Auth: session cookie (web), `Authorization: Bearer <session key|PAT|OAuth access token|API key>`; scoped. Native password login issues a revocable session key rather than a permanent PAT; `POST /api/v1/session/logout` revokes it.
- Account owners can list and revoke native/external sessions; legacy PATs created by earlier native logins can be revoked together.
- Per-account API keys (`rk_…`, hashed at rest, shown once) are minted at `POST /api/v1/users/{u}/api-keys`, listed/revoked by the owner, and accepted as Bearer tokens or `X-API-Key: <key>`. Scopes: `read`, `scrobble`, `social`, `*`.
- Resources: `/users`, `/users/{u}/listens`, `/users/{u}/loves`, `/users/{u}/stats/*`, `/users/{u}/friends`, `/entities/{type}/{id}`, `/search`, `/plugins`, `/destinations`, `/imports`, `/exports`, `/webhooks`.
- Realtime: `GET /api/v1/stream` (SSE) and `/api/v1/ws` for now-playing and friend feed.
- GraphQL is **not** in v1 (ADR-008); consider later as a plugin-provided surface.

---

## 5. Domain Model & Data Storage

### 5.1 Canonical entities

```
User ─< Listen >─ Recording ─> ReleaseGroup/Release ─> Artist
   │        │
   │        └─ raw_* strings preserved, never lost
   ├─< Love >─ Recording
   ├─< Tag application >─ (Artist | Release | Recording)
   ├─< Follow >─ User         (directed)
   └─ Friendship (mutual follow, derived or explicit)
```

- **Internal ID:** UUIDv7 for every entity.
- **External IDs** are stored in an `external_ids` table (`entity_id`, `scheme`, `value`, `provider`, `confidence`): `mbid`, `isrc`, `upc`, `tidal`, `qobuz`, `apple`, `itunes`, `deezer`, `spotify`, `wikidata`, `discogs`.
- **Raw preservation:** a listen stores the *as-submitted* artist/track/album strings **and** the resolved entity IDs. Re-resolution (better metadata later, user-edited corrections) never destroys the original.

### 5.2 Core tables (sketch)

```sql
CREATE TABLE listens (
  id            uuid        NOT NULL,            -- UUIDv7
  user_id       uuid        NOT NULL,
  listened_at   timestamptz NOT NULL,
  recording_id  uuid        NULL,                -- resolved (nullable until resolved)
  raw_artist    text        NOT NULL,
  raw_track     text        NOT NULL,
  raw_album     text        NULL,
  raw_album_artist text     NULL,
  duration_ms   integer     NULL,
  played_ms     integer     NULL,
  source        text        NOT NULL,            -- 'lastfm2','as12','listenbrainz','native','plugin:<id>'
  client        text        NULL,                -- user-agent / media_player
  additional    jsonb       NOT NULL DEFAULT '{}',
  dedupe_key    bytea       NOT NULL,            -- see §6.3
  visibility    smallint    NOT NULL DEFAULT 0,  -- inherits from user privacy; per-listen override
  created_at    timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (user_id, listened_at, id)
) PARTITION BY RANGE (listened_at);
CREATE UNIQUE INDEX ON listens (user_id, dedupe_key, listened_at);
CREATE INDEX ON listens (user_id, listened_at DESC);
CREATE INDEX ON listens (recording_id, listened_at DESC) WHERE recording_id IS NOT NULL;
```

Other tables: `users`, `credentials` (password hash, passkeys, app passwords), `sessions`, `api_clients` (key/secret/redirect URIs), `access_tokens`, `artists`, `release_groups`, `releases`, `recordings`, `external_ids`, `entity_aliases`, `loves`, `tags`, `tag_applications`, `follows`, `plugin_installs`, `plugin_config`, `plugin_kv`, `destinations`, `delivery_attempts`, `imports`, `exports`, `aggregates_*`, `audit_log`.

### 5.3 Scale-out path

| Scale | Storage |
|-------|---------|
| ≤ 10⁷ listens | Single Postgres; monthly partitions; materialised aggregates |
| 10⁷–10⁹ | Postgres + read replicas; aggregates in separate tables built by workers |
| > 10⁹ | Dual-write listen log to **ClickHouse** (`MergeTree` ordered by `(user_id, listened_at)`), stats served from ClickHouse; Postgres keeps identity/social |

Sharding key: `user_id` (all listen reads are per-user or per-recording aggregates).

---

## 6. Scrobble Ingest Pipeline

### 6.1 Stages

```
protocol adapter
   │  (Listen draft)
   ▼
[1 Validate] → [2 Normalize] → [3 Dedupe] → [4 Persist (durable)] → ACK to client
                                                 │
                                                 └─► bus: listen.accepted
                                                        │
                      ┌─────────────────────────────────┼────────────────────────────┐
                      ▼                                 ▼                            ▼
              [5 Resolve async]                 [6 Aggregate]                [7 Fan-out]
              (metadata plugins)                (stats workers)         (friends feed, realtime,
                      │                                                  destinations, webhooks)
                      ▼
              bus: listen.resolved → (re-aggregate, corrections returned in later reads)
```

- **ACK after durable persist only** (stage 4). Resolution is asynchronous so slow metadata providers never block clients.
- Last.fm clients expect `corrected` flags in the scrobble response; the sync path performs a *cheap, cache-only* correction lookup (local alias table, rules) with a strict 20 ms budget; full resolution follows async.

### 6.2 Hook points (synchronous, in-order, time-boxed)

| Hook | Plugin may… | Budget |
|------|-------------|--------|
| `listen.pre_validate` | reject (with code) | 10 ms |
| `listen.normalize` | transform fields (regex cleanup, "feat." parsing, remaster stripping) | 20 ms |
| `listen.pre_persist` | tag, drop, or flag (e.g., podcast filter, minimum-length filter) | 20 ms |

Failure policy per hook: `fail_open` (default; skip plugin on timeout/error) or `fail_closed` (reject). Plugins run under circuit breakers.

Asynchronous observers subscribe to bus events: `listen.accepted`, `listen.resolved`, `listen.deleted`, `nowplaying.updated`, `love.created`, `love.removed`, `follow.created`, `friend.accepted`, `import.completed`, etc.

### 6.3 Deduplication

`dedupe_key = sha256(user_id ‖ floor(listened_at/ 1s) ‖ norm(artist) ‖ norm(track))`

- Exact duplicates are **idempotent no-ops** and counted as *accepted* (never as errors) so retrying clients converge.
- Near-duplicates (same track within `duration/2` of an existing listen, different source) are **flagged** (`additional.dup_suspect = true`) and handled by a user setting: `keep`, `drop newest`, `merge sources`. Multi-device and "scrobbling to Resonance from both client and a source plugin" is the main case.

### 6.4 Normalization rules engine (core feature)

User- and instance-level ordered rules, evaluated at ingest and re-runnable retroactively:

```yaml
- name: strip-remaster
  match: { field: track, regex: '\s*[-(\[]\s*(\d{4}\s*)?(remaster(ed)?|mono|stereo)( \d{4})?[)\]]?$' , flags: i }
  action: { set: track, value: '' , replace_match: true }
- name: split-feat
  match: { field: artist, regex: '^(.+?)\s+(feat\.|ft\.)\s+(.+)$' }
  action: { set: artist, value: '$1', add_to: additional.featured_artists, from: '$3' }
```

Rules are editable via UI/API (Last.fm paywalls scrobble editing; we make this free) and shareable as rule packs (plugin type `rule-pack`).

### 6.5 Now Playing

- Stored in Redis/NATS KV with TTL = `max(track_duration, 5 min)`; replaced by newer np or by a scrobble of the same track.
- Optional `playing_now` history is *not* persisted unless the user enables "listening sessions".

### 6.6 Corrections & edits

- Per-listen edit/delete (native API + LB `delete-listen`).
- Entity-level merges (`artist A ≡ artist B`) recorded as aliases; aggregates recomputed incrementally via `entity.merged` event.

---

## 7. Plugin System

### 7.1 Design goals

1. **Lowest barrier possible:** a useful plugin is a manifest + one function.
2. **Safe by default:** untrusted plugins cannot read data or reach the network without declared, user-approved capabilities.
3. **Language-agnostic:** WASM SDKs (Rust, Go, TypeScript, Python via supported toolchains) + sidecar processes (any language).
4. **Stable contracts:** semver'd plugin API; host supports N−1 major versions.
5. **First-party = same API** as third-party (dogfooding), with trust differing only by signing.

### 7.2 Plugin tiers

| Tier | Name | Runtime | Use when | Trust |
|------|------|---------|----------|-------|
| **D** | Declarative | YAML/JSON interpreted by host (JSONPath mappers, URL templates, regex rules, webhook templates) | Simple REST metadata provider, webhook destination, rule packs | Safe by construction |
| **W** | Sandboxed WASM | WASI/WASM module via a host runtime (candidate: **Extism** on wazero; **⚠ verify** component-model maturity — ADR-004) | Community logic with custom code | Sandboxed; capabilities via host functions |
| **S** | Sidecar | Separate process/container speaking gRPC/Connect or HTTP+JSON over unix socket or mTLS TCP | Heavy deps (ML recommenders), existing services, languages w/o WASM support | Operator-trusted; token-authenticated |
| **N** | Native (compiled-in) | Go interface, same binary | First-party perf-critical (e.g., MusicBrainz provider, protocol adapters) | Fully trusted |

All tiers implement the same **capability interfaces** (§7.4). The host picks the transport; plugin authors implement the interface.

### 7.3 Manifest (`plugin.toml`)

```toml
[plugin]
id            = "dev.resonance.metadata.tidal"
name          = "TIDAL Metadata"
version       = "1.2.0"
api_version   = "1"            # host plugin-API major
license       = "Apache-2.0"
authors       = ["…"]
homepage      = "https://…"
tier          = "wasm"         # declarative | wasm | sidecar | native
entry         = "tidal.wasm"

[[provides]]
capability    = "metadata.provider"
entity_types  = ["artist", "release", "recording"]
identifiers   = ["isrc", "upc", "tidal"]
languages     = ["*"]

[[provides]]
capability    = "ui.widget"
slot          = "track.actions"

[permissions]
network       = ["openapi.tidal.com", "auth.tidal.com"]   # egress allow-list (SSRF-safe)
kv            = true                                      # private key-value namespace
secrets       = ["client_id", "client_secret"]            # declared config secrets
user_data     = []                                        # e.g. ["listens:read", "loves:write"] — user must consent
events        = []                                        # bus topics it may subscribe to

[limits]
rps           = 5
timeout_ms    = 3000
memory_mb     = 64
concurrency   = 8

[cache_policy]                 # drives §8.3
ttl_seconds        = 86400
store_metadata     = false     # provider ToS: store IDs only
attribution        = "Data from TIDAL"

[config.schema]                # JSON Schema → auto-generated settings UI
file = "config.schema.json"
```

### 7.4 Capability interfaces

Defined in protobuf (`resonance.plugin.v1`). Excerpt:

```proto
service MetadataProvider {
  rpc Describe(Empty)                      returns (ProviderInfo);          // supported ids, rate limits, regions
  rpc Search(SearchRequest)                returns (SearchResponse);        // type, query, limit, region
  rpc Get(GetRequest)                      returns (Entity);                // by provider-native id
  rpc Lookup(LookupRequest)                returns (LookupResponse);        // by external id (isrc/upc/mbid)
  rpc Resolve(ResolveRequest)              returns (ResolveResponse);       // raw artist/track/album → candidates + confidence
}

service Source      { rpc Start(SourceConfig) returns (stream ListenDraft); }          // polling or push
service Destination { rpc Deliver(DeliverRequest) returns (DeliverResponse);           // listens/loves; idempotency-key aware
                      rpc Capabilities(Empty) returns (DestinationCaps); }
service Importer    { rpc Parse(stream ImportChunk) returns (stream ListenDraft); }
service Exporter    { rpc Render(ExportRequest) returns (stream ExportChunk); }
service Recommender { rpc Recommend(RecRequest) returns (RecResponse); }
service Hook        { rpc Invoke(HookRequest) returns (HookResponse); }               // §6.2
service StatsWidget { rpc Compute(StatsRequest) returns (StatsResponse); }
service UiExtension { rpc Describe(Empty) returns (UiManifest); }                      // slots, schemas
```

Capability catalogue:

| Capability | Examples |
|------------|----------|
| `metadata.provider` | MusicBrainz, TIDAL, Qobuz, Apple Music, iTunes, Deezer, Discogs, Wikidata |
| `metadata.cover` | Cover Art Archive, provider art |
| `source.poll` / `source.push` | Spotify recently-played, Apple Music recently-played, Navidrome/Jellyfin/Plex webhooks, MPD, Subsonic |
| `destination` | Last.fm, Libre.fm, ListenBrainz, Maloja, Discord presence, webhooks, Home Assistant |
| `importer` / `exporter` | Last.fm backup, ListenBrainz JSON, Spotify extended history, CSV |
| `hook.*` | normalization, filters |
| `recommender` | co-listening CF, embedding-based, ListenBrainz-data-based |
| `similarity` | feeds `artist.getSimilar` / `track.getSimilar` |
| `stats.widget` | listening clock, streaks, obscurity score |
| `ui.widget` / `ui.page` | dashboard widgets, profile tabs, settings panels |
| `api.extension` | mount routes under `/x/<plugin-id>/…` |
| `auth.provider` | OIDC (Keycloak, Authentik, Google, GitHub) |
| `notifier` | email, Matrix, ntfy, Discord |

### 7.5 Host functions (WASM tier)

`http.fetch` (allow-listed, size/time bounded, host handles TLS & caching headers), `kv.get/set/delete/list`, `secret.get`, `log`, `metrics.counter/histogram`, `clock.now`, `bus.publish` (declared topics only), `crypto.hmac/sha256/jwt_sign(es256)` (needed for e.g. Apple Music developer tokens without exposing private keys to plugin memory), `rand`.

### 7.6 Lifecycle & operations

```
discovered → installed → (permissions reviewed) → configured → enabled ⇄ disabled → uninstalled
                                         ↘ crashed → auto-restart with backoff → quarantined
```

- Hot enable/disable without server restart; versioned upgrades with rollback.
- Per-plugin **resource governor**: CPU/memory/time/concurrency/rps; **circuit breaker** (open after N failures; half-open probe).
- Per-plugin **structured logs and metrics** automatically labelled with `plugin_id`.
- Config split: **instance-level** (admin) vs **user-level** (per-user credentials, e.g., user's own TIDAL OAuth token). Secrets encrypted at rest (envelope encryption; master key via env/KMS/age).
- **Registry:** Git-based index (`resonance-plugins` repo) with signed releases (sigstore/cosign). Admin UI can install from registry, URL, or local file. Unsigned plugins require an explicit admin override.
- **Compatibility:** `api_version` gates loading; deprecations announced ≥ 2 minor releases ahead.

### 7.7 Frontend extension model

- **Slots** defined by the web UI: `dashboard.widget`, `profile.tab`, `track.actions`, `artist.sidebar`, `settings.panel`, `feed.item`, `admin.panel`.
- Two mechanisms: (a) **declarative widgets** (JSON describing a chart/table/list bound to a plugin-provided data endpoint); (b) **sandboxed iframe** pages communicating through a `postMessage` SDK (`resonance-ui-sdk`) with no direct DOM access and a CSP that blocks arbitrary egress.
- Theming via CSS variables.

### 7.8 Developer experience

- `resonance plugin new <type> --lang rust|go|ts|py` scaffolds manifest, interface stubs, tests and CI.
- `resonance plugin dev` runs a local host with hot reload and a request inspector.
- **Conformance suite** per capability (e.g., metadata provider must handle ISRC lookup, pagination, rate-limit errors, empty results).
- Published SDKs: Go, Rust, TypeScript, Python; a typed OpenAPI for sidecars.
- Docs: "Write a provider in 15 minutes" tutorial; cookbook of declarative examples.

### 7.9 Declarative example (zero code)

```yaml
# plugin.yaml — a generic REST metadata provider
id: community.metadata.deezer
tier: declarative
provides: [{ capability: metadata.provider, entity_types: [artist, recording] }]
permissions: { network: [api.deezer.com] }
limits: { rps: 10 }
endpoints:
  search_recording:
    request: { method: GET, url: "https://api.deezer.com/search?q=artist:\"{{artist}}\" track:\"{{track}}\"&limit={{limit}}" }
    map:
      items: "$.data[*]"
      fields:
        title:        "$.title"
        artist:       "$.artist.name"
        album:        "$.album.title"
        duration_ms:  { path: "$.duration", multiply: 1000 }
        isrc:         "$.isrc"
        cover_url:    "$.album.cover_xl"
        external_id:  { scheme: deezer, path: "$.id" }
```

---

## 8. Metadata Providers

### 8.1 Provider chain

```
Resolve(raw) ─► local alias/cache ─► ordered providers (per-instance + per-user prefs)
                                       │
                                       ├─ exact-id lookup first (MBID, ISRC, UPC)
                                       ├─ fuzzy search w/ confidence scoring
                                       └─ merge (field-level, priority + confidence + freshness)
```

- **Identity backbone:** MusicBrainz IDs where possible; **ISRC / UPC** to bridge streaming catalogs (Qobuz tracks carry ISRC; Apple and TIDAL catalog APIs support ISRC lookups — **⚠ verify** exact filter syntax per provider).
- **Confidence scoring:** normalized-string similarity (artist + title + album), duration delta (±3 s), release year, track number. Threshold below which the listen stays unresolved (never mis-attributed).
- **Merge policy** is explicit per field: e.g., `title`: MB > provider; `cover`: highest resolution allowed by license; `genres`: union with provenance; `popularity`: provider-specific, never mixed.
- Every field carries **provenance** (`provider`, `fetched_at`, `license`, `attribution`).

### 8.2 Normalized metadata model (provider output)

```json
{
  "type": "recording",
  "ids": { "isrc": "USRC17607839", "tidal": "123456", "mbid": null },
  "title": "…", "version": "Remastered 2011",
  "artists": [{ "name": "…", "ids": { "tidal": "…" }, "role": "main" }],
  "release": { "title": "…", "year": 2011, "upc": "…", "track_no": 3, "disc_no": 1 },
  "duration_ms": 215000,
  "explicit": false,
  "images": [{ "url": "…", "w": 1280, "h": 1280, "license": "provider-tos" }],
  "genres": ["…"],
  "audio_quality": { "max": "FLAC 24/96" },          // Tidal/Qobuz-specific, optional
  "availability": { "regions": ["US","FR"] },
  "provenance": { "provider": "tidal", "fetched_at": "…", "attribution": "Data from TIDAL" }
}
```

### 8.3 Caching & licensing

- Each provider declares `cache_policy` (§7.3). The host enforces TTLs and `store_metadata=false` (IDs + short-lived cache only) so we don't violate provider ToS.
- HTTP caching headers are honoured by `http.fetch`.
- UI shows required attribution automatically.
- Provider results never leak across instances unless their license permits (federation, §11.10).

### 8.4 Reliability

- Per-provider rate limiter (token bucket) + request coalescing (single-flight per entity).
- Circuit breaker + fallback to next provider; negative caching for "not found" (short TTL).
- Provider health in admin UI; automatic degraded-mode banner.

### 8.5 Provider-specific notes

**MusicBrainz (first-party, native)** — canonical IDs, aliases, relationships, genres; descriptive User-Agent; ≈1 req/s on the public server → recommend a **local mirror** (docker image) or the MB-derived dataset for busy instances.

**TIDAL** — Use the official developer platform (JSON:API at `openapi.tidal.com/v2`). Catalog metadata via client-credentials; user features (library, favorites, playlist export) via user OAuth in a *separate, optional* capability (`destination.playlist`). Implementation MUST follow TIDAL's developer terms (quota, attribution, no content redistribution).

**Qobuz** — The official REST API (v0.2) is **partner-only** (apply to Qobuz for `app_id`/`app_secret`). Plugin:
- ships **disabled**; operator supplies credentials;
- uses catalog search / album / artist / track metadata only (no streaming-URL endpoints — we never touch audio);
- MUST NOT embed or auto-extract app secrets from Qobuz web/desktop clients.

**Apple Music** — Developer token (JWT ES256) generated by the host's `crypto.jwt_sign` capability from an operator-supplied Media Services key (the private key stays in the host's secret store, never in plugin memory); storefront-aware (user setting). Optional user-level Music-User-Token enables "recently played" **source** and library features. Expect intermittent 401/500 behaviours reported by developers → aggressive retry-with-backoff, circuit breaker, degrade to iTunes Search.

**iTunes Search / Deezer** — zero-config fallback providers for covers, previews' metadata and ISRC lookups where permitted. Shipped enabled by default as *low-priority* providers.

**Discogs / Wikidata / Wikipedia** — enrichment: bios, labels, credits, links (open licenses preferred).

### 8.6 Public Metadata API (our own)

Because users asked for a *public metadata API* built from these providers, Resonance exposes it natively:

```
GET /api/v1/metadata/search?type=recording&q=…&providers=mb,tidal
GET /api/v1/metadata/lookup?isrc=…                 # merged view, provenance included
GET /api/v1/metadata/{type}/{id}
GET /api/v1/metadata/providers                      # capabilities, health
```

- Honours each provider's license: responses omit fields a provider forbids redistributing, and carry attribution.
- Public + per-key rate limits; API-key optional for low volume.
- Cacheable with `ETag`/`Cache-Control`.
- **⚠ Legal check required** before offering a *public* proxy of TIDAL/Qobuz/Apple data to third parties; default for such providers is **instance-internal only** unless the provider terms allow redistribution (ADR-011).

---

## 9. Accounts, Auth, Privacy

### 9.1 Accounts

- Registration modes: open, invite-only, admin-approved, SSO-only, closed (single-user).
- Login: email/username + password (Argon2id), **passkeys (WebAuthn)**, OIDC providers (via `auth.provider` plugins), TOTP 2FA.
- Profile: username (immutable-ish, case-insensitive unique, Last.fm-compatible charset), display name, avatar, bio, country (for `geo.*`), timezone, links.
- Roles: `user`, `moderator`, `admin`; instance owner.
- Self-service username, profile, and privacy updates are available through the settings UI. Password changes require the current password and revoke existing sessions and access tokens.
- Users can permanently delete listening, social, credential, or integration data independently. Every deletion requires the current password and explicit confirmation; full account deletion additionally requires the exact username and is blocked for the last active administrator.
- Admins can suspend and reactivate accounts. Suspension prevents authentication; administrators cannot suspend themselves or the last active administrator, and this UI does not delete other users.

### 9.2 Credentials & tokens

| Credential | Used by | Storage | Notes |
|------------|---------|---------|-------|
| Login password | Web UI, native auth | Argon2id hash | Never used for AS 1.2 |
| **App password** | AS 1.2 handshake, `auth.getMobileSession` (optional), GNU FM clients | Encrypted verifier, revocable, multiple per user, labelled | Solves `md5(md5(pw)+ts)` |
| **Session key (`sk`)** | Last.fm 2.0 authenticated calls | SHA-256 hash only; shown once | Infinite lifetime by default (compat), revocable; optional expiry policy per instance |
| **Auth token** (`auth.getToken`) | Web/desktop auth flows | Short-lived (60 min), single-use | |
| **PAT / ListenBrainz token** | ListenBrainz API, native API | SHA-256 hash; scopes | One-click "copy for client X" templates |
| **OAuth2 access/refresh** | Third-party apps | Hash; rotation | Authorization Code + PKCE; scopes `scrobble`, `read:listens`, `write:loves`, `social`, … |

`auth.getMobileSession` (plaintext password over HTTPS POST): **supported for compatibility** but accepts either the login password or an app password; instances may restrict to app-passwords only. Strict rate limit and lockout on failures.

### 9.3 Privacy model

Per-user, per-field visibility: `public | followers | friends | private`.

| Item | Default |
|------|---------|
| Profile | public |
| Listening history (recent tracks) | public (configurable) |
| Now playing | friends |
| Loves | public |
| Stats/charts | public |
| Friend list | friends |
| Per-listen override ("private scrobble") | supported |
| **Private session mode** (pause public visibility temporarily; scrobbles still stored) | supported |

Also: block list, follow-request approval, search-visibility opt-out, data export (§12), **account deletion with real deletion + tombstones for derived aggregates**, GDPR/CCPA tooling, audit log of plugin data access.

---

## 10. Social / Friends

### 10.1 Graph

- **Follow** (directed) and **Friend** (mutual, with request/accept) both supported; `user.getFriends` (Last.fm semantics) returns mutual friends.
- Private accounts require follow approval. Block = hard sever.
- Pluggable graph import (e.g., "import friends from Last.fm/ListenBrainz by username").

### 10.2 Core social features (v1)

- **Friend feed**: recent scrobbles, loves, milestones (e.g., 10 000th scrobble), new-artist discoveries.
- **Now playing** of friends (realtime, privacy-aware).
- **Taste compatibility** (`tasteometer.compare` + native): Jaccard/cosine on artist/tag vectors weighted by play counts; shared artists/tracks.
- **Compare views**: you vs friend, top shared artists, "who listened first".
- **Notifications**: follow, friend accept, love-on-your-scrobble, milestone (via `notifier` plugins and in-app).

### 10.3 Friends-unlocked features (reserved)

The friends graph is designed as a **platform primitive** so later features slot in without schema changes: group charts, blends, shared sessions, collaborative playlists, leaderboards, challenges, listen-along, etc. (§11.9 lists candidates; user-specified features to be added here.)

---

## 11. Features Beyond Last.fm (proposed)

> "Suggestive features" — proposals informed by Last.fm gaps, ListenBrainz, Maloja, and the self-hosting community. Each is intended as an **optional plugin** unless marked *core*.

### 11.1 Scrobble hygiene *(core + plugins)*

- Free, retroactive **metadata editing & rules engine** (§6.4), bulk edit, merge artists/tracks, undo history.
- Smart duplicate handling across devices.
- **Provenance:** every listen records client, device, source plugin, and original payload hash for debugging.
- **"Scrobble anything":** local files, DJ software, web players (browser extension), Subsonic/Navidrome/Jellyfin/Plex/MPD, car head units (via AS 1.2).

### 11.2 Multi-destination forwarding *(plugin: `destination`)*

One client → Resonance → fan-out to Last.fm, Libre.fm, ListenBrainz, Maloja, etc., with per-destination filters (e.g., "don't send to Last.fm if private"), retries, DLQ and status dashboard. Replaces tools like multi-scrobblers. (§12.3)

### 11.3 Stats & visualisation *(plugins on `stats.widget`)*

- Listening clock (hour × weekday heatmap), streak tracker, calendar heatmap, genre drift over time.
- **Year-in-review ("Wrapped")** for any period, generated as shareable image/page.
- Obscurity/mainstream score, discovery rate (new artists/month), "gone cold" artists, **"on this day"**.
- Listening sessions detection (gap-based) with session stats.
- Duration-weighted stats (time listened, not just play counts) when `duration` known.

### 11.4 Recommendations & discovery *(plugins on `recommender`, `similarity`)*

- Item-item co-listening from instance data (opt-in), ListenBrainz-dataset-powered similarity, content-based using MB tags/genres, embedding-based sidecar (ML).
- "Fresh releases from artists you play" via provider release feeds.
- Explainable results ("because you played X and Y").

### 11.5 Playlist & library bridges *(plugins)*

- Export **loved tracks / top tracks / generated playlists** to TIDAL / Qobuz / Apple Music (user OAuth) via ISRC matching, with match report.
- Import playlists from services to seed taste data.

### 11.6 Realtime & presence *(plugins)*

- Discord Rich Presence/webhook, Matrix, Home Assistant, OBS overlay (browser source), Slack status.
- Public "now playing" embed widgets (SVG/PNG/HTML) for READMEs and sites.

### 11.7 Developer platform *(core)*

- OAuth2 apps, webhooks (signed, retry), PATs, OpenAPI, SDKs, sandbox instance, **record/replay** of API traffic for client developers.

### 11.8 Data portability *(core)*

- One-click full export (JSONL + CSV + ListenBrainz format + Last.fm-style JSON), scheduled backups to S3, **continuous import sync** (pull from Last.fm/ListenBrainz on schedule to keep a mirror).

### 11.9 Friends-unlocked ideas *(awaiting product input)*

- Group/blend charts and playlists; shared listening sessions ("listen-along" with synced now-playing).
- Weekly friend digest; leaderboards and challenges (streaks, discovery, genre quests).
- Taste "matchmaking" suggestions; recommendation sharing ("send track to friend" + inbox).
- Group year-in-review.
- *(Placeholder: add your additional friends-unlocked features here.)*

### 11.10 Federation *(experimental plugin, later)*

Cross-instance following and feed via ActivityPub (custom vocabulary for `Listen`/`Love`) so friends can live on different servers; strict privacy defaults; metadata license filtering applies (§8.3). High complexity → Phase 4+ (ADR-012).

### 11.11 Accessibility & i18n *(core)*

WCAG 2.2 AA UI, full i18n (ICU), RTL support, timezone-correct charts.

---

## 12. Import / Export / Outbound Forwarding

### 12.1 Importers (plugins)

| Source | Format | Notes |
|--------|--------|-------|
| Last.fm | API paging via `user.getRecentTracks` (incremental, resumable) + user-uploaded JSON/CSV | Respect upstream rate limits; checkpoint per page |
| Libre.fm / GNU FM | API / export | |
| ListenBrainz | API + JSON/JSONL export | |
| Spotify | Extended Streaming History JSON | Filter by min play time; map `ms_played`; URIs → external IDs |
| Apple Music | Privacy-data export (play-activity CSV) | |
| Generic | CSV/TSV with column mapping UI | |
| Maloja, Navidrome, Jellyfin, Plex | Native exports/DB | |

Import properties: **idempotent** (dedupe key), **resumable**, **dry-run preview**, per-import **rule application**, progress via SSE, error report downloadable.

### 12.2 Exporters

JSONL (native, lossless incl. raw + resolved), CSV, ListenBrainz-format JSON, Last.fm-style JSON, scheduled backups.

### 12.3 Outbound destinations

```
listen.accepted ─► destination router ─► per-destination queue ─► Destination plugin
                       │                       │
              filters (privacy, rules,         └─ retry (exp. backoff + jitter, ≤ 14 days) → DLQ → manual replay
              source allow/deny, min-length)
```

- Idempotent delivery (idempotency key = `listen.id + destination.id`).
- Batched delivery honours destination limits (e.g., Last.fm 50/batch).
- Per-destination session handling & re-auth prompts when credentials break.
- Backfill: "send my history from date X to destination Y".

---

## 13. Stats & Aggregation

- **Incremental aggregates** maintained by workers from the event stream; tables keyed by `(user_id, period_bucket, entity_id)`:
  - `plays_by_day`, `plays_by_week`, `plays_by_month`, entity-level top-N materialisations per standard Last.fm period (7d/1m/3m/6m/12m/overall), weekly chart lists (Monday-aligned, UTC/TZ-aware).
- **Late-arriving data** (imports/re-resolution) → `period.invalidated` events → targeted recompute.
- **Instance-wide charts** (`chart.*`, `geo.*`): daily rollups with privacy filter (public + opted-in users only).
- All aggregates are **rebuildable** from the listen log (`resonance admin rebuild-stats`).
- Cache with ETag; stale-while-revalidate for expensive endpoints.

---

## 14. Realtime

- Transport: SSE (default), WebSocket (optional). Topics: `nowplaying:<id>`, `feed:<id>`, `import:<id>`, `plugin:<id>`.
- Native SSE requires authentication and one exact feed or now-playing topic; feed visibility uses history privacy and now-playing visibility uses now-playing privacy. Visibility is re-checked before forwarding each event.
- Fan-out through NATS/Redis; per-connection backpressure & coalescing (latest-wins for now-playing).
- Presence TTL aligned with §6.5.

---

## 15. Security & Abuse Prevention

| Area | Requirement |
|------|-------------|
| Transport | TLS 1.2+ required for credential-bearing calls (`getMobileSession` MUST refuse HTTP); HSTS; legacy HTTP-only AS 1.2 clients supported only if the operator enables an explicit "legacy HTTP" listener (loud warning, no password-based auth on it except app passwords) |
| Passwords | Argon2id; breach-password check (k-anonymity); lockout/backoff |
| Signatures | Constant-time compares; replay window logging |
| Rate limiting | Layered: IP, API key, user, method class (read/write); `29 Rate limit exceeded` on 2.0, `FAILED` on 1.2; adaptive limits for imports |
| Abuse | Scrobble-spam heuristics (impossible timestamps, > N plays/hour, bot patterns), moderator tools, shadow-ban, report flow |
| Input | Strict UTF-8 validation, length caps, control-character stripping, JSON depth caps (LB `additional_info`) |
| SSRF/egress | All outbound traffic (plugins, webhooks, imports) via a hardened egress proxy with allow-lists, DNS-rebinding protection, private-range blocking |
| Plugins | Capability-based permissions, resource governors, signed releases, audit log of data access, per-user consent for `user_data` scopes |
| Secrets | Envelope encryption, key rotation, no secrets in logs/telemetry; plugin secrets only via host functions |
| Web | CSP, SameSite cookies, CSRF tokens, SRI, iframe sandbox for UI plugins |
| Compliance | GDPR export/delete, data-processing docs for public instances, cookie-less analytics by default |
| Supply chain | SBOM, dependency scanning, reproducible builds, sigstore signing |
| Disclosure | `SECURITY.md`, coordinated disclosure policy |

---

## 16. Deployment Profiles & Scalability

| Profile | Components | Target |
|---------|------------|--------|
| **Solo** | One binary, embedded NATS, SQLite *or* Postgres, in-process cache | Single user/family, Raspberry Pi |
| **Community** | `docker compose`: app (all-in-one or split), Postgres, Valkey, optional MB mirror | ≤ 10⁴ users |
| **Public / HA** | Kubernetes (Helm chart): gateway, ingest, workers, plugin hosts, Postgres HA (+ read replicas), NATS cluster, Valkey cluster, optional ClickHouse | 10⁵–10⁶ users |

- SQLite mode is a *supported single-user profile* with the same migrations model (feature parity except ClickHouse and multi-node).
- **Zero-downtime upgrades**: expand/contract migrations, plugin API versioning, blue/green for hosts.
- Backpressure: bounded ingest queue, 429/`16 temporary error` shedding with `Retry-After`; clients retry per protocol (Last.fm clients cache & retry).
- **Capacity model** (to validate): 1 listen ≈ 400–600 B row (+index); 10⁹ listens ≈ 0.5–1 TB in Postgres before compression; ClickHouse ≈ 5–10× smaller.

---

## 17. Observability & Operations

- OpenTelemetry traces across adapter → ingest → resolver → plugin calls (`plugin_id` span attr).
- Prometheus metrics: ingest latency/throughput, ACK p99, dedupe ratio, resolution rate (% listens resolved to MBID), provider latency/error rates, destination lag, DLQ depth, plugin circuit state.
- Structured JSON logs with request-ID; redaction for secrets and passwords.
- Admin UI: health, queues, providers, plugins, destination failures, abuse reports, backfill jobs, rebuild jobs.
- CLI: `resonance admin {migrate,rebuild-stats,reindex,re-resolve,export,import,plugin}`.
- Runbooks and SLO docs in `docs/ops/`.

---

## 18. Testing & Conformance

1. **Protocol golden tests:** recorded request/response pairs from real Last.fm (XML + JSON), ListenBrainz and AS 1.2 servers → byte-level shape comparison (field names, nesting, string-vs-number typing, single-vs-array quirks).
2. **Client compatibility matrix** (automated where possible via headless runs/mocks): Last.fm desktop scrobbler, VLC, Audacious, mpdscribble, Navidrome, Jellyfin plugin, Plex, Web Scrobbler (browser ext.), Pano Scrobbler, Simple Scrobbler, Rhythmbox, Clementine/Strawberry, foobar2000 (foo_scrobble), MusicBee, Kodi, beets plugins, pylast / liblastfm / rustfm-scroble-style libraries. Publish the matrix.
3. **Property-based tests** for normalization, dedupe, period bucketing.
4. **Plugin conformance suites** per capability; fuzz host functions.
5. **Load tests** (k6/vegeta): scrobble storm, import storm, hot-user reads.
6. **Chaos tests:** kill ingest mid-batch, partition the bus, corrupt provider responses; verify "no lost, no duplicated scrobbles".
7. **Security tests:** SAST/DAST, signature fuzzing, SSRF suite, sandbox-escape tests.

---

## 19. Repository Layout, Licensing, Governance

```
resonance/
├─ cmd/resonance/              # single binary entrypoint (all-in-one or service mode)
├─ core/
│  ├─ gateway/  accounts/  ingest/  resolver/  store/  stats/  social/  realtime/  delivery/
│  ├─ pluginhost/              # runtimes: declarative, wasm, sidecar, native
│  └─ eventbus/
├─ adapters/                   # lastfm2/  as12/  listenbrainz/  native/
├─ plugins/                    # first-party plugins (same API as third-party)
│  ├─ metadata-musicbrainz/ metadata-tidal/ metadata-qobuz/ metadata-apple/ metadata-itunes/ metadata-deezer/
│  ├─ destination-lastfm/ destination-listenbrainz/ destination-librefm/ destination-webhook/
│  ├─ source-spotify/ source-navidrome/ source-jellyfin/ source-plex/ source-mpd/
│  ├─ importer-*/ exporter-*/  recommender-*/  stats-*/  notifier-*/
├─ api/                        # OpenAPI, protobuf, JSON Schemas (source of truth)
├─ sdk/                        # go/ rust/ ts/ python/ ui/
├─ web/                        # SPA + SSR
├─ deploy/                     # docker, compose, helm, terraform examples
├─ docs/                       # user, ops, plugin-dev, protocol notes, ADRs
└─ tests/                      # golden fixtures, conformance, load
```

- **Licensing (proposal):** core server **AGPL-3.0** (keeps hosted forks open, aligns with Libre.fm/ListenBrainz ecosystem); **SDKs, plugin API definitions & schemas Apache-2.0/MIT** so plugin authors may choose any license; documentation CC-BY-SA.
- **Trademark/naming:** do not use "Last.fm" as product branding; use "compatible with the Last.fm API" language and follow brand guidelines.
- **Governance:** RFC process for protocol/plugin-API changes; ADRs in-repo; CODEOWNERS per area; plugin registry curation guidelines; code of conduct; semantic versioning for core & plugin API separately.
- **Contributor ergonomics:** `make dev` boots full stack with seeded data, fake Last.fm client, and a mock metadata provider.

---

## 20. Roadmap

| Phase | Theme | Deliverables |
|-------|-------|--------------|
| **M0 – Foundations** (≈ 6–8 wks) | Skeleton | Repo, CI, accounts (password + sessions + PATs), Postgres schema, event bus, ingest pipeline w/ dedupe, **Last.fm 2.0 write path** (`auth.*`, `track.scrobble`, `updateNowPlaying`, `love/unlove`), AS 1.2, ListenBrainz `submit-listens`, minimal web UI (recent tracks), conformance harness v0 |
| **M1 – Plugin core** | Extensibility | Plugin host (declarative + native + sidecar), manifest, SDK Go/TS, MusicBrainz + iTunes/Deezer providers, resolver with confidence scoring, rules engine, WASM tier alpha |
| **M2 – Read parity & stats** | Last.fm parity | `user.*`, `artist.*`, `album.*`, `track.*` reads, charts, weekly lists, tags, library; aggregate workers; profile pages; native API v1 + OpenAPI |
| **M3 – Portability & forwarding** | Switch-over | Importers (Last.fm, ListenBrainz, Spotify), exporters, destinations (Last.fm, Libre.fm, ListenBrainz, webhook), DLQ/replay, backfill |
| **M4 – Social** | Friends | Follow/friend graph, privacy model, feed, realtime now-playing, taste compare, notifications, OAuth2 apps |
| **M5 – Streaming catalogs** | Providers | TIDAL, Qobuz (partner creds), Apple Music plugins; playlist bridges; public metadata API w/ license enforcement |
| **M6 – Intelligence** | Discovery | Similarity + recommenders, year-in-review, advanced stats widgets, UI plugin SDK |
| **M7 – Scale & federation** | Distributed | ClickHouse profile, Helm/HA, federation (experimental), plugin registry + signing |

---

## 21. Open Questions & ADR Backlog

| ID | Question | Leaning |
|----|----------|---------|
| ADR-001 | Core language: Go vs Rust | Go (contributors), Rust for WASM plugins/perf-critical libs |
| ADR-002 | Postgres-only vs Postgres+ClickHouse default | Postgres default; ClickHouse optional |
| ADR-003 | Event bus: embedded NATS vs Kafka-compatible | NATS JetStream |
| ADR-004 | WASM runtime & component model maturity (Extism/wazero vs wasmtime) | Prototype both in M1 |
| ADR-005 | Relaxed-signature mode default | Off; client-key registry on |
| ADR-006 | `sk` lifetime: infinite (compat) vs expiring | Infinite default; per-instance policy |
| ADR-007 | Public instance policy for plaintext-password `getMobileSession` | Allowed over HTTPS; app-passwords recommended |
| ADR-008 | GraphQL surface | Defer; plugin-provided |
| ADR-009 | Replicating Last.fm tag/similarity data | Use own/MB/CF data, never scrape Last.fm |
| ADR-010 | Daily scrobble caps & age windows defaults | Off for self-host profile |
| ADR-011 | Redistributing streaming-provider metadata via public API | Instance-internal by default; per-provider legal review |
| ADR-012 | Federation protocol (ActivityPub profile vs custom) | Decide after M4 |
| ADR-013 | License: AGPL-3.0 vs GPL-3.0/MPL | AGPL core, permissive SDK |
| ADR-014 | MBID-first vs string-first identity | MBID-first with raw preservation |

**Questions for you (product owner):**

1. Which **friends-unlocked features** do you want first (§11.9)? Are friends instance-local only at launch?
2. Target audience: personal/small-community self-host, or a **public hosted service**? (Changes abuse, legal, and scale priorities.)
3. Are you comfortable with the **Qobuz partner-credentials** and **Apple developer-key** requirements, or should those providers be "bring-your-own-key" only?
4. Preferred implementation language and your team's skills (affects ADR-001/004).
5. Should the web UI be part of the core repo, or a separate, replaceable client?
6. Monetisation/hosting plans (affects license choice).

---

## 22. Sources

Research used while drafting (accessed Nov 2026):

- Last.fm Scrobbling 2.0 — https://www.last.fm/api/scrobbling
- Last.fm Authentication spec — https://www.last.fm/api/authspec · Mobile auth — https://www.last.fm/api/mobileauth
- Last.fm API method wrappers (method inventory) — https://github.com/csharpru/lastfm-go · https://www.npmjs.com/package/lastfmapi
- ListenBrainz core API — https://listenbrainz.readthedocs.io/en/latest/users/api/core.html
- ListenBrainz submission JSON — https://listenbrainz.readthedocs.io/en/latest/users/json.html
- ListenBrainz Last.fm-compatible API — https://listenbrainz.readthedocs.io/en/latest/users/api-compat.html
- Maloja (GNU FM / LB / AS 1.2 compat reference) — https://github.com/krateng/maloja/blob/master/API.md
- Libre.fm client compatibility notes — https://github.com/tiliado/nuvolaruntime/issues/17
- TIDAL developer platform — https://developer.tidal.com/documentation/api-sdk/api-sdk-overview · https://tidal-music.github.io/tidal-api-reference/
- Qobuz API (partner-only) — https://github.com/api-evangelist/qobuz (OpenAPI summary) · Terms: http://static.qobuz.com/apps/api/QobuzAPI-TermsofUse.pdf
- Apple Music API — https://developer.apple.com/documentation/applemusicapi

> **Before implementation:** re-verify every **⚠ verify** item (error-code tables, deprecated methods, provider rate limits/terms, ISRC filter syntax, WASM component-model status) against live documentation and capture results as golden fixtures.