# Resonance task runner. `just --list` shows everything.
#
# Config via environment: RESONANCE_DB, RESONANCE_API_PORT, RESONANCE_WEB_PORT.
# Examples:
#   just dev-api                      # backend on :4040 (blocking)
#   just dev-web                      # frontend on :3000 (blocking, needs backend)
#   just seed                         # demo user + scrobbles (needs backend)
#   just e2e                          # full browser pass on temp ports + temp db

db := env("RESONANCE_DB", "resonance.sqlite")
api_port := env("RESONANCE_API_PORT", "4040")
web_port := env("RESONANCE_WEB_PORT", "3000")
api_url := "http://127.0.0.1:" + api_port
web_url := "http://127.0.0.1:" + web_port

default:
    @just --list

# ---- setup & build -------------------------------------------------------

# Install frontend dependencies.
setup:
    cd web && npm ci --no-audit --no-fund

# Build the backend (all crates).
build:
    cargo build --workspace

# Typecheck + production-build the frontend.
build-web:
    cd web && npx tsc --noEmit && npm run build

# ---- dev -----------------------------------------------------------------

# Run the backend (blocking). Point scrobblers at the api_url (default :4040).
dev-api:
    cargo run -p resonance -- all-in-one \
        --listen 127.0.0.1:{{api_port}} --db {{db}} \
        --relaxed-signature --registration-open

# Run the frontend dev server (blocking). Needs the backend up.
dev-web:
    cd web && NEXT_PUBLIC_API_URL={{api_url}} npm run dev -- --port {{web_port}}

# ---- quality gates --------------------------------------------------------

# Backend unit + integration tests.
test:
    cargo test --workspace

# Frontend typecheck.
test-web:
    cd web && npx tsc --noEmit

# Clippy, zero warnings.
lint:
    cargo clippy --workspace --all-targets -- -D warnings

# Check formatting.
fmt:
    cargo fmt --all -- --check

# ---- admin (no server needed; operates on the db file) --------------------

# Create a user (first user becomes admin).
admin-create-user username password:
    cargo run -q -p resonance -- admin create-user {{username}} {{password}} --db {{db}}

# Register an API client (own Last.fm-style key + secret).
admin-create-client name:
    cargo run -q -p resonance -- admin create-client {{name}} --db {{db}}

# Rebuild derived aggregates from the listen log.
rebuild-stats user="":
    cargo run -q -p resonance -- admin rebuild-stats --db {{db}} {{if user == "" { "" } else { "--user " + user } }}

# Pump the outbound delivery queue once.
deliver-once:
    cargo run -q -p resonance -- admin deliver-once --db {{db}}

# Set a temporary now-playing track using RESONANCE_TEST_API_KEY from .env.
# Run with: just --dotenv-path .env test-now-playing
@test-now-playing:
    #!/usr/bin/env bash
    set -euo pipefail
    : "${RESONANCE_TEST_API_KEY:?Set RESONANCE_TEST_API_KEY in .env}"
    api_key="$RESONANCE_TEST_API_KEY"
    unset RESONANCE_TEST_API_KEY
    curl --fail-with-body --silent --show-error \
        -X POST "{{api_url}}/api/v1/users/knucklehead/nowplaying" \
        --config <(printf 'header = "Authorization: Bearer %s"\n' "$api_key") \
        -H "Content-Type: application/json" \
        --data '{"artist":"Dua Lipa","track":"Houdini"}'
    printf '\n'

# ---- demo seed (needs the backend running) --------------------------------

# Create a demo user and scrobble a few tracks (idempotent).
seed user="demouser" password="demoPW123456":
    #!/usr/bin/env bash
    set -euo pipefail
    cargo run -q -p resonance -- admin create-user {{user}} {{password}} --db {{db}} >/dev/null 2>&1 || true
    TOKEN=$(curl -s -X POST {{api_url}}/api/v1/session/login \
        -H 'Content-Type: application/json' \
        -d '{"username":"{{user}}","password":"{{password}}"}' | python3 -c "import sys,json;print(json.load(sys.stdin)['token'])")
    for t in "Slowdive|Alison|Souvlaki" "My Bloody Valentine|Only Shallow|Loveless" "Ride|Vapour Trail|"; do \
        IFS='|' read -r artist track album <<< "$t"; \
        curl -s -X POST {{api_url}}/api/v1/users/{{user}}/listens \
            -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
            -d "{\"artist\":\"$artist\",\"track\":\"$track\",\"album\":\"$album\"}" > /dev/null; \
        sleep 1.1; \
    done
    echo "seeded {{user}}"

# ---- browser end-to-end (headless Chromium, temp ports + temp db) ---------

# Full pass: backend + frontend + seeded data + web/e2e/smoke.mjs. Cleans up.
e2e user="e2euser" password="e2ePW123456":
    #!/usr/bin/env bash
    set -euo pipefail
    cargo build -q -p resonance
    E2EDB="$(mktemp /tmp/resonance-e2e-XXXX.sqlite)"
    export RESONANCE_API_PORT=4444 RESONANCE_WEB_PORT=3001
    API="http://127.0.0.1:4444"; WEB="http://127.0.0.1:3001"
    # Clear stale listeners from killed runs so our servers can bind.
    for p in 4444 3001; do \
        for pid in $(ss -ltnp 2>/dev/null | grep ":$p " | grep -oP "pid=\K\d+" | sort -u); do \
            kill $pid 2>/dev/null; \
        done; \
    done
    ./target/debug/resonance admin create-user {{user}} {{password}} --db "$E2EDB" >/dev/null
    ./target/debug/resonance all-in-one --listen 127.0.0.1:4444 --db "$E2EDB" --relaxed-signature &>/tmp/resonance-e2e-api.log &
    API_PID=$!
    cleanup() { kill $API_PID $WEB_PID 2>/dev/null; rm -f "$E2EDB"; rm -rf web/.next-e2e; }
    trap cleanup EXIT
    for i in $(seq 1 30); do curl -sf "$API/healthz" >/dev/null && break; sleep 1; done
    TOKEN=$(curl -s -X POST $API/api/v1/session/login \
        -H 'Content-Type: application/json' \
        -d '{"username":"{{user}}","password":"{{password}}"}' | python3 -c "import sys,json;print(json.load(sys.stdin)['token'])")
    for t in "Slowdive|Alison|Souvlaki" "My Bloody Valentine|Only Shallow|Loveless"; do \
        IFS='|' read -r artist track album <<< "$t"; \
        curl -s -X POST $API/api/v1/users/{{user}}/listens \
            -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
            -d "{\"artist\":\"$artist\",\"track\":\"$track\",\"album\":\"$album\"}" > /dev/null; \
        sleep 1.1; \
    done
    curl -s -X POST $API/1/submit-listens \
        -H "Authorization: Token $TOKEN" -H 'Content-Type: application/json' \
        -d '{"listen_type":"playing_now","payload":[{"track_metadata":{"artist_name":"Slowdive","track_name":"Alison"}}]}' > /dev/null
    cd web && NEXT_PUBLIC_API_URL=$API NEXT_DIST_DIR=.next-e2e npm run dev -- --port 3001 &>/tmp/resonance-e2e-web.log &
    WEB_PID=$!
    for i in $(seq 1 60); do curl -sf "$WEB/login" >/dev/null && break; sleep 2; done
    WEB_URL=$WEB E2E_USER={{user}} E2E_PASSWORD={{password}} node web/e2e/smoke.mjs

# ---- production preview (blocking; Ctrl-C stops everything) ---------------

# Backend (release) + production frontend build on the standard ports.
preview:
    #!/usr/bin/env bash
    set -euo pipefail
    cargo build -q --release -p resonance
    ./target/debug/resonance all-in-one --listen 127.0.0.1:{{api_port}} \
        --db {{db}} --relaxed-signature &>/tmp/resonance-preview-api.log &
    API_PID=$!
    cd web && NEXT_PUBLIC_API_URL={{api_url}} npm run start -- --port {{web_port}} &>/tmp/resonance-preview-web.log &
    WEB_PID=$!
    trap 'kill $API_PID $WEB_PID 2>/dev/null' EXIT INT TERM
    echo "preview at {{web_url}} (api {{api_url}})"
    wait

# ---- docker ---------------------------------------------------------------

docker-up:
    docker compose up -d --build

docker-down:
    docker compose down

docker-logs:
    docker compose logs -f

# ---- cleanup ---------------------------------------------------------------

clean:
    cargo clean
    rm -rf web/.next
