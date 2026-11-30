//! Solo-profile schema (SPEC §5.2, §16).
//!
//! SQLite is the supported single-user profile. The Community/Public
//! profiles use the versioned DDL under `migrations/postgres/`; both sides
//! keep the same table and column names (migration plan §5).

use crate::{db::Db, DbError};

pub const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS users (
    id            TEXT PRIMARY KEY,
    username      TEXT NOT NULL UNIQUE COLLATE NOCASE,
    display_name  TEXT NOT NULL,
    avatar        TEXT,
    password_hash TEXT NOT NULL,
    email         TEXT,
    country       TEXT,
    timezone      TEXT,
    privacy_profile   INTEGER NOT NULL DEFAULT 0,
    privacy_history   INTEGER NOT NULL DEFAULT 0,
    privacy_nowplaying INTEGER NOT NULL DEFAULT 1,
    scrobble_count INTEGER NOT NULL DEFAULT 0,
    phase          TEXT NOT NULL DEFAULT 'cold',
    role           TEXT NOT NULL DEFAULT 'user',
    suspended_at   INTEGER,
    created_at     INTEGER NOT NULL,
    approved_at    INTEGER,
    appearance_font TEXT NOT NULL DEFAULT '',
    appearance_font_provider TEXT NOT NULL DEFAULT 'coollabs',
    appearance_background_url TEXT,
    appearance_background_kind TEXT NOT NULL DEFAULT 'image',
    appearance_background_dim INTEGER NOT NULL DEFAULT 60,
    appearance_card_transparency INTEGER NOT NULL DEFAULT 0,
    appearance_align TEXT NOT NULL DEFAULT 'center'
);

CREATE TABLE IF NOT EXISTS instance_settings (
    key          TEXT PRIMARY KEY,
    value        TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS app_passwords (
    id          TEXT PRIMARY KEY,
    user_id     TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    label       TEXT NOT NULL,
    token_hash  TEXT NOT NULL,
    md5_verifier TEXT NOT NULL,
    created_at  INTEGER NOT NULL,
    revoked_at  INTEGER
);

CREATE TABLE IF NOT EXISTS auth_tokens (
    token_hash TEXT PRIMARY KEY,
    user_id    TEXT REFERENCES users(id) ON DELETE CASCADE,
    api_key    TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    consumed_at INTEGER
);

CREATE TABLE IF NOT EXISTS sessions (
    sk_hash    TEXT PRIMARY KEY,
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    api_key    TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    revoked_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_sessions_user ON sessions(user_id);

CREATE TABLE IF NOT EXISTS api_clients (
    api_key       TEXT PRIMARY KEY,
    secret        TEXT NOT NULL,
    name          TEXT NOT NULL,
    disabled_at   INTEGER
);

CREATE TABLE IF NOT EXISTS personal_access_tokens (
    token_hash TEXT PRIMARY KEY,
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    label      TEXT NOT NULL,
    scopes     TEXT NOT NULL DEFAULT 'scrobble',
    created_at INTEGER NOT NULL,
    revoked_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_personal_access_tokens_user ON personal_access_tokens(user_id);

CREATE TABLE IF NOT EXISTS api_keys (
    id           TEXT PRIMARY KEY,
    user_id      TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    label        TEXT NOT NULL,
    prefix       TEXT NOT NULL,
    key_hash     TEXT NOT NULL UNIQUE,
    scopes       TEXT NOT NULL DEFAULT '*',
    created_at   INTEGER NOT NULL,
    last_used_at INTEGER,
    revoked_at   INTEGER
);
CREATE INDEX IF NOT EXISTS idx_api_keys_user ON api_keys(user_id);

CREATE TABLE IF NOT EXISTS listens (
    id            TEXT PRIMARY KEY,
    user_id       TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    listened_at   INTEGER NOT NULL,
    recording_id  TEXT,
    raw_artist    TEXT NOT NULL,
    raw_track     TEXT NOT NULL,
    raw_album     TEXT,
    raw_album_artist TEXT,
    duration_ms   INTEGER,
    source        TEXT NOT NULL,
    client        TEXT,
    additional    TEXT NOT NULL DEFAULT '{}',
    dedupe_key    TEXT NOT NULL,
    visibility    INTEGER NOT NULL DEFAULT 0,
    created_at    INTEGER NOT NULL,
    UNIQUE (user_id, dedupe_key, listened_at)
);
CREATE INDEX IF NOT EXISTS idx_listens_user_time ON listens (user_id, listened_at DESC);
CREATE INDEX IF NOT EXISTS idx_listens_recording ON listens (recording_id, listened_at DESC);

CREATE TABLE IF NOT EXISTS recommendation_seeds (
    user_id       TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    genres_json   TEXT NOT NULL DEFAULT '[]',
    artists_json  TEXT NOT NULL DEFAULT '[]',
    updated_at    INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS recommendation_tracks (
    track_key       TEXT PRIMARY KEY,
    artist          TEXT NOT NULL,
    title           TEXT NOT NULL,
    album           TEXT,
    genres_json     TEXT NOT NULL DEFAULT '[]',
    tags_json       TEXT NOT NULL DEFAULT '[]',
    release_year    INTEGER,
    duration_ms     INTEGER,
    first_seen_at   INTEGER NOT NULL,
    metadata_source TEXT
);
CREATE INDEX IF NOT EXISTS idx_recommendation_tracks_artist
    ON recommendation_tracks (artist COLLATE NOCASE);

CREATE TABLE IF NOT EXISTS recommendation_embeddings (
    track_key    TEXT PRIMARY KEY REFERENCES recommendation_tracks(track_key) ON DELETE CASCADE,
    model        TEXT NOT NULL,
    vector_json  TEXT NOT NULL,
    updated_at   INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS recommendation_profiles (
    user_id          TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    model            TEXT NOT NULL,
    vector_json      TEXT NOT NULL,
    source_count     INTEGER NOT NULL,
    updated_at       INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS recommendation_cache (
    user_id       TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    response_json TEXT NOT NULL,
    expires_at    INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS loves (
    user_id      TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    artist       TEXT NOT NULL,
    track        TEXT NOT NULL,
    recording_id TEXT,
    created_at   INTEGER NOT NULL,
    PRIMARY KEY (user_id, artist, track)
);

CREATE TABLE IF NOT EXISTS nowplaying (
    user_id    TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    artist     TEXT NOT NULL,
    track      TEXT NOT NULL,
    album      TEXT,
    started_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS follows (
    follower_id  TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    followed_id  TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    approved_at  INTEGER,
    created_at   INTEGER NOT NULL,
    PRIMARY KEY (follower_id, followed_id)
);

CREATE TABLE IF NOT EXISTS blocks (
    blocker_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    blocked_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (blocker_id, blocked_id)
);

CREATE TABLE IF NOT EXISTS user_rules (
    id         TEXT PRIMARY KEY,
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name       TEXT NOT NULL,
    field      TEXT NOT NULL,
    pattern    TEXT NOT NULL,
    action     TEXT NOT NULL DEFAULT 'replace',
    replacement TEXT NOT NULL DEFAULT '',
    position   INTEGER NOT NULL DEFAULT 0,
    enabled    INTEGER NOT NULL DEFAULT 1,
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_user_rules ON user_rules (user_id, position);

CREATE TABLE IF NOT EXISTS user_tags (
    user_id      TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    entity_type  TEXT NOT NULL,
    entity_artist TEXT NOT NULL,
    entity_name  TEXT NOT NULL,
    tag          TEXT NOT NULL,
    created_at   INTEGER NOT NULL,
    PRIMARY KEY (user_id, entity_type, entity_artist, entity_name, tag)
);
CREATE INDEX IF NOT EXISTS idx_user_tags_entity ON user_tags (entity_type, entity_artist, entity_name);
CREATE INDEX IF NOT EXISTS idx_user_tags_tag ON user_tags (tag);

CREATE TABLE IF NOT EXISTS entity_aliases (
    canonical TEXT NOT NULL,
    alias     TEXT NOT NULL,
    kind      TEXT NOT NULL,
    PRIMARY KEY (alias, kind)
);

CREATE TABLE IF NOT EXISTS destinations (
    id        TEXT PRIMARY KEY,
    user_id   TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind      TEXT NOT NULL,
    config    TEXT NOT NULL DEFAULT '{}',
    enabled   INTEGER NOT NULL DEFAULT 1,
    created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS delivery_queue (
    id             TEXT PRIMARY KEY,
    destination_id TEXT NOT NULL REFERENCES destinations(id) ON DELETE CASCADE,
    listen_id      TEXT,
    payload        TEXT NOT NULL,
    attempts       INTEGER NOT NULL DEFAULT 0,
    next_attempt   INTEGER NOT NULL,
    created_at     INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS delivery_dlq (
    id             TEXT PRIMARY KEY,
    destination_id TEXT NOT NULL,
    listen_id      TEXT,
    payload        TEXT NOT NULL,
    last_error     TEXT NOT NULL,
    created_at     INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS imports (
    id         TEXT PRIMARY KEY,
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    source     TEXT NOT NULL,
    status     TEXT NOT NULL DEFAULT 'pending',
    checkpoint TEXT,
    dry_run    INTEGER NOT NULL DEFAULT 0,
    report     TEXT,
    created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS aggregate_daily (
    user_id   TEXT NOT NULL,
    day       TEXT NOT NULL,
    artist    TEXT NOT NULL,
    track     TEXT NOT NULL,
    plays     INTEGER NOT NULL,
    PRIMARY KEY (user_id, day, artist, track)
);

CREATE TABLE IF NOT EXISTS plugin_installs (
    plugin_id  TEXT PRIMARY KEY,
    enabled    INTEGER NOT NULL DEFAULT 1,
    config     TEXT NOT NULL DEFAULT '{}',
    installed_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS web_sessions (
    id         TEXT PRIMARY KEY,
    data       TEXT NOT NULL,
    expiry     INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS notifications (
    id         TEXT PRIMARY KEY,
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind       TEXT NOT NULL,
    text       TEXT NOT NULL,
    read_at    INTEGER,
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_notifications_user ON notifications (user_id, created_at DESC);

CREATE TABLE IF NOT EXISTS oauth_clients (
    client_id     TEXT PRIMARY KEY,
    secret_hash   TEXT NOT NULL,
    name          TEXT NOT NULL,
    owner_id      TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    redirect_uris TEXT NOT NULL DEFAULT '[]',
    created_at    INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS oauth_codes (
    code_hash    TEXT PRIMARY KEY,
    client_id    TEXT NOT NULL REFERENCES oauth_clients(client_id) ON DELETE CASCADE,
    user_id      TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    redirect_uri TEXT NOT NULL,
    challenge    TEXT,
    scopes       TEXT NOT NULL DEFAULT 'scrobble',
    expires_at   INTEGER NOT NULL,
    used_at      INTEGER
);

CREATE TABLE IF NOT EXISTS audit_log (
    id        TEXT PRIMARY KEY,
    user_id   TEXT,
    action    TEXT NOT NULL,
    detail    TEXT NOT NULL DEFAULT '{}',
    created_at INTEGER NOT NULL
);
"#;

/// Apply the Solo (SQLite) schema plus additive migrations for databases
/// created by older releases. Idempotent: every step is safe to re-run.
pub async fn setup_sqlite(db: &Db) -> Result<(), DbError> {
    for stmt in SCHEMA_SQL.split(';') {
        let stmt = stmt.trim();
        if stmt.is_empty() {
            continue;
        }
        // Audited: statements come from the hardcoded SCHEMA_SQL above.
        sqlx::query(sqlx::AssertSqlSafe(stmt))
            .execute(db.pool())
            .await
            .map_err(DbError::Sqlx)?;
    }
    // Columns added after the table was created: backfill pre-existing files.
    const COLUMNS: &[(&str, &str)] = &[
        ("avatar", "TEXT"),
        ("suspended_at", "INTEGER"),
        ("approved_at", "INTEGER"),
        ("appearance_font", "TEXT NOT NULL DEFAULT ''"),
        (
            "appearance_font_provider",
            "TEXT NOT NULL DEFAULT 'coollabs'",
        ),
        ("appearance_background_url", "TEXT"),
        (
            "appearance_background_kind",
            "TEXT NOT NULL DEFAULT 'image'",
        ),
        ("appearance_background_dim", "INTEGER NOT NULL DEFAULT 60"),
        ("appearance_card_transparency", "INTEGER NOT NULL DEFAULT 0"),
        ("appearance_align", "TEXT NOT NULL DEFAULT 'center'"),
    ];
    for (column, ty) in COLUMNS {
        if add_column_if_missing(db, "users", column, ty).await? && *column == "approved_at" {
            // Accounts created before approval existed are grandfathered in.
            // Runs exactly once (when the column is created), so later
            // pending signups (approved_at NULL) are never auto-approved.
            sqlx::query("UPDATE users SET approved_at = created_at WHERE approved_at IS NULL")
                .execute(db.pool())
                .await
                .map_err(DbError::Sqlx)?;
        }
    }
    Ok(())
}

/// Add the column when missing; returns true when it was created.
async fn add_column_if_missing(
    db: &Db,
    table: &str,
    column: &str,
    ty: &str,
) -> Result<bool, DbError> {
    // Audited: `table`/`column`/`ty` are hardcoded internal names from the
    // COLUMNS table above, never user input (identifiers cannot be bound).
    let existing: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT name FROM pragma_table_info('{table}')"
    )))
    .fetch_all(db.pool())
    .await
    .map_err(DbError::Sqlx)?;
    if existing.iter().any(|name| name == column) {
        return Ok(false);
    }
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "ALTER TABLE {table} ADD COLUMN {column} {ty}"
    )))
    .execute(db.pool())
    .await
    .map_err(DbError::Sqlx)?;
    Ok(true)
}
