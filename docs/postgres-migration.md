# PostgreSQL migration plan (Community/Public profile)

Status: **core port landed** on branch `migrate-postgres`, 2026-11-30.
The DAL, server, session store, sync, and CLI now run on `sqlx::Any`
(shared `$N` query set); Postgres DDL lives in
`crates/resonance-db/migrations/postgres/`; `admin import-sqlite`,
`--database-url`/`DATABASE_URL`, the compose community profile, and a
Postgres CI job are in place. SQLite remains fully green (same SQL
strings the Postgres profile runs). Still open before a production
cutover: run the suite against a live Postgres (CI job added; no local
PG was available here), adopt range partitioning for `listens`, perf/load
validation, and the remaining hardening in the rollout section below.
Companion decision: [ADR-015](DECISIONS.md#adr-015--storage-postgresql-19-for-communitypublic-sqlite-solo-retained).

## Delta log (implementation vs plan)

- `sqlx::migrate!` required the `macros` feature in 0.9 (no query macros
  are used — compile-time checking stays off, per plan intent).
- `u64` and `Vec<String>` do not decode through `sqlx::Any`; counts read
  as `i64` (cast to `u64` at the edges) and JSON blobs stay `TEXT`.
- Dynamic SQL uses inline `AssertSqlSafe` with a per-site audit comment.
- `listens` partitioning deferred until a live-Postgres rehearsal can
  verify partition DDL/pruning (same columns, unpartitioned table for now).
- `SqliteSessionStore` kept as a type alias for the new `DbSessionStore`
  so route wiring is untouched.
- Request-scoped argon2 verification moved to `spawn_blocking` at the
  login entry points (native, mobile, web); in-transaction hashing
  (registration, password change) stays inline.

## 1. Decision summary

| Question | Recommendation |
|---|---|
| Target version | **PostgreSQL 19.0**, pinned as `postgres:19.0-trixie`. Support 18.7 as the conservative fallback. |
| Scope | Add Postgres for **Community/Public**; keep SQLite as the **Solo** profile required by SPEC §16. |
| Driver | `sqlx` 0.9.1, `Any` driver, runtime queries. One query set for both backends. |
| Pool | `AnyPool`; 1 connection for SQLite, 20 for Postgres. Remove `Arc<Mutex<Connection>>`. |
| Placeholders | Standardise on `$1`, `$2`, … Both sqlx SQLite and Postgres support them, including repeated use of `$1`. |
| Schema | Two dialect DDLs. Postgres: `BIGINT` epoch seconds, `TEXT` IDs/JSON, `SMALLINT` flags, monthly `listens` partitions. |
| Migrations | Versioned Postgres migrations. SQLite keeps its idempotent `SCHEMA_SQL` initially; unify later. |
| Data move | `resonance admin import-sqlite` with dry-run, row-count/checksum verification, and a rollback window. |
| Hosting | 4 vCPU / 8 GB / 100 GB NVMe combined app + Postgres for 1,000 users and ~100k scrobbles/day. |

**Why not replace SQLite entirely?** SPEC §16 explicitly defines SQLite as a
supported single-user profile with feature parity except ClickHouse and
multi-node. ADR-002 deferred Postgres to Community/Public. This plan completes
that phase rather than deleting the Solo profile.

**Why `sqlx::Any` rather than `PgPool` only?** A single repository layer keeps
Solo and Community on the same SQL and lets the fast SQLite unit tests exercise
the same statements. The Any driver supports every type this plan uses because
the schema deliberately keeps text IDs, epoch-second integers, and text JSON.
The escape hatch is documented in §11.2 if Any becomes a bottleneck.

## 2. Goals and non-goals

### Goals

- Run a 1,000-user instance on PostgreSQL without a global database mutex.
- Keep all existing API, Last.fm, AS 1.2, ListenBrainz, web, import/export,
  recommendation, delivery, TIDAL metadata, and admin behaviour.
- Make every multi-write operation transactional under concurrent requests.
- Preserve the SQLite Solo profile and its existing database files.
- Provide a tested SQLite → Postgres migration and rollback path.
- Keep p95 request latency at least as good as SQLite for the 1,000-user
  workload and make ingest safe under concurrency.

### Non-goals (this phase)

- ClickHouse, read replicas, sharding, or multi-region.
- `pgvector`; embeddings stay as JSON text until a measured need appears.
- Native `UUID`, `JSONB`, `TIMESTAMPTZ`, or `CITEXT` columns. These are
  attractive later, but they would either break `sqlx::Any` or force a second
  query layer. §11.2 covers the follow-up.
- Federation, WASM plugins, or protocol changes.
- A managed-database control plane. Operators bring their own Postgres.

## 3. Current-state audit

Evidence from the tree on 2026-11-26:

| Item | Count / location |
|---|---|
| `rusqlite` references | 74 |
| `Db` functions taking `&rusqlite::Connection` | ~40 in `crates/resonance-db` |
| `state.lock_db()` call sites | 108 in `crates/resonance-server` |
| SQL statements | ~175 across `resonance-db`, `resonance-server`, `resonance-sync`, `resonance` |
| Sync DB functions | `resonance-db`, `resonance-sync` importers/exporters, admin CLI |
| Web session store | `SqliteSessionStore` in `crates/resonance-server/src/web.rs` |
| Database handle | `AppState { db: Arc<Mutex<rusqlite::Connection>> }` |
| Transactions | none; the global mutex supplies atomicity |
| WAL / busy timeout | not enabled |
| Recommendation reads | N+1 `upsert_track` + `get_track` + `track_tags` per history item |

SQLite-specific constructs that must be ported:

| Construct | Sites | Replacement |
|---|---|---|
| `?1` numbered placeholders | everywhere | `$1` |
| `INSERT OR IGNORE` | loves, follows, blocks, user_tags | `INSERT … ON CONFLICT DO NOTHING` |
| `rowid` tie-break | `recent_listens` | `id DESC` (UUIDv7 is time-ordered) |
| `COLLATE NOCASE` | `users.username`, `recommendation_tracks.artist`, one `ORDER BY` | `lower()` queries + `lower(username)` unique index |
| `date(listened_at, 'unixepoch')` | `stats::rebuild_user`, native activity stats | Rust `day_of()` or dialect helper |
| `char(31)` separator | collaborative recommendation CTEs | bind `"\u{1f}"` as a parameter |
| `PRAGMA foreign_keys` / `table_info` | `resonance-db::open`, additive migration | dialect setup / Postgres migrations |
| `sqlite_master` | schema test | `information_schema.tables` in Postgres tests |
| `MAX`/`COUNT` returns `u64` | recommendation engine | `i64` |
| `SUM(integer)` | stats/duration queries | `CAST(SUM(...) AS BIGINT)`; keep summed columns `INTEGER` |
| `SUM(... * 1.0)` | collaborative score | `CAST(... AS DOUBLE PRECISION)` |

Concurrency-sensitive paths that currently rely on the mutex:

- `insert_listen`: insert + user counter + cache delete + catalog upsert +
  daily aggregate.
- `delete_listen`: select + delete + counter + aggregate + cache delete.
- `consume_auth_token`: select + mark consumed + create session.
- `consume_code`: select + redirect check + mark used.
- `register`: count users + insert first user + save seeds.
- `follow` / `block`: block checks + insert + reciprocal unfollow.
- `delivery_failed`: DLQ insert + queue delete.
- `replay_dlq`: re-enqueue + delete.

## 4. Target architecture

```
axum handlers ──> resonance-db (async, &Db) ──> sqlx::AnyPool ──> PostgreSQL 19
      │                  │                                    └─ SQLite (Solo)
      │                  └─ transactions per multi-write path
      └─ background tasks: delivery pump, recommendation rebuild, cache
```

### 4.1 `Db` wrapper

```rust
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Sqlite,
    Postgres,
}

#[derive(Clone)]
pub struct Db {
    pool: sqlx::AnyPool,
    dialect: Dialect,
}

impl Db {
    pub async fn connect(url: &str) -> Result<Self, DbError> {
        sqlx::any::install_default_drivers();
        let dialect = if url.starts_with("postgres") {
            Dialect::Postgres
        } else {
            Dialect::Sqlite
        };
        let pool = sqlx::any::AnyPoolOptions::new()
            .max_connections(if dialect == Dialect::Postgres { 20 } else { 1 })
            .acquire_timeout(Duration::from_secs(5))
            .connect(url)
            .await?;
        match dialect {
            Dialect::Sqlite => {
                sqlx::query("PRAGMA foreign_keys = ON").execute(&pool).await?;
                sqlx::query("PRAGMA busy_timeout = 5000").execute(&pool).await?;
                // File-backed Solo databases also get WAL + NORMAL.
            }
            Dialect::Postgres => {
                sqlx::query("SET statement_timeout = '30s'").execute(&pool).await?;
                sqlx::query("SET lock_timeout = '5s'").execute(&pool).await?;
            }
        }
        Ok(Self { pool, dialect })
    }

    pub fn pool(&self) -> &sqlx::AnyPool {
        &self.pool
    }

    pub fn dialect(&self) -> Dialect {
        self.dialect
    }
}
```

`AppState` becomes:

```rust
pub struct AppState {
    pub db: Db,
    pub config: ResConfig,
    pub hub: Hub,
    // existing in-memory maps stay
}
```

`lock_db()` and `Arc<Mutex<Connection>>` disappear. Handlers use `&state.db`.
DAL functions become `async fn(..., db: &Db)`. Transactions use
`let mut tx = db.pool().begin().await?; … tx.commit().await?;`.

### 4.2 Connection selection

| Deployment | CLI / env | Backend |
|---|---|---|
| Solo (default) | `--db resonance.sqlite` | `sqlite://resonance.sqlite` |
| Community | `DATABASE_URL=postgres://…` or `--database-url …` | Postgres |
| Tests | `sqlite::memory:` | SQLite, one connection per test |
| CI integration | `TEST_DATABASE_URL=postgres://…` | Postgres |

`--db` keeps working. If both are supplied, `--database-url` wins and a warning
is logged. Never log the URL (it may contain a password).

### 4.3 Repository changes

- `resonance-db`: all public functions become async and take `&Db`.
- `resonance-sync`: importers, exporters, delivery pump take `&Db`.
- `resonance-server`: every `lock_db()` is replaced with `&state.db`; handlers
  already return `async` and mostly only need `.await` added.
- `resonance` CLI: `open()` becomes `Db::connect()`. Admin commands await.
- `web.rs`: `SqliteSessionStore` becomes `DbSessionStore`; `axum_login`
  backend queries `state.db`.
- Background pump: no separate OS thread or second connection. Spawn a tokio
  task with a cloned `Db`; the pool handles concurrency.
- Password hashing: wrap argon2 verification in `tokio::task::spawn_blocking`
  so login bursts cannot block the reactor.

### 4.4 Transactions

Each multi-write path gets one transaction. Specific shapes:

```rust
// insert_listen
let mut tx = db.pool().begin().await?;
let inserted = sqlx::query(
    "INSERT INTO listens (…) VALUES ($1, …, $14)
     ON CONFLICT (user_id, dedupe_key, listened_at) DO NOTHING",
)
.bind(…)
.execute(&mut *tx)
.await?
.rows_affected();

if inserted == 0 {
    let existing = sqlx::query_scalar(
        "SELECT id FROM listens
         WHERE user_id = $1 AND dedupe_key = $2 AND listened_at = $3",
    )
    .bind(…)
    .fetch_one(&mut *tx)
    .await?;
    tx.rollback().await?;
    return Ok((existing, false));
}
// counter, cache delete, catalog upsert, daily aggregate
tx.commit().await?;
```

Atomic single-use tokens:

```sql
UPDATE auth_tokens
   SET consumed_at = $1
 WHERE token_hash = $2
   AND consumed_at IS NULL
   AND expires_at >= $1
RETURNING user_id, api_key;
```

If no row is returned, a follow-up select distinguishes `Unapproved` from
`Gone`. Do the same for `oauth_codes`, including `redirect_uri = $3` in the
conditional update so a mismatched redirect cannot burn the code.

First-user race:

- SQLite: the single writer plus the registration transaction is sufficient.
- Postgres: take `pg_advisory_xact_lock(hashtext('resonance:first_user'))`
  before counting users and inserting the first account. This is Postgres-only,
  so branch on `db.dialect()`.
- Alternatively, keep registration serialized with an in-process
  `tokio::sync::Mutex` if the deployment is guaranteed single-node. The
  advisory lock is safer for multi-instance.

### 4.5 Query portability rules

Write every new query using these rules. Add a CI grep that rejects `?1`,
`INSERT OR`, `rowid`, `COLLATE NOCASE`, `sqlite_master`, and `date(…,
'unixepoch')` outside the SQLite schema/migration code.

| Rule | Example |
|---|---|
| Numbered `$N` placeholders, reuse allowed | `WHERE user_id = $1 AND track_key = $2` |
| `ON CONFLICT` instead of `INSERT OR IGNORE` | `INSERT … ON CONFLICT DO NOTHING` |
| No `rowid` | `ORDER BY listened_at DESC, id DESC` |
| Case-insensitive lookups with `lower()` | `WHERE lower(username) = lower($1)` |
| Integer flags, not `BOOLEAN` | `enabled SMALLINT NOT NULL DEFAULT 1`; read `i64` |
| No `u64` decoding | `COUNT(*)` → `i64` |
| `EXISTS` returns an integer expression | `CASE WHEN EXISTS (…) THEN 1 ELSE 0 END` |
| Cast aggregates | `CAST(SUM(duration_ms) AS BIGINT)` |
| Cast fractional sums | `CAST(SUM(…) AS DOUBLE PRECISION)` |
| Bind separators, don't use `char(31)` | `.bind("\u{1f}")` |
| No SQL date formatting | compute the UTC day in Rust (`stats::day_of`) |
| `LIKE` is case-sensitive in Postgres | `lower(col) LIKE lower($1) ESCAPE '\'` |
| No `SELECT … FOR UPDATE` | conditional `UPDATE … WHERE … RETURNING` |
| No `CREATE INDEX CONCURRENTLY` in a transaction | separate Postgres migration |

`sqlx` SQLite explicitly supports `$NNN` names, so the same SQL runs on both
backends. A Phase 0 test must prove `SELECT $1, $2, $1` binds correctly on
SQLite and Postgres before the bulk port starts.

## 5. PostgreSQL schema

### 5.1 Type map

| SQLite | PostgreSQL | Reason |
|---|---|---|
| `INTEGER` timestamp | `BIGINT` | epoch seconds exceed int4 |
| `INTEGER` counter | `INTEGER` | keeps `SUM()` returning int8, not numeric |
| `INTEGER` boolean | `SMALLINT` | one query set; read as `i64` |
| `TEXT` id | `TEXT` | API compatibility; UUIDv7 strings |
| `TEXT` JSON | `TEXT` | `Any` has no JSONB support; rebuildable |
| `TEXT` enum/role | `TEXT` | unchanged |
| `REAL`/`F64` | `DOUBLE PRECISION` | unchanged semantics |

### 5.2 `users`

```sql
CREATE TABLE users (
    id                 TEXT PRIMARY KEY,
    username           TEXT NOT NULL,
    display_name       TEXT NOT NULL,
    avatar             TEXT,
    password_hash      TEXT NOT NULL,
    email              TEXT,
    country            TEXT,
    timezone           TEXT,
    privacy_profile    SMALLINT NOT NULL DEFAULT 0,
    privacy_history    SMALLINT NOT NULL DEFAULT 0,
    privacy_nowplaying SMALLINT NOT NULL DEFAULT 1,
    scrobble_count     INTEGER NOT NULL DEFAULT 0,
    phase              TEXT NOT NULL DEFAULT 'cold',
    role               TEXT NOT NULL DEFAULT 'user',
    created_at         BIGINT NOT NULL
);
CREATE UNIQUE INDEX users_username_lower_idx ON users (lower(username));
```

No `CITEXT` extension is required. `find_user_by_name` and the web-auth query
use `lower(username) = lower($1)`; every other caller already goes through
`find_user_by_name`.

### 5.3 `listens` (partitioned)

```sql
CREATE TABLE listens (
    id               TEXT NOT NULL,
    user_id          TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    listened_at      BIGINT NOT NULL,
    recording_id     TEXT,
    raw_artist       TEXT NOT NULL,
    raw_track        TEXT NOT NULL,
    raw_album        TEXT,
    raw_album_artist TEXT,
    duration_ms      INTEGER,
    source           TEXT NOT NULL,
    client           TEXT,
    additional       TEXT NOT NULL DEFAULT '{}',
    dedupe_key       TEXT NOT NULL,
    visibility       SMALLINT NOT NULL DEFAULT 0,
    created_at       BIGINT NOT NULL,
    PRIMARY KEY (user_id, listened_at, id)
) PARTITION BY RANGE (listened_at);

CREATE UNIQUE INDEX listens_dedupe_idx
    ON listens (user_id, dedupe_key, listened_at);
CREATE INDEX listens_user_time_idx
    ON listens (user_id, listened_at DESC, id DESC);
CREATE INDEX listens_recording_idx
    ON listens (recording_id, listened_at DESC)
    WHERE recording_id IS NOT NULL;
```

- `id` alone is no longer globally unique in the schema; UUIDv7 collisions are
  negligible and all deletes use `id + user_id`.
- Monthly partitions are created ahead of time by a maintenance command
  (`resonance admin ensure-partitions`) or a startup task. Keep a `DEFAULT`
  partition for imports and out-of-window timestamps.
- Partition bounds are epoch seconds. A helper computes UTC month boundaries.
- `ON CONFLICT (user_id, dedupe_key, listened_at)` works because the unique
  index includes the partition key.

### 5.4 Other Postgres-specific choices

- `recommendation_cache` and `nowplaying` are high-churn: use
  `UNLOGGED` for the cache (rebuildable) and set `fillfactor = 70` on
  `nowplaying`.
- `delivery_queue` gets `CREATE INDEX delivery_due_idx ON delivery_queue
  (next_attempt, created_at)`.
- `web_sessions` gets an expiry index for cleanup.
- `aggregate_daily` stays `(user_id TEXT, day TEXT, artist TEXT, track TEXT,
  plays INTEGER)`; a future migration can use `DATE`, but text preserves the
  current repository code.
- `recommendation_embeddings.vector_json` stays `TEXT` initially (~12 KB per
  track). A later migration can use `REAL[]` or `vector` and halve/quarter the
  storage.
- `plugin_installs.config` carries TIDAL credentials; it is copied verbatim and
  never logged.
- `user_tags` has a five-column primary key. Add a guard on tag/entity length
  (or a surrogate key) to stay under the Postgres btree row limit.
- `audit_log` gets `(created_at DESC)`; `imports` gets
  `(user_id, created_at DESC)`.

### 5.5 Recommended Postgres settings

Starting points for 8 GB RAM, NVMe:

```conf
shared_buffers = 2GB
effective_cache_size = 6GB
work_mem = 32MB
maintenance_work_mem = 512MB
max_connections = 100
random_page_cost = 1.1
checkpoint_timeout = 15min
max_wal_size = 4GB
wal_compression = on
track_io_timing = on
```

Tune autovacuum more aggressively for `nowplaying`, `recommendation_cache`,
`web_sessions`, and `delivery_queue`. Install `pg_stat_statements`.

## 6. Migrations and data move

### 6.1 Migrations

- `migrations/postgres/0001_core.sql`: all tables, indexes, partitions.
- `migrations/postgres/0002_ops.sql`: unlogged cache/nowplaying, queue/session
  indexes, autovacuum settings.
- `migrations/postgres/0003_perf.sql`: optional denormalised `track_key`
  columns and indexes (see §9).
- Run with `sqlx::migrate!` on startup when `RESONANCE_DB_MIGRATE=1` (default
  for single-node), or explicitly with `resonance admin migrate-db` in CI/CD.
- SQLite keeps `SCHEMA_SQL` and `add_column_if_missing` in this phase. A
  follow-up can adopt both backends into one migration runner; do not block the
  Postgres cutover on that refactor.

### 6.2 SQLite → Postgres importer

`resonance admin import-sqlite --sqlite <path> --database-url <url> [--dry-run]`

- Open the source read-only.
- Copy in FK order: `users`, `app_passwords`, `auth_tokens`, `sessions`,
  `api_clients`, `personal_access_tokens`, `api_keys`, `listens`, `loves`,
  `nowplaying`, `follows`, `blocks`, `user_rules`, `user_tags`,
  `entity_aliases`, `destinations`, `delivery_queue`, `delivery_dlq`,
  `imports`, `aggregate_daily`, `plugin_installs`, `web_sessions`,
  `notifications`, `oauth_clients`, `oauth_codes`, `audit_log`,
  `recommendation_seeds`, `recommendation_tracks`, `recommendation_embeddings`,
  `recommendation_profiles`, `recommendation_cache`.
- Copy IDs, epochs, hashes, JSON, and TIDAL config verbatim. Do not re-hash
  passwords or regenerate session keys.
- Use transactions of ~1,000 rows. For `listens`, prefer `COPY` if the full
  import exceeds the maintenance window; otherwise batched inserts are fine.
- Skip `recommendation_cache` if it is stale; it is rebuildable. Copying it is
  harmless.
- `--dry-run` reads and validates every row without writing.

### 6.3 Verification

Fail the import unless all checks pass:

- Table row counts match for every table.
- `SELECT SUM(scrobble_count) FROM users` equals `SELECT COUNT(*) FROM listens`
  (and both equal the source).
- `SELECT user_id, COUNT(*) FROM listens GROUP BY user_id` matches the source.
- `SELECT SUM(plays) FROM aggregate_daily` equals the source.
- `MIN/MAX(listened_at)` match.
- Spot-check 20 random users: latest 50 listens, loves, top artists, and
  sessions.
- A migrated app-password/PAT can authenticate; a migrated web session can
  load.
- `plugin_installs` still contains the TIDAL config (value not printed).
- `/api/v1/setup` reports `first_user=false`; the admin role is preserved.
- Recommendation endpoints respond; a refresh rebuilds embeddings if Jina is
  configured.

### 6.4 Cutover runbook

1. Announce a maintenance window; stop scrobbler clients or put the app in
   read-only mode.
2. Run a final `import-sqlite` (full or delta) and verification.
3. Start the app with `DATABASE_URL=postgres://…`.
4. Smoke test: login, submit a scrobble through `/2.0/`, `/1/`, and
   `/api/v1/`, read history, refresh recommendations, open track details,
   confirm TIDAL ISRC, deliver a webhook.
5. Watch errors, pool saturation, and Postgres locks for 30 minutes.
6. Keep the SQLite file untouched for rollback. If anything fails, stop the
   app and restart with `--db <file>`.
7. After 7 days of clean operation, decommission the SQLite file for the
   Community instance.

## 7. Testing plan

### 7.1 Test matrix

| Suite | SQLite | Postgres 19.0 | Postgres 18.7 |
|---|---|---|---|
| `resonance-db` unit tests | yes (in-memory) | yes | nightly |
| `api_smoke` | yes | yes | nightly |
| Concurrency/race tests | limited | yes | yes |
| Importer/verification | source only | target | target |
| `cargo test --workspace` | default | `TEST_DATABASE_URL` | CI matrix |

- SQLite tests use `sqlite::memory:` with `max_connections(1)`.
- Postgres tests create a disposable database per run (or a unique schema) and
  run migrations. Drop it afterwards.
- CI uses the `postgres:19.0-trixie` service with a health check and a second
  job pinned to `postgres:18.7-trixie`.
- Pin Rust 1.96.0 (sqlx 0.9.1 requires at least 1.94.0) in
  `rust-toolchain.toml`; add the same to CI.

### 7.2 New tests

- Placeholder parity: `SELECT $1, $2, $1` on SQLite and Postgres.
- Duplicate listen under concurrency: 50 parallel inserts of the same
  `(user, dedupe_key, listened_at)` produce one row, one counter increment, one
  aggregate increment.
- Parallel first-user registration produces exactly one admin.
- Parallel `consume_auth_token` / `consume_code` produces exactly one session /
  code grant.
- Transaction rollback: a failing catalog upsert does not leave a listen
  without counter/aggregate updates (or deliberately ignores it, matching the
  current “metadata must not fail scrobbling” rule — assert the chosen policy).
- Schema parity: table and column names match between SQLite and Postgres.
- Importer: seed SQLite with users, listens, loves, sessions, TIDAL config;
  import; compare verified fields.
- API parity: run the same request fixtures against both backends and compare
  JSON (ignoring timestamps/IDs where generated).

### 7.3 Load and query-plan checks

- 1,000 users, 100k listens/day, 3× peak ingest (about 100 writes/s) for
  30 minutes.
- Measure p50/p95/p99 for ingest, history page, search, stats, and
  recommendation refresh.
- `EXPLAIN (ANALYZE, BUFFERS)` the top 10 queries; add indexes for any
  sequential scan over `listens` larger than a few thousand rows.
- Verify the history index is used for `(user_id, listened_at DESC, id DESC)`.
- Verify partition pruning for time-bounded stats.

## 8. Phased work plan

Estimates assume one engineer familiar with the codebase.

### Phase 0 — Prove the foundation (1–2 days)

- [ ] Add ADR-015 and this plan.
- [ ] Pin Rust 1.96.0.
- [ ] Add `sqlx` 0.9.1 with `runtime-tokio`, `tls-rustls-ring-webpki`, `any`,
      `postgres`, `sqlite`, `migrate`. Do not enable `macros`; use runtime
      queries to avoid a build-time `DATABASE_URL`.
- [ ] Spike: `AnyPool` + `$N` placeholders on `sqlite::memory:` and a
      disposable Postgres 19 database; verify repeated `$1`, `i64`, `String`,
      `Option<String>`, `f64`, transactions, `rows_affected`, and
      `ON CONFLICT DO NOTHING`.
- [ ] Add the Postgres 19 CI service and a placeholder integration test.
- **Exit:** one test passes on both backends with the same SQL string.

### Phase 1 — Storage layer (3–5 days)

- [ ] Add `Db`, `Dialect`, async `DbError`, connection setup, pool tuning.
- [ ] Port `resonance-db` module by module: users, api_keys, listens, social,
      stats, recommendations, oauth.
- [ ] Add transactions to every multi-write path in §4.4.
- [ ] Replace the schema with dialect-specific DDL; add Postgres migrations.
- [ ] Convert unit tests to `#[tokio::test]` with SQLite in-memory.
- [ ] Add Postgres integration tests for the DAL.
- **Exit:** `resonance-db` tests pass on both backends; no `rusqlite` import
  remains in the crate.

### Phase 2 — Server, sync, CLI (5–8 days)

- [ ] Replace `AppState.db` with `Db`; remove `lock_db()` and the mutex.
- [ ] Port handlers in this order: web/auth, lastfm, lastfm_read, native,
      listenbrainz, as12, hygiene, portability, metadata, oauth,
      recommendation_engine.
- [ ] Port `SqliteSessionStore` and the `axum-login` backend.
- [ ] Move argon2 verification to `spawn_blocking`.
- [ ] Port `resonance-sync` importers, exporters, delivery pump; remove the
      dedicated pump thread.
- [ ] Port `resonance` admin commands and add `--database-url` /
      `DATABASE_URL`.
- [ ] Fix the N+1 reads in the recommendation engine (§9).
- [ ] Add the first-user advisory lock, token/code conditional updates, and
      transaction tests.
- [ ] Remove `rusqlite` from all `Cargo.toml` files and `Cargo.lock`.
- **Exit:** `cargo test --workspace` passes with SQLite; `api_smoke` passes on
  both backends.

### Phase 3 — Migration tooling (3–4 days)

- [ ] Implement `resonance admin import-sqlite` with dry-run, batching, and
      verification queries.
- [ ] Implement `resonance admin ensure-partitions` and startup partition
      maintenance.
- [ ] Add the schema-parity test and importer integration test.
- [ ] Rehearse a full import on a production-sized snapshot.
- **Exit:** a 1,000-user snapshot imports and verifies within the agreed
  maintenance window.

### Phase 4 — Operations and launch (3–5 days)

- [ ] Add the `community` Compose profile: pinned Postgres, health check,
      `depends_on`, `DATABASE_URL`, no SQLite volume.
- [ ] Document TLS (`sslmode=verify-full`), secrets, least-privilege roles,
      migrations, backups, PITR, restore drills, and monitoring.
- [ ] Run the load test and query-plan review; add the `track_key` index if the
      recommendation scan misses the target.
- [ ] Canary/cutover a real instance; keep SQLite as rollback for 7 days.
- **Exit:** 7 days clean, p95 targets met, restore drill passed.

Total: **15–24 working days**, with a smaller Postgres-only MVP possible in
8–10 days if the Solo profile is dropped (see §11.1).

## 9. Performance work that must land with the port

The global mutex hid two scalability problems that Postgres will expose:

1. **N+1 recommendation reads.** `read_context` performs up to three queries
   per history row (500 rows), `add_deezer_candidates` does two per candidate,
   and `rebuild_embeddings_for_db` writes one row per vector. Replace with:
   - one grouped history query;
   - one multi-row `INSERT … ON CONFLICT` for missing catalog rows;
   - one `SELECT … WHERE track_key IN (…)` for tracks + embeddings;
   - one `user_tags` query grouped in Rust;
   - one transaction per embedding batch.
2. **`listens` expression scans.** The collaborative/recommendation queries
   group by `lower(trim(raw_artist)) || char(31) || lower(trim(raw_track))`.
   At 36M rows/year this will not scale. Add a computed `track_key` column to
   `listens` (same normalization as `recommendations::track_key`), populate it
   on insert and in the importer, and index `(user_id, track_key)` and
   `(track_key, user_id)`. This also removes the `char(31)` dialect issue.
   Land it in Phase 1 or as a gated Phase 4 item if benchmarks justify it.

Additional indexes to add if missing:

- `delivery_queue (next_attempt, created_at)`
- `web_sessions (expiry)`
- `imports (user_id, created_at DESC)`
- `notifications (user_id, created_at DESC)` (already in SQLite schema)
- `audit_log (created_at DESC)`
- `oauth_codes (expires_at)`
- `api_keys (user_id)` (already)

## 10. Operations

### 10.1 Docker Compose

```yaml
services:
  postgres:
    image: postgres:19.0-trixie
    profiles: ["community"]
    environment:
      POSTGRES_DB: resonance
      POSTGRES_USER: resonance
      POSTGRES_PASSWORD: ${POSTGRES_PASSWORD:?set POSTGRES_PASSWORD}
    volumes:
      - pg-data:/var/lib/postgresql/data
    healthcheck:
      test: ["CMD-SHELL", "pg_isready -U resonance -d resonance"]
      interval: 5s
      timeout: 5s
      retries: 10
    restart: unless-stopped

  app:
    image: resonance:latest
    profiles: ["community"]
    environment:
      DATABASE_URL: postgres://resonance:${POSTGRES_PASSWORD}@postgres:5432/resonance
      RUST_LOG: info
    depends_on:
      postgres:
        condition: service_healthy
    ports:
      - "4040:4040"
    restart: unless-stopped

volumes:
  pg-data:
```

Keep the default Solo service unchanged. Use `postgres:18.7-trixie` instead of
19.0 if the operator prefers a release with more production history.

### 10.2 Backups

- Nightly base backup + continuous WAL archiving (pgBackRest or WAL-G).
- Nightly logical `pg_dump` for quick restores and portability.
- Monthly restore drill into a scratch database; record the time to restore.
- Keep the last SQLite file for 7 days after cutover as a second rollback.

### 10.3 Monitoring

- `/metrics`: add pool size, idle, acquire wait, and query error counters.
- Postgres: `pg_stat_statements`, `pg_stat_activity`, `pg_locks`, database
  size, WAL generation, replication (when added), autovacuum progress.
- Alerts: pool exhaustion, p95 ingest > 100 ms, lock waits > 2 s, disk > 80%,
  WAL > 50 GB, failed backups.

### 10.4 Security

- Use `sslmode=verify-full` with a pinned CA for any non-local Postgres.
- Store `DATABASE_URL` in a secret, not in Compose or logs.
- App role: DML only; migration role: DDL. If that is too much for self-hosters,
  document a single owner role as the simple path and a two-role setup as the
  hardened path.
- Set `statement_timeout`, `lock_timeout`, and
  `idle_in_transaction_session_timeout` on the role or pool.
- Never print `plugin_installs.config` or TIDAL credentials.

## 11. Risks, mitigations, and alternatives

### 11.1 Risks

| Risk | Mitigation |
|---|---|
| Async conversion holds a transaction/lock across `.await` | Review every handler; transactions are scoped to repository functions; add a clippy grep for `MutexGuard` in async. |
| Lost mutex atomicity creates races | Transaction audit in §4.4; concurrency tests for listens, tokens, registration, delivery. |
| `Any` type/driver limits | Conservative schema; Phase 0 spike; split hot paths to `PgPool` if needed. |
| Postgres 19 is one week old | Pin 19.0; CI also runs 18.7; fallback image is a one-line change. |
| Dual-backend SQL drift | One query set, portability lint, schema-parity test, SQLite + Postgres CI. |
| N+1 queries become network round trips | Batch reads/writes in the recommendation engine before launch. |
| Migration takes longer than the window | `COPY` for `listens`, batched transactions, rehearse on a snapshot, delta import. |
| `citext`/extension unavailable | Not used. `lower(username)` index only. |
| `libsqlite3-sys` conflict with `rusqlite` | Remove `rusqlite`; sqlx SQLite is the only SQLite driver. |
| Self-hosters cannot operate Postgres | Keep Solo SQLite as default; Postgres is the Community profile with a documented Compose file. |

### 11.2 Alternatives considered

1. **Postgres-only, retire SQLite.** Simplest and fastest (8–10 days), gives
   native `PgPool`, `UUID`, `JSONB`, `TIMESTAMPTZ`, and `pgvector`. Rejected
   because SPEC §16 promises a SQLite Solo profile and the single-file
   self-host path is a product feature.
2. **Two full DALs (rusqlite + PgPool).** Keeps the existing SQLite code
   untouched and gives full Postgres types. Rejected for this phase: ~40
   repository functions plus ~100 server SQL sites would be duplicated, and the
   SQLite path would remain synchronous and awkward inside async handlers.
3. **`sqlx::Any` (chosen).** One query set, both backends, fast SQLite tests.
   Costs: no `numeric`/`uuid`/`jsonb`/arrays, modest row-conversion overhead.
   Acceptable at 1,000 users and 100k scrobbles/day.
4. **`tokio-postgres` + a custom portable layer.** More control, more code; no
   SQLite support.
5. **Stay on SQLite and harden it (WAL, batching, cache fixes).** Likely
   sufficient for 1,000 registered users with low concurrency, but not for the
   stated public-instance target and not the requested direction.

## 12. Acceptance criteria

- [ ] `docker compose --profile community up -d` starts app + Postgres 19.0 and
      serves the full API.
- [ ] `cargo test --workspace` passes with SQLite.
- [ ] The same suite passes against Postgres 19.0 and 18.7 in CI.
- [ ] No `rusqlite`, `lock_db()`, or `Arc<Mutex<Connection>>` remains.
- [ ] No SQLite-only SQL outside the Solo schema/migration files.
- [ ] Concurrent duplicate listens, token consumption, and first-user
      registration are correct.
- [ ] The importer verifies a 1,000-user snapshot with zero mismatches.
- [ ] p95 ingest < 100 ms, history < 100 ms, search < 150 ms, cached
      recommendations < 300 ms at 3× peak.
- [ ] Restore from backup succeeds in a drill.
- [ ] Solo remains a one-command, single-file deployment.

## 13. Open decisions

1. **Approve ADR-015?** Specifically: keep SQLite Solo (recommended) or move to
   Postgres-only and cut 3–5 days plus the `Any` constraints.
2. **19.0 or 18.7 for the first production cutover?** 19.0 is the requested
   latest; 18.7 is the lower-risk release while 19.0 is one week old.
3. **Partition `listens` from day one?** Recommended. The alternative is a
   regular table and a later online migration, which is more work at 10M+ rows.
4. **Add the `track_key` column now or after benchmarks?** Recommended now;
   it is the main defence against recommendation scans as history grows.
5. **Managed Postgres or self-hosted?** Affects TLS, backup, and role setup,
   but not the code.
