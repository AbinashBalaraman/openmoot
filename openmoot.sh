#!/bin/sh
set -eu
cd -- "$(dirname -- "$0")"
ROOT=$(pwd -P)
PORT=${OPENMOOT_PORT:-8787}
case "$PORT" in ''|*[!0-9]*) echo "OPENMOOT_PORT must be a port number." >&2; exit 2;; esac
if [ "$PORT" -lt 1 ] || [ "$PORT" -gt 65535 ]; then echo "OPENMOOT_PORT must be 1–65535." >&2; exit 2; fi
MODE=${1:-auto}
case "$MODE" in auto|native|docker) :;; *) echo "Usage: ./openmoot.sh [native|docker]" >&2; exit 2;; esac
PIN="$ROOT/.openmoot-backend"
DATA=${OPENMOOT_DATA_DIR:-$ROOT/data}
LOCATION=
die() { printf '%s\n' "$*" >&2; exit 2; }
read_pin() {
  [ ! -L "$PIN" ] && [ -f "$PIN" ] || return 1
  {
    IFS= read -r SAVED || return 1
    case "$SAVED" in
      docker) :;;
      native) IFS= read -r LOCATION || return 1
        case "$LOCATION" in ./data|/*) :;; *) return 1;; esac;;
      *) return 1;;
    esac
    # Reject unexpected extra lines rather than guessing an installation.
    if IFS= read -r extra || [ -n "$extra" ]; then return 1; fi
  } < "$PIN"
  return 0
}
pin_mode() {
  # Reserve the choice before a backend can create any data. Never overwrite
  # another launcher's choice, even when two first launches race.
  if [ ! -e "$PIN" ] && [ ! -L "$PIN" ]; then
    (umask 077; set -C
     if [ "$MODE" = native ]; then printf '%s\n' native "$TARGET_DATA" > "$PIN"
     else printf '%s\n' docker > "$PIN"; fi) 2>/dev/null || :
  fi
  read_pin && [ "$SAVED" = "$MODE" ] && { [ "$MODE" != native ] || [ "$LOCATION" = "$TARGET_DATA" ]; } || die "Cannot record or confirm $MODE in .openmoot-backend. No workspace was started. Check checkout permissions and the saved backend."
}
docker_ready() {
  command -v docker >/dev/null 2>&1 || return 1
  docker compose version >/dev/null 2>&1 || return 3
  if [ -n "${DOCKER_CONTEXT:-}" ] || [ -z "${DOCKER_HOST:-}" ]; then
    ENDPOINT=$(docker context inspect --format '{{ (index .Endpoints "docker").Host }}') || return 3
  else ENDPOINT=$DOCKER_HOST; fi
  case "$ENDPOINT" in unix://*) :;; *) return 1;; esac
  # Never query an external daemon merely because it is the active context.
  VERSION=$(docker version --format '{{.Server.Version}}') || return 3
  MAJOR=${VERSION%%.*}
  case "$MAJOR" in ''|*[!0-9]*) return 1;; esac
  [ "$MAJOR" -ge 28 ]
}
if [ -e "$PIN" ] || [ -L "$PIN" ]; then
  read_pin || die "Invalid .openmoot-backend. Check the original installation; no workspace was started."
  [ "$MODE" = auto ] || [ "$MODE" = "$SAVED" ] || die "This checkout uses $SAVED storage, not $MODE. Use the saved backend or a separate checkout for a new workspace."
  MODE=$SAVED
  if [ "$MODE" = native ]; then
    case "$LOCATION" in ./data) EXPECTED="$ROOT/data";; *) EXPECTED=$LOCATION;; esac
    [ -z "${OPENMOOT_DATA_DIR:-}" ] || [ "$DATA" = "$EXPECTED" ] || die "This checkout uses a different native data directory. No workspace was started."
    DATA=$EXPECTED
  fi
fi
if [ "$MODE" = auto ]; then
  # Older native installations predate the backend marker.
  if [ -n "${OPENMOOT_DATA_DIR:-}${OPENMOOT_OAUTH_CONFIG:-}${OPENMOOT_MCP_LINK_CONFIG:-}" ] || [ -d "$DATA" ]; then MODE=native
  elif docker_ready 2>/dev/null; then MODE=docker
  elif [ "$?" -eq 3 ]; then die "Docker is installed but unavailable. Start it to reopen a Docker workspace. For a known new or existing native install, explicitly run ./openmoot.sh native."
  else MODE=native; fi
fi
case "$MODE" in
  docker)
    [ -z "${OPENMOOT_DATA_DIR:-}${OPENMOOT_OAUTH_CONFIG:-}${OPENMOOT_MCP_LINK_CONFIG:-}" ] || die "Docker does not use native data or managed-connection settings. Check the intended backend; nothing was started."
    docker_ready 2>/dev/null || die "Start local Docker Engine 28+ with Compose v2 and retry. OpenMoot did not start a different workspace."
    pin_mode
    export OPENMOOT_PORT="$PORT"
    docker compose up --build -d --wait
    printf '\nOpenMoot: http://127.0.0.1:%s/\n' "$PORT"
    printf 'First run? Open the GUI and privately read the setup code with:\n  docker compose exec -T openmoot cat /data/setup-code\n'
    printf 'Stop: docker compose stop    Restart: docker compose up -d\n'
    ;;
  native)
    command -v cargo >/dev/null 2>&1 || { echo "Install Rust/Cargo and a C compiler, or Docker Engine + Compose v2, then rerun ./openmoot.sh." >&2; exit 2; }
    case "$DATA" in /*) :;; *) echo "OPENMOOT_DATA_DIR must be absolute." >&2; exit 2;; esac
    case "$DATA" in *'
'*) die "Native data paths containing newlines are not supported.";; esac
    if [ "$DATA" = "$ROOT/data" ]; then TARGET_DATA=./data; else TARGET_DATA=$DATA; fi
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
    pin_mode
    exec "$TARGET/release/openmoot" "$@"
    ;;
esac
