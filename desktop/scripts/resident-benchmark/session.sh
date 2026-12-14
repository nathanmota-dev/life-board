#!/bin/bash
# session.sh <work dir> <command...>: runs the command in an off-screen GNOME session with a
# 180 Hz virtual monitor, its own D-Bus, keyring and home. Nothing reaches the real desktop.
set -u
work=$(realpath "$1"); shift
here=$(dirname "$(realpath "$0")")
if [ "${SPIKE_INNER:-}" != 1 ]; then
  mkdir -p "$work/home"; runtime=$(mktemp -d "${SPIKE_TMP:-/tmp}/rt.XXXX") # Short: Unix socket paths are limited to 108 bytes.
  exec env -u DISPLAY -u WAYLAND_DISPLAY -u DBUS_SESSION_BUS_ADDRESS HOME="$work/home" \
    XDG_CONFIG_HOME="$work/home/.config" XDG_CACHE_HOME="$work/home/.cache" XDG_DATA_HOME="$work/home/.local/share" \
    XDG_RUNTIME_DIR="$runtime" GSETTINGS_BACKEND=memory GIO_USE_VFS=local NO_AT_BRIDGE=1 SPIKE_INNER=1 \
    dbus-run-session -- bash -c 'export DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS; unset DBUS_SESSION_BUS_ADDRESS; exec dbus-run-session -- "$@"' _ "$0" "$work" "$@"
fi
export SPIKE_TRAY_LOG="$work/tray-items.log"; : >"$SPIKE_TRAY_LOG"
mkdir -p -m700 "$XDG_RUNTIME_DIR/keyring"
echo synthetic | gnome-keyring-daemon --foreground --unlock --components=secrets --control-directory "$XDG_RUNTIME_DIR/keyring" >"$work/keyring.log" 2>&1 & keyring=$!
python3 "$here/tray_host.py" >"$work/tray-host.log" 2>&1 & host=$!
sleep 1
gnome-shell --headless --wayland --no-x11 --wayland-display=spike --virtual-monitor 1920x1080@180 >"$work/shell.log" 2>&1 & shell=$!
for _ in $(seq 60); do [ -S "$XDG_RUNTIME_DIR/spike" ] && break; sleep .5; done
sleep 4
export WAYLAND_DISPLAY=spike XDG_CURRENT_DESKTOP=GNOME XDG_SESSION_TYPE=wayland
"$@"; status=$?
kill $shell $host $keyring 2>/dev/null; wait $shell 2>/dev/null
exit $status
