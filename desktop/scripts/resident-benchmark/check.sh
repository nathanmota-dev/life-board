#!/bin/bash
# check.sh <MVP AppImage> <profile>: the functional checks, run inside session.sh.
image=$1; profile=$2; here=$(dirname "$(realpath "$0")"); port=9381
run() { "$image" --no-sandbox --password-store=gnome-libsecret --remote-debugging-port=$port --user-data-dir="$profile" "$@"; }
tray() { python3 "$here/tray.py" "$@" 2>/dev/null; }
pages() { curl -s -m1 "http://127.0.0.1:$port/json" | python3 -c 'import sys,json;print(sum(t["type"]=="page" for t in json.load(sys.stdin)))' 2>/dev/null || echo 0; }
wait_pages() { for _ in $(seq 100); do [ "$(pages)" = "$1" ] && return 0; sleep .1; done; return 1; }
close() { python3 - "$port" <<'PY'
import json, sys, urllib.request
page = next(t for t in json.load(urllib.request.urlopen(f"http://127.0.0.1:{sys.argv[1]}/json")) if t["type"] == "page")
urllib.request.urlopen(f"http://127.0.0.1:{sys.argv[1]}/json/close/{page['id']}").read()
PY
}
echo '{"settings":{"focusMinutes":1}}' >"$profile/pomodoro.json"
dbus-monitor --session "interface='org.freedesktop.Notifications'" >"$profile/notify.log" 2>&1 & monitor=$!
run --hidden & resident=$!
sleep 3
echo "1 hidden start: pages=$(pages) tray: $(tray list)"
tray click Start >/dev/null
echo "2 timer started with no window: $(tray list)"
run; echo "3 second run exits with $?"
wait_pages 1; echo "  it opened the window: pages=$(pages)"
sleep 2; run; echo "4 third run exits with $?"; sleep 3
echo "  still one window: pages=$(pages)"
close; wait_pages 0; sleep 2
echo "5 window closed: pages=$(pages) electron processes=$(pgrep -fc 'life-board-window.*remote-debugging-port='$port)"
echo "  resident alive: $(kill -0 $resident && echo yes) tray: $(tray list)"
sleep 55
echo "6 after the phase: $(tray list)"
grep -A12 'member=Notify' "$profile/notify.log" | grep string | head -3
grep -c 'method return' "$profile/notify.log"
tray click "Open Life Board" >/dev/null; wait_pages 1; echo "7 reopened from tray: pages=$(pages)"
sleep 2; tray click Quit >/dev/null; wait $resident; echo "8 quit with the window open: status $?"
sleep 1; echo "  leftovers: $(pgrep -fc "user-data-dir=$profile" )"; mount | grep -c mount_mvp
kill $monitor
