#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
GENERATED_DIR="${SCRIPT_DIR}/generated"
PROFILE_DIR="${SCRIPT_DIR}/profile"

export HARNESS_UID="$(id -u)"
export HARNESS_GID="$(id -g)"

LEGACY_URL="http://localhost:8008"
MAS_HOMESERVER_URL="http://localhost:8009"
MAS_ISSUER_URL="http://localhost:8080"
TEST_USER="alice"
TEST_PASS="password123"

detect_compose() {
    if command -v docker >/dev/null 2>&1 && docker compose version >/dev/null 2>&1; then
        COMPOSE=(docker compose -f "${SCRIPT_DIR}/docker-compose.yml" --project-name constellation-login-harness)
    elif command -v podman >/dev/null 2>&1 && podman compose version >/dev/null 2>&1; then
        COMPOSE=(podman compose -f "${SCRIPT_DIR}/docker-compose.yml" --project-name constellation-login-harness)
    elif command -v docker-compose >/dev/null 2>&1; then
        COMPOSE=(docker-compose -f "${SCRIPT_DIR}/docker-compose.yml" -p constellation-login-harness)
    else
        echo "Error: neither 'docker compose' nor 'podman compose' is available." >&2
        exit 1
    fi
}

wait_http() {
    local name="$1"
    local url="$2"
    local attempts="${3:-60}"

    printf "Waiting for %s (%s)..." "${name}" "${url}"
    for ((i = 1; i <= attempts; i++)); do
        if curl -fsS "${url}" >/dev/null 2>&1; then
            echo " ready."
            return 0
        fi
        sleep 1
        printf "."
    done
    echo " timed out!" >&2
    return 1
}

bootstrap_configs() {
    mkdir -p "${GENERATED_DIR}/synapse-legacy" "${GENERATED_DIR}/synapse-mas" "${GENERATED_DIR}/mas"

    if [[ ! -f "${GENERATED_DIR}/synapse-legacy/legacy.localhost.signing.key" ]]; then
        echo "Generating signing key for synapse-legacy..."
        "${COMPOSE[@]}" run --rm --no-deps --user "${HARNESS_UID}:${HARNESS_GID}" --entrypoint python synapse-legacy \
            -m synapse.app.homeserver --config-path /data/homeserver.yaml --generate-keys
    fi

    if [[ ! -f "${GENERATED_DIR}/synapse-mas/mas.localhost.signing.key" ]]; then
        echo "Generating signing key for synapse-mas..."
        "${COMPOSE[@]}" run --rm --no-deps --user "${HARNESS_UID}:${HARNESS_GID}" --entrypoint python synapse-mas \
            -m synapse.app.homeserver --config-path /data/homeserver.yaml --generate-keys
    fi

    if [[ ! -f "${GENERATED_DIR}/mas/base.yaml" ]]; then
        echo "Generating base MAS cryptographic keys/config..."
        "${COMPOSE[@]}" run --rm --no-deps mas config generate > "${GENERATED_DIR}/mas/base.yaml"
    fi

    echo "Validating merged MAS config..."
    "${COMPOSE[@]}" run --rm --no-deps mas config check \
        --config=/etc/mas/base.yaml \
        --config=/etc/mas/overlay.yaml
}

seed_users() {
    echo "Seeding test user '${TEST_USER}' on synapse-legacy..."
    # register_new_matrix_user exits non-zero if the user already exists; treat that as idempotent.
    "${COMPOSE[@]}" exec -T synapse-legacy register_new_matrix_user \
        -u "${TEST_USER}" \
        -p "${TEST_PASS}" \
        --no-admin \
        -c /data/homeserver.yaml \
        http://localhost:8008 2>&1 | grep -v "User ID already taken" || true

    echo "Seeding test user '${TEST_USER}' on MAS..."
    "${COMPOSE[@]}" exec -T mas mas-cli manage register-user \
        --config=/etc/mas/base.yaml \
        --config=/etc/mas/overlay.yaml \
        --yes \
        --ignore-password-complexity \
        --password "${TEST_PASS}" \
        "${TEST_USER}" 2>&1 || true
}

cmd_up() {
    detect_compose
    bootstrap_configs

    echo "Starting postgres and running MAS database migrations..."
    "${COMPOSE[@]}" up -d postgres
    "${COMPOSE[@]}" run --rm mas database migrate \
        --config=/etc/mas/base.yaml \
        --config=/etc/mas/overlay.yaml

    echo "Starting synapse-legacy, mas, and synapse-mas..."
    "${COMPOSE[@]}" up -d

    wait_http "synapse-legacy" "${LEGACY_URL}/health" 60
    wait_http "mas" "${MAS_ISSUER_URL}/.well-known/openid-configuration" 60
    wait_http "synapse-mas" "${MAS_HOMESERVER_URL}/health" 60

    seed_users
    echo ""
    print_summary
}

print_summary() {
    cat <<EOF
=== Constellation Local Login Test Harness ===

1) Legacy Homeserver (Password Login + Account Registration):
   Homeserver URL : ${LEGACY_URL}
   Seeded account : @${TEST_USER}:legacy.localhost  (username: ${TEST_USER} / password: ${TEST_PASS})
   Registration   : Open (no email/CAPTCHA required)

2) OAuth 2.0 / MAS Homeserver (OIDC Browser Login + MSC4108 QR Login):
   Homeserver URL : ${MAS_HOMESERVER_URL}
   MAS Issuer URL : ${MAS_ISSUER_URL}
   Seeded account : @${TEST_USER}:mas.localhost     (username: ${TEST_USER} / password: ${TEST_PASS})

Launch Constellation isolated from your real keyring & data:
   ./dev/login-harness/harness.sh run

Run live Rust smoke tests against the running containers:
   ./dev/login-harness/harness.sh smoke
EOF
}

cmd_run() {
    mkdir -p "${PROFILE_DIR}/data" "${PROFILE_DIR}/config" "${PROFILE_DIR}/cache"
    echo "Launching Constellation with isolated XDG dirs and in-memory keyring..."
    echo "  XDG_DATA_HOME=${PROFILE_DIR}/data"
    echo "  CONSTELLATION_IN_MEMORY_KEYRING=1"
    exec env \
        XDG_DATA_HOME="${PROFILE_DIR}/data" \
        XDG_CONFIG_HOME="${PROFILE_DIR}/config" \
        XDG_CACHE_HOME="${PROFILE_DIR}/cache" \
        CONSTELLATION_IN_MEMORY_KEYRING=1 \
        cargo run --manifest-path "${REPO_ROOT}/Cargo.toml" -- "$@"
}

cmd_smoke() {
    echo "Running live login harness smoke tests..."
    exec env \
        CONSTELLATION_LIVE_HARNESS=1 \
        CONSTELLATION_LEGACY_HS="${LEGACY_URL}" \
        CONSTELLATION_MAS_HS="${MAS_HOMESERVER_URL}" \
        CONSTELLATION_TEST_USER="${TEST_USER}" \
        CONSTELLATION_TEST_PASS="${TEST_PASS}" \
        cargo test --manifest-path "${REPO_ROOT}/Cargo.toml" \
        --test live_login_harness -- --ignored --nocapture
}

cmd_status() {
    detect_compose
    "${COMPOSE[@]}" ps
    echo ""
    for pair in \
        "synapse-legacy:${LEGACY_URL}/_matrix/client/versions" \
        "mas-oidc:${MAS_ISSUER_URL}/.well-known/openid-configuration" \
        "synapse-mas-versions:${MAS_HOMESERVER_URL}/_matrix/client/versions" \
        "synapse-mas-auth:${MAS_HOMESERVER_URL}/_matrix/client/v1/auth_metadata"; do
        label="${pair%%:*}"
        url="${pair#*:}"
        if curl -fsS "${url}" >/dev/null 2>&1; then
            echo "[OK]   ${label} (${url})"
        else
            echo "[DOWN] ${label} (${url})"
        fi
    done
    echo ""
    print_summary
}

cmd_logs() {
    detect_compose
    "${COMPOSE[@]}" logs -f "$@"
}

cmd_down() {
    detect_compose
    "${COMPOSE[@]}" down
}

cmd_reset() {
    detect_compose
    "${COMPOSE[@]}" down -v
    rm -rf "${GENERATED_DIR}" "${PROFILE_DIR}"
    echo "Harness state, volumes, generated configs, and isolated profile wiped."
}

case "${1:-help}" in
    up)     shift; cmd_up "$@" ;;
    run)    shift; cmd_run "$@" ;;
    smoke)  shift; cmd_smoke "$@" ;;
    status) shift; cmd_status "$@" ;;
    logs)   shift; cmd_logs "$@" ;;
    down)   shift; cmd_down "$@" ;;
    reset)  shift; cmd_reset "$@" ;;
    *)
        cat <<EOF
Usage: $0 <command>

Commands:
  up          Bootstrap configs/keys, start Synapse + MAS containers, seed test users
  run [args]  Launch Constellation with isolated XDG profile & in-memory keyring
  smoke       Run live Rust smoke tests against the running containers
  status      Show container status, endpoint health, and credentials
  logs [svc]  Tail container logs
  down        Stop containers (preserve volumes and generated configs)
  reset       Stop containers and wipe all volumes, generated configs, and app profile
EOF
        exit 1
        ;;
esac
