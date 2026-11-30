-- Core tables for the Community/Public (PostgreSQL) profile.
-- Epoch timestamps are BIGINT, boolean flags are SMALLINT, counters are
-- INTEGER (so SUM() stays int8 and decodes to i64 with the shared query
-- set). Case-insensitive username handling uses lower() + a unique index
-- instead of SQLite's COLLATE NOCASE (migration plan §5).
--
-- NOTE: partitioning listens by RANGE (listened_at) is deferred until a
-- live-Postgres rehearsal can verify partition DDL, pruning, and the
-- maintenance job. The table below keeps the same columns and a matching
-- unique index, so partitioning can be adopted without query changes.

CREATE TABLE users (
    id             TEXT PRIMARY KEY,
    username       TEXT NOT NULL,
    display_name   TEXT NOT NULL,
    avatar         TEXT,
    password_hash  TEXT NOT NULL,
    email          TEXT,
    country        TEXT,
    timezone       TEXT,
    privacy_profile    SMALLINT NOT NULL DEFAULT 0,
    privacy_history    SMALLINT NOT NULL DEFAULT 0,
    privacy_nowplaying SMALLINT NOT NULL DEFAULT 1,
    scrobble_count INTEGER NOT NULL DEFAULT 0,
    phase          TEXT NOT NULL DEFAULT 'cold',
    role           TEXT NOT NULL DEFAULT 'user',
    suspended_at   BIGINT,
    created_at     BIGINT NOT NULL,
    approved_at    BIGINT,
    appearance_font TEXT NOT NULL DEFAULT '',
    appearance_font_provider TEXT NOT NULL DEFAULT 'coollabs',
    appearance_background_url TEXT,
    appearance_background_kind TEXT NOT NULL DEFAULT 'image',
    appearance_background_dim INTEGER NOT NULL DEFAULT 60,
    appearance_card_transparency INTEGER NOT NULL DEFAULT 0,
    appearance_align TEXT NOT NULL DEFAULT 'center'
);
CREATE UNIQUE INDEX users_username_lower_idx ON users (lower(username));

CREATE TABLE instance_settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE app_passwords (
    id           TEXT PRIMARY KEY,
    user_id      TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    label        TEXT NOT NULL,
    token_hash   TEXT NOT NULL,
    md5_verifier TEXT NOT NULL,
    created_at   BIGINT NOT NULL,
    revoked_at   BIGINT
);

CREATE TABLE auth_tokens (
    token_hash TEXT PRIMARY KEY,
    user_id    TEXT REFERENCES users(id) ON DELETE CASCADE,
    api_key    TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    expires_at BIGINT NOT NULL,
    consumed_at BIGINT
);

CREATE TABLE sessions (
    sk_hash    TEXT PRIMARY KEY,
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    api_key    TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    revoked_at BIGINT
);
CREATE INDEX idx_sessions_user ON sessions (user_id);

CREATE TABLE api_clients (
    api_key     TEXT PRIMARY KEY,
    secret      TEXT NOT NULL,
    name        TEXT NOT NULL,
    disabled_at BIGINT
);

CREATE TABLE personal_access_tokens (
    token_hash TEXT PRIMARY KEY,
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    label      TEXT NOT NULL,
    scopes     TEXT NOT NULL DEFAULT 'scrobble',
    created_at BIGINT NOT NULL,
    revoked_at BIGINT
);
CREATE INDEX idx_personal_access_tokens_user ON personal_access_tokens (user_id);

CREATE TABLE api_keys (
    id           TEXT PRIMARY KEY,
    user_id      TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    label        TEXT NOT NULL,
    prefix       TEXT NOT NULL,
    key_hash     TEXT NOT NULL UNIQUE,
    scopes       TEXT NOT NULL DEFAULT '*',
    created_at   BIGINT NOT NULL,
    last_used_at BIGINT,
    revoked_at   BIGINT
);
CREATE INDEX idx_api_keys_user ON api_keys (user_id);

CREATE TABLE listens (
    id               TEXT PRIMARY KEY,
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
    UNIQUE (user_id, dedupe_key, listened_at)
);
CREATE INDEX idx_listens_user_time ON listens (user_id, listened_at DESC, id DESC);
CREATE INDEX idx_listens_recording ON listens (recording_id, listened_at DESC);

CREATE TABLE recommendation_seeds (
    user_id      TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    genres_json  TEXT NOT NULL DEFAULT '[]',
    artists_json TEXT NOT NULL DEFAULT '[]',
    updated_at   BIGINT NOT NULL
);

CREATE TABLE recommendation_tracks (
    track_key       TEXT PRIMARY KEY,
    artist          TEXT NOT NULL,
    title           TEXT NOT NULL,
    album           TEXT,
    genres_json     TEXT NOT NULL DEFAULT '[]',
    tags_json       TEXT NOT NULL DEFAULT '[]',
    release_year    INTEGER,
    duration_ms     INTEGER,
    first_seen_at   BIGINT NOT NULL,
    metadata_source TEXT
);
CREATE INDEX idx_recommendation_tracks_artist ON recommendation_tracks (artist);

CREATE TABLE recommendation_embeddings (
    track_key  TEXT PRIMARY KEY REFERENCES recommendation_tracks(track_key) ON DELETE CASCADE,
    model      TEXT NOT NULL,
    vector_json TEXT NOT NULL,
    updated_at BIGINT NOT NULL
);

CREATE TABLE recommendation_profiles (
    user_id      TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    model        TEXT NOT NULL,
    vector_json  TEXT NOT NULL,
    source_count INTEGER NOT NULL,
    updated_at   BIGINT NOT NULL
);

CREATE TABLE recommendation_cache (
    user_id       TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    response_json TEXT NOT NULL,
    expires_at    BIGINT NOT NULL
);

CREATE TABLE loves (
    user_id      TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    artist       TEXT NOT NULL,
    track        TEXT NOT NULL,
    recording_id TEXT,
    created_at   BIGINT NOT NULL,
    PRIMARY KEY (user_id, artist, track)
);

CREATE TABLE nowplaying (
    user_id    TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    artist     TEXT NOT NULL,
    track      TEXT NOT NULL,
    album      TEXT,
    started_at BIGINT NOT NULL,
    expires_at BIGINT NOT NULL
);

CREATE TABLE follows (
    follower_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    followed_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    approved_at BIGINT,
    created_at  BIGINT NOT NULL,
    PRIMARY KEY (follower_id, followed_id)
);

CREATE TABLE blocks (
    blocker_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    blocked_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at BIGINT NOT NULL,
    PRIMARY KEY (blocker_id, blocked_id)
);

CREATE TABLE user_rules (
    id          TEXT PRIMARY KEY,
    user_id     TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    field       TEXT NOT NULL,
    pattern     TEXT NOT NULL,
    action      TEXT NOT NULL DEFAULT 'replace',
    replacement TEXT NOT NULL DEFAULT '',
    position    INTEGER NOT NULL DEFAULT 0,
    enabled     SMALLINT NOT NULL DEFAULT 1,
    created_at  BIGINT NOT NULL
);
CREATE INDEX idx_user_rules ON user_rules (user_id, position);

CREATE TABLE user_tags (
    user_id       TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    entity_type   TEXT NOT NULL,
    entity_artist TEXT NOT NULL,
    entity_name   TEXT NOT NULL,
    tag           TEXT NOT NULL,
    created_at    BIGINT NOT NULL,
    PRIMARY KEY (user_id, entity_type, entity_artist, entity_name, tag)
);
CREATE INDEX idx_user_tags_entity ON user_tags (entity_type, entity_artist, entity_name);
CREATE INDEX idx_user_tags_tag ON user_tags (tag);

CREATE TABLE entity_aliases (
    canonical TEXT NOT NULL,
    alias     TEXT NOT NULL,
    kind      TEXT NOT NULL,
    PRIMARY KEY (alias, kind)
);

CREATE TABLE destinations (
    id         TEXT PRIMARY KEY,
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind       TEXT NOT NULL,
    config     TEXT NOT NULL DEFAULT '{}',
    enabled    SMALLINT NOT NULL DEFAULT 1,
    created_at BIGINT NOT NULL
);

CREATE TABLE delivery_queue (
    id             TEXT PRIMARY KEY,
    destination_id TEXT NOT NULL REFERENCES destinations(id) ON DELETE CASCADE,
    listen_id      TEXT,
    payload        TEXT NOT NULL,
    attempts       INTEGER NOT NULL DEFAULT 0,
    next_attempt   BIGINT NOT NULL,
    created_at     BIGINT NOT NULL
);

CREATE TABLE delivery_dlq (
    id             TEXT PRIMARY KEY,
    destination_id TEXT NOT NULL,
    listen_id      TEXT,
    payload        TEXT NOT NULL,
    last_error     TEXT NOT NULL,
    created_at     BIGINT NOT NULL
);

CREATE TABLE imports (
    id         TEXT PRIMARY KEY,
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    source     TEXT NOT NULL,
    status     TEXT NOT NULL DEFAULT 'pending',
    checkpoint TEXT,
    dry_run    SMALLINT NOT NULL DEFAULT 0,
    report     TEXT,
    created_at BIGINT NOT NULL
);

CREATE TABLE aggregate_daily (
    user_id TEXT NOT NULL,
    day     TEXT NOT NULL,
    artist  TEXT NOT NULL,
    track   TEXT NOT NULL,
    plays   INTEGER NOT NULL,
    PRIMARY KEY (user_id, day, artist, track)
);

CREATE TABLE plugin_installs (
    plugin_id    TEXT PRIMARY KEY,
    enabled      SMALLINT NOT NULL DEFAULT 1,
    config       TEXT NOT NULL DEFAULT '{}',
    installed_at BIGINT NOT NULL
);

CREATE TABLE web_sessions (
    id     TEXT PRIMARY KEY,
    data   TEXT NOT NULL,
    expiry BIGINT NOT NULL
);

CREATE TABLE notifications (
    id         TEXT PRIMARY KEY,
    user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind       TEXT NOT NULL,
    text       TEXT NOT NULL,
    read_at    BIGINT,
    created_at BIGINT NOT NULL
);
CREATE INDEX idx_notifications_user ON notifications (user_id, created_at DESC);

CREATE TABLE oauth_clients (
    client_id     TEXT PRIMARY KEY,
    secret_hash   TEXT NOT NULL,
    name          TEXT NOT NULL,
    owner_id      TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    redirect_uris TEXT NOT NULL DEFAULT '[]',
    created_at    BIGINT NOT NULL
);

CREATE TABLE oauth_codes (
    code_hash    TEXT PRIMARY KEY,
    client_id    TEXT NOT NULL REFERENCES oauth_clients(client_id) ON DELETE CASCADE,
    user_id      TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    redirect_uri TEXT NOT NULL,
    challenge    TEXT,
    scopes       TEXT NOT NULL DEFAULT 'scrobble',
    expires_at   BIGINT NOT NULL,
    used_at      BIGINT
);

CREATE TABLE audit_log (
    id         TEXT PRIMARY KEY,
    user_id    TEXT,
    action     TEXT NOT NULL,
    detail     TEXT NOT NULL DEFAULT '{}',
    created_at BIGINT NOT NULL
);
