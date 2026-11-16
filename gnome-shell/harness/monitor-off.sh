#!/usr/bin/env bash
# Checks Mimux Shell while every monitor is off, as a monitor switched off disconnects and leaves
# Mutter with none, in a private headless GNOME Shell: monitor-off.sh <output dir>.
# The quake exits and starts again hidden with no monitor, takes a show and a hide request, and
# shows once a monitor is back; Mutter aborts the whole shell when the extension asks it about a
# monitor it does not have.
set -euo pipefail
harness="$(cd "$(dirname "$0")" && pwd)"
output="$(realpath -m "$1")"
mkdir -p "$output"
rm -f "$output"/*.log
entries="$(mktemp -d /tmp/mimux-monitor-off.XXXXXX)"
trap 'rm -rf "$entries"' EXIT
cat >"$entries/io.github.mimux.Gui.Quake.p7999.desktop" <<ENTRY
[Desktop Entry]
Type=Application
Name=Stand-in quake
Exec=gjs -m $harness/stand-in-quake.js
StartupWMClass=io.github.mimux.Gui.Quake.p7999
NoDisplay=true
Actions=background;

[Desktop Action background]
Name=Start hidden
Exec=gjs -m $harness/stand-in-quake.js --background
ENTRY
cat >"$entries/probe.sh" <<'PROBE'
set -u
state() {
  gdbus call --session --dest org.gnome.Shell --object-path /io/github/mimux/Shell \
    --method org.freedesktop.DBus.Properties.Get io.github.mimux.Shell1 State 2>&1
}
request() {
  gdbus call --session --dest org.gnome.Shell --object-path /io/github/mimux/Shell \
    --method "io.github.mimux.Shell1.$1" '{}' >/dev/null 2>&1 || true
}
monitors() {
  gdctl show 2>/dev/null | grep -c "Monitor "
}
stand_in() {
  gdbus call --session --dest io.github.mimux.Gui.Quake.p7999 \
    --object-path /io/github/mimux/Gui/Quake/p7999 \
    --method "io.github.mimux.QuakeStandIn.$1" 2>/dev/null
}
started_hidden() {
  stand_in Calls | grep -q '"background":true'
}
# Polls `condition` every 0.1 s, `tries` times at most.
wait_until() {
  local tries=$1 condition=$2
  for _ in $(seq 1 "$tries"); do eval "$condition" && return 0; sleep 0.1; done
  return 1
}
check() {
  if eval "$2"; then echo "ok   $1"; else echo "FAIL $1: the quake is $(state)"; exit 1; fi
}

wait_until 200 started_hidden && wait_until 100 '[[ $(state) == *hidden* ]]'
check "the quake starts hidden" '[[ $(state) == *hidden* ]]'
kill "$SESSION_MONITOR_PID"
wait_until 100 '[[ $(monitors) == 0 ]]'
check "the monitor switches off" '[[ $(monitors) == 0 ]]'
stand_in Quit >/dev/null || true
# Past the extension's relaunch and the first-frame wait after which it docks a hidden quake.
wait_until 300 started_hidden
sleep 4
check "an exited quake starts again hidden with no monitor" '[[ $(state) == *hidden* ]]'
request Show
sleep 1
check "a show request with no monitor leaves the quake hidden" '[[ $(state) == *hidden* ]]'
request Hide
sleep 1
check "a hide request with no monitor leaves the quake hidden" '[[ $(state) == *hidden* ]]'
gjs -m "$SESSION_HARNESS/virtual-monitor.js" "$SESSION_MONITOR_SIZE" >/dev/null 2>&1 &
monitor=$!
wait_until 100 '[[ $(monitors) == 1 ]]'
request Show
wait_until 50 '[[ $(state) == *shown* ]]'
check "the quake shows once a monitor is on again" '[[ $(state) == *shown* ]]'
kill "$monitor"
PROBE
"$harness/session.sh" --removable --runtime-max 120 --logs "$output" \
  --extension "$harness/../mimux-shell@mimux.github.io" \
  --application "$entries/io.github.mimux.Gui.Quake.p7999.desktop" \
  -- bash "$entries/probe.sh"
