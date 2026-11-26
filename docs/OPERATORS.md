# Resonance operations (Solo profile)

## First boot

```sh
cargo run -p resonance -- admin create-user <name> <password>
cargo run -p resonance -- all-in-one --db resonance.sqlite
# or: docker compose up -d
```

The first user becomes admin. Point scrobblers at `http://host:4040`:

- Last.fm 2.0 clients → `/2.0/` (set API key to anything in relaxed mode, or
  register an own key with `admin create-client`)
- AS 1.2 / GNU FM clients → `/scrobbler/` (handshake `?hs=true…`), password =
  an app password (sign in via `POST /api/v1/session/login`, then create one
  per client in account settings)
- ListenBrainz clients → `/1/` with `Authorization: Token <PAT>`

## API keys & docs

The generated OpenAPI document is at `http://host:4040/api/v1/openapi.json`
and the Swagger UI at `http://host:4040/docs`.

Mint a per-account key (shown once, stored hashed), then use it as
`Authorization: Bearer` or `X-API-Key`:

```sh
curl -s /api/v1/users/<u>/api-keys -H "Authorization: Bearer <PAT>" \
  -d '{"label":"laptop","scopes":"*"}'
curl -s /api/v1/users/<u>/profile -H "X-API-Key: rk_..."
curl -s /api/v1/users/<u>/api-keys -H "Authorization: Bearer <PAT>"
curl -s -X DELETE /api/v1/users/<u>/api-keys/<id> -H "Authorization: Bearer <PAT>"
```

API keys with the `scrobble` scope can set a temporary now-playing track.
It defaults to a three-minute expiry; pass `expires_in` in seconds to override it
(1–86400 seconds):

```sh
curl -X POST /api/v1/users/<u>/nowplaying \
  -H "Authorization: Bearer <SCROBBLE_API_KEY>" \
  -H "Content-Type: application/json" \
  -d '{"artist":"Dua Lipa","track":"Houdini","expires_in":300}'
```

## Backups

SQLite file + nothing else:

```sh
sqlite3 resonance.sqlite ".backup resonance-backup.sqlite"
```

S3/offline copies: ship the JSONL export (`GET /api/v1/users/<u>/export?format=jsonl`).

## Maintenance jobs (cron)

```sh
# Outbound destination pump (the server also runs one every 30 s in-process)
resonance admin deliver-once --db resonance.sqlite
# Rebuild derived aggregates after imports or merges
resonance admin rebuild-stats --db resonance.sqlite
```

## Importing history

```sh
curl -X POST /api/v1/users/<u>/imports -H "Authorization: Bearer <PAT>" \
  -H "Content-Type: application/json" \
  -d '{"source":"lastfm","username":"...","api_key":"..."}'

curl /api/v1/users/<u>/imports -H "Authorization: Bearer <PAT>"
```

Use `"source":"librefm"` for Libre.fm; Libre.fm requires only a username, while
Last.fm also requires an API key. The import API returns `202 Accepted`
with an `import_id`; poll the imports endpoint to see `pending`, `running`,
`completed`, or `failed` status and per-page progress. All history pages are
fetched automatically. Credentials are used for that run and are not saved.
Dry-run first with `"dry_run": true`. If the server stops during an import,
the job is marked failed on restart; start another import to retry. Listen
deduplication makes that retry safe.

## Troubleshooting

- `401 Invalid session key` → re-auth; `sk` may have been revoked.
- `Account temporarily locked` → 5 bad mobile-auth attempts; wait 15 min.
- Delivery queue stuck → `delivery_dlq` rows hold the last error per
  destination; fix credentials, then re-enqueue via the destinations API.
- Provider 429s → circuit opens for 60 s and the chain falls through to the
  next provider; check `/api/v1/metadata/providers` for health.
