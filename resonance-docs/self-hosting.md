# Self-hosting Resonance

This guide covers the currently supported **Solo** deployment: one Resonance
server process and a persistent SQLite database. Docker Compose builds and runs
the API server. It does **not** build or serve the Next.js web UI; instructions
for running that separately are below.

## Before you expose it

> **Registration warning:** open registration is enabled by default. An admin
> can close it at runtime, cap total users, or require approval for new
> signups from the Admin panel (Server controls). Until you have done so,
> keep a new instance on localhost or a private network (for example,
> Tailscale) unless you have independently restricted registration at your
> reverse proxy.

The server does not terminate HTTPS. Do not expose the API or web UI directly to
the public internet over plain HTTP: session tokens and client credentials
must be protected in transit. Put a TLS-terminating reverse proxy in front and
use a firewall to limit direct access to the backend port.

## Requirements

- Docker Engine with the Compose plugin, or a Rust toolchain to run from source.
- A persistent disk for the SQLite database.
- For a public deployment: a domain, TLS-capable reverse proxy, and firewall.

## Start the API with Docker Compose

From the repository root:

```sh
docker compose up -d --build
docker compose logs -f app
```

The Compose service builds the `resonance` image locally, publishes port 4040,
and stores the database in the `resonance-data` named volume at
`/data/resonance.sqlite` inside the container. Check that the service responds:

```sh
curl -fsS http://127.0.0.1:4040/healthz
```

The response should be `ok`. OpenAPI is available at
`http://127.0.0.1:4040/api/v1/openapi.json`; the API reference is at
`http://127.0.0.1:4040/docs`.

The default Compose port mapping listens on all host interfaces. For a
localhost-only backend behind a reverse proxy on the same machine, change the
mapping in `docker-compose.yml` to:

```yaml
ports:
  - "127.0.0.1:4040:4040"
```

For LAN-only or tailnet access, restrict port 4040 with the host firewall to
the network you intend to trust. Do not use the sample's all-interface mapping
as an internet security boundary.

## Create the first administrator

The first account created in an empty database is assigned the `admin` role.
Create it inside the running container so the command uses the same database
volume as the server:

```sh
docker compose exec app resonance admin create-user <username> '<strong-password>' \
  --db /data/resonance.sqlite
```

Replace the placeholders; do not use the literal example password. Passwords
passed as command-line arguments can be visible briefly to other local
processes and may be saved in shell history, so run this on a trusted host and
use your shell's history-safe secret-entry method.

Open registration remains enabled after this step. Creating an administrator
does not close public registration — close it (or set a user cap / approval
requirement) from the Admin panel under Server controls.

## Run the web UI separately (optional)

The Compose file currently runs only the Rust API. To run the Next.js UI on the
same host, install and build it from the repository:

```sh
cd web
npm ci
npm run build
RESONANCE_API_ORIGIN=http://127.0.0.1:4040 npm run start -- --hostname 127.0.0.1 --port 3000
```

The UI's same-origin API requests are proxied by Next.js to
`RESONANCE_API_ORIGIN`. Keep that server-side destination pointed at the Rust
API. Leave `NEXT_PUBLIC_API_URL` unset to use the same-origin proxy; setting it
overrides that behavior in the browser.

For a public deployment, serve the web UI and API behind HTTPS. If using
separate hostnames, a reverse proxy can send the UI hostname to port 3000 and
scrobbling clients to port 4040. Keep both upstream ports private to the host
or trusted network. Apply the registration warning above to every public route
that can reach `POST /api/v1/users`.

## Connect scrobbling clients

Point clients at the server's HTTPS hostname (or its private HTTP address):

- Last.fm 2.0-compatible clients: `/2.0/`
- GNU FM / Audioscrobbler 1.2 clients: `/scrobbler/`
- ListenBrainz-compatible clients: `/1/`
- Native REST API: `/api/v1/`

The production default verifies Last.fm-style API signatures. The
`--relaxed-signature` option is for local development and should not be enabled
on a publicly reachable instance. For clients that need their own Last.fm-style
key and secret, create a client and store the generated credentials securely:

```sh
docker compose exec app resonance admin create-client "living-room player" \
  --db /data/resonance.sqlite
```

The command prints the key and secret; save them securely.

## Updates and persistence

Back up the database before updating. Then pull the source revision you want
and rebuild the local image. To run the Community profile against Postgres
instead of SQLite, start the `community` profile (it applies the versioned
Postgres migrations on boot) and point `DATABASE_URL` at it — or pass
`--database-url` to the binary. To carry a Solo SQLite file over, run
`resonance admin import-sqlite /data/resonance.sqlite` inside the app
container after pointing it at Postgres:

```sh
docker compose up -d --build
docker compose logs -f app
```

The named volume survives container rebuilds and `docker compose down`. **Do
not** add `-v` to `docker compose down` unless you intend to delete the database
volume.

For a simple offline backup:

```sh
docker compose stop app
docker compose cp app:/data/resonance.sqlite ./resonance-backup.sqlite
docker compose start app
```

Store backups outside the machine running Resonance and periodically verify
that a backup can be opened or restored. For more backup and maintenance
options, see [Operator notes](../docs/OPERATORS.md#backups).

## Run directly from source

For a single-host development or private instance, install Rust and run:

```sh
cargo build --release -p resonance
./target/release/resonance admin create-user <username> '<strong-password>' \
  --db ./resonance.sqlite
./target/release/resonance all-in-one \
  --listen 127.0.0.1:4040 \
  --db ./resonance.sqlite
```

The binary defaults to `127.0.0.1:4040`, strict signature verification, and
open registration. Keep the listener on loopback unless a trusted reverse
proxy or private network needs to reach it. The `--relaxed-signature` flag is
not suitable for a public server.

## Troubleshooting

- **Health check fails:** inspect `docker compose logs app`; confirm port 4040
  is free and the container can write to `/data`.
- **Database appears empty after a rebuild:** confirm the `resonance-data`
  volume is mounted and you did not run `docker compose down -v`.
- **Client authentication fails:** check the client's protocol endpoint and
  credentials. Keep relaxed-signature mode off in production.
- **Web UI cannot reach the API:** make sure the Next.js server can reach the
  configured `RESONANCE_API_ORIGIN`, and that `NEXT_PUBLIC_API_URL` is not
  overriding same-origin requests with a browser-local address.
- **Public signups are a concern:** restrict `POST /api/v1/users` at the
  reverse proxy or keep the instance private until the server has a supported
  registration-disable setting.

For client setup, backup details, and maintenance commands, see
[Operator notes](../docs/OPERATORS.md).
