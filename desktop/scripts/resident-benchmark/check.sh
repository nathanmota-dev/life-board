#!/bin/bash
# check.sh <resident AppImage> <profile>: the functional checks, run inside session.sh.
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

# The shell: language, notification click, background rules, a crashed window and a dead resident process.
resident_pid() { pgrep -f "life-board-app.*--user-data-dir=$profile" | head -1; } # Never by name: the installed app may be running.
window_pid() { pgrep -f "life-board-window.*--user-data-dir=$profile" | head -1; }
page_url() { curl -s -m1 "http://127.0.0.1:$port/json" | python3 -c 'import sys,json;print(next((t["url"] for t in json.load(sys.stdin) if t["type"]=="page"),""))' 2>/dev/null; }
gone() { for _ in $(seq 100); do kill -0 "$1" 2>/dev/null || return 0; sleep .1; done; return 1; }
rm -f "$profile/resident-settings.json" "$profile/startup-settings.json"

LANG=pt_BR.UTF-8 run --hidden & resident=$!; sleep 3
echo "9 menu in Portuguese from the system language: $(tray list)"
tray click "Sair" >/dev/null; wait $resident

: >"$profile/notify.log"
echo '{"settings":{"focusMinutes":1}}' >"$profile/pomodoro.json"
run --hidden & resident=$!; sleep 3
tray click Start >/dev/null; sleep 65
id=$(grep -A1 'method return' "$profile/notify.log" | grep -o 'uint32 [0-9]*' | tail -1 | cut -d' ' -f2)
echo "10 notification $id shown, no window: pages=$(pages)"
# What the shell sends when the notification is clicked: the token, then the action.
gdbus emit --session --object-path /org/freedesktop/Notifications --signal org.freedesktop.Notifications.ActivationToken "$id" "check-token"
gdbus emit --session --object-path /org/freedesktop/Notifications --signal org.freedesktop.Notifications.ActionInvoked "$id" default
wait_pages 1; sleep 2; echo "  the click opened $(page_url)"
tray click Quit >/dev/null; wait $resident

echo '{"startOnLogin":false,"keepInBackground":false}' >"$profile/startup-settings.json"
run & resident=$!; wait_pages 1; sleep 2; close; wait_pages 0
gone $resident && echo "11 keep in background off, idle: everything ended with the window"
echo '{"startOnLogin":false,"keepInBackground":true}' >"$profile/startup-settings.json"
run & resident=$!; wait_pages 1; sleep 2; close; wait_pages 0; sleep 2
echo "  keep in background on: resident alive: $(kill -0 $resident && echo yes) tray: $(tray list)"

tray click "Open Life Board" >/dev/null; wait_pages 1; sleep 2
pkill -KILL -f "life-board-window.*--user-data-dir=$profile"; wait_pages 0; sleep 1
echo "12 window killed: resident alive: $(kill -0 $resident && echo yes) tray: $(tray list)"
tray click "Open Life Board" >/dev/null; wait_pages 1; echo "  opened again: pages=$(pages)"

pkill -KILL -f "life-board-app.*--user-data-dir=$profile"
wait_pages 0; echo "13 resident process killed: pages=$(pages) window processes=$(pgrep -fc 'life-board-window.*--user-data-dir='"$profile")"
kill $monitor
