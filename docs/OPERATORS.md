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
  an app password (mint via `POST /api/v1/session/login`, then create one per
  client — app-password management endpoints TBD, use PATs meanwhile)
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
  -d '{"source":"lastfm","username":"...","api_key":"..."}'
```

Dry-run first with `"dry_run": true`. Checkpoints resume automatically on the
next call for the same import.

## Troubleshooting

- `401 Invalid session key` → re-auth; `sk` may have been revoked.
- `Account temporarily locked` → 5 bad mobile-auth attempts; wait 15 min.
- Delivery queue stuck → `delivery_dlq` rows hold the last error per
  destination; fix credentials, then re-enqueue via the destinations API.
- Provider 429s → circuit opens for 60 s and the chain falls through to the
  next provider; check `/api/v1/metadata/providers` for health.
