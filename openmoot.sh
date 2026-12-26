#!/bin/sh
set -eu
cd -- "$(dirname -- "$0")"
ROOT=$(pwd -P)
PORT=${OPENMOOT_PORT:-8787}
case "$PORT" in ''|*[!0-9]*) echo "OPENMOOT_PORT must be a port number." >&2; exit 2;; esac
if [ "$PORT" -lt 1 ] || [ "$PORT" -gt 65535 ]; then echo "OPENMOOT_PORT must be 1–65535." >&2; exit 2; fi
MODE=${1:-auto}
if [ "$MODE" = auto ]; then
  if command -v docker >/dev/null 2>&1 && docker compose version >/dev/null 2>&1 && docker info >/dev/null 2>&1; then MODE=docker
  else MODE=native; fi
fi
case "$MODE" in
  docker)
    # A remote Docker context would expose a different machine's loopback,
    # and old engines had an L2 leak for localhost-published ports.
    if [ -n "${DOCKER_CONTEXT:-}" ]; then ENDPOINT=$(docker context inspect --format '{{ (index .Endpoints "docker").Host }}'); else ENDPOINT=${DOCKER_HOST:-$(docker context inspect --format '{{ (index .Endpoints "docker").Host }}')}; fi
    case "$ENDPOINT" in unix://*) :;; *) echo "Use a local Docker Engine context or ./openmoot.sh native on the target server." >&2; exit 2;; esac
    VERSION=$(docker version --format '{{.Server.Version}}')
    MAJOR=${VERSION%%.*}
    case "$MAJOR" in ''|*[!0-9]*) echo "Unable to verify Docker Engine version." >&2; exit 2;; esac
    [ "$MAJOR" -ge 28 ] || { echo "Use Docker Engine 28+ for private localhost port publishing, or ./openmoot.sh native." >&2; exit 2; }
    export OPENMOOT_PORT="$PORT"
    docker compose up --build -d --wait
    printf '\nOpenMoot: http://127.0.0.1:%s/\n' "$PORT"
    printf 'First run? Open the GUI and privately read the setup code with:\n  docker compose exec -T openmoot cat /data/setup-code\n'
    printf 'Stop: docker compose stop    Restart: docker compose up -d\n'
    ;;
  native)
    command -v cargo >/dev/null 2>&1 || { echo "Install Rust/Cargo and a C compiler, or Docker Engine + Compose v2, then rerun ./openmoot.sh." >&2; exit 2; }
    DATA=${OPENMOOT_DATA_DIR:-$ROOT/data}
    case "$DATA" in /*) :;; *) echo "OPENMOOT_DATA_DIR must be absolute." >&2; exit 2;; esac
    unset OPENROOM_PUBLIC
    umask 077
    if [ "${OPENMOOT_OFFLINE:-0}" = 1 ]; then cargo build --release --locked --offline; else cargo build --release --locked; fi
    TARGET=${CARGO_TARGET_DIR:-$ROOT/target}
    case "$TARGET" in /*) :;; *) TARGET="$ROOT/$TARGET";; esac
    set -- --private --self-host-dir "$DATA" --host 127.0.0.1 --port "$PORT" --no-open
    # Operator-managed HTTPS config is optional and loaded once for the room.
    # This only works after the protected initial GUI setup has completed.
    if [ -n "${OPENMOOT_OAUTH_CONFIG:-}" ] || [ -n "${OPENMOOT_MCP_LINK_CONFIG:-}" ]; then
      [ -r "$DATA/room-code" ] || { echo "Complete local setup before enabling managed connections." >&2; exit 2; }
      CODE=$(cat "$DATA/room-code")
      set -- "$@" --db "$DATA/openmoot.db" --expect-room "$CODE"
      if [ -n "${OPENMOOT_OAUTH_CONFIG:-}" ]; then set -- "$@" --oauth-config "$OPENMOOT_OAUTH_CONFIG"; fi
      if [ -n "${OPENMOOT_MCP_LINK_CONFIG:-}" ]; then set -- "$@" --mcp-link-config "$OPENMOOT_MCP_LINK_CONFIG"; fi
    fi
    exec "$TARGET/release/openmoot" "$@"
    ;;
  *) echo "Usage: ./openmoot.sh [native|docker]" >&2; exit 2;;
esac
