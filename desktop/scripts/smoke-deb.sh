#!/usr/bin/env bash
# Opens the installed DEB headless as the current (non-root) user and checks
# that the packaged Rust API answers, migrations run and the keyring is used.
# Requires: life-board, xvfb, xauth, gnome-keyring, dbus-x11 and curl.
set -euo pipefail

if [ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ]; then
  exec dbus-run-session -- "$0" "$@"
fi

# Chromium picks its keyring from the desktop; headless sessions would get "basic".
export XDG_CURRENT_DESKTOP="${XDG_CURRENT_DESKTOP:-GNOME}"
runtime_created=""
if [ -z "${XDG_RUNTIME_DIR:-}" ] || [ ! -d "${XDG_RUNTIME_DIR}" ]; then
  runtime_created=$(mktemp -d)
  chmod 700 "$runtime_created"
  export XDG_RUNTIME_DIR="$runtime_created"
fi
log=$(mktemp)
launcher_pid=""
cleanup() {
  status=$?
  if [ "$status" -ne 0 ]; then cat "$log" >&2; fi
  if [ -n "$launcher_pid" ]; then
    pkill -P "$launcher_pid" -x life-board-app || true
  fi
  rm -f "$log"
  if [ -n "$runtime_created" ]; then rm -rf "$runtime_created"; fi
  exit "$status"
}
trap cleanup EXIT
data="${XDG_CONFIG_HOME:-$HOME/.config}/life-board-app"
echo smoke | gnome-keyring-daemon --unlock --components=secrets >/dev/null
xvfb-run -a life-board-app >"$log" 2>&1 &
launcher_pid=$!

for _ in $(seq 1 60); do
  grep -qE "API ouvindo|api ready" "$log" && break
  sleep 1
done
url=$(grep -o "http://127.0.0.1:[0-9]*" "$log" | head -1 || true)
if [ -z "$url" ]; then
  echo "Packaged backend did not start." >&2
  exit 1
fi

curl -fsS "$url/api/health"
echo
resident="/opt/Life Board/life-board-app"
window="/opt/Life Board/life-board-window"
binary="/opt/Life Board/resources/bin/life-board-api"
test -x "$resident"
test -x "$window"
test -x "$binary"
# The launcher invokes the executable by name, so argv need not contain its install path.
if ! pgrep -P "$launcher_pid" -x life-board-app >/dev/null; then
  echo "Packaged resident process did not stay running." >&2
  exit 1
fi
test -s "$data/secret.key.enc"
test -s "$data/life-board.db"
echo "Smoke test passed: $url"
