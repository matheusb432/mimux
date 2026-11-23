#!/usr/bin/env bash
# Runs the Mimux Shell checks in a private headless GNOME Shell: run.sh <output dir>.
# MIMUX_GUI names a built mimux-gui, whose quake the checks also start without a server.
set -euo pipefail
harness="$(cd "$(dirname "$0")" && pwd)"
output="$(realpath -m "$1")"
mkdir -p "$output"
rm -f "$output"/done "$output"/results.json "$output"/*.png "$output"/*.log "$output"/opens.jsonl
entries="$(mktemp -d /tmp/mimux-shell-check.XXXXXX)"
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
cat >"$entries/io.github.mimux.Gui.p7999.desktop" <<ENTRY
[Desktop Entry]
Type=Application
Name=Stand-in session window
Exec=env MIMUX_CHECK_SESSION_WINDOW=1 gjs -m $harness/other-window.js --port 7999
StartupNotify=true
NoDisplay=true
ENTRY
cat >"$entries/io.github.mimux.Gui.Ask.p7999.desktop" <<ENTRY
[Desktop Entry]
Type=Application
Name=Stand-in Ask
Exec=env MIMUX_CHECK_ASK=1 gjs -m $harness/other-window.js
StartupWMClass=io.github.mimux.Gui.Ask.p7999
NoDisplay=true
ENTRY
printf '[server]\nport = 7996\n' >"$output/config.toml"
# The check extension runs the checks inside the shell and writes `done` once they end.
"$harness/session.sh" --runtime-max 180 --logs "$output" \
  --extension "$harness/../mimux-shell@mimux.github.io" \
  --extension "$harness/mimux-shell-check@mimux.github.io" \
  --application "$entries/io.github.mimux.Gui.Quake.p7999.desktop" \
  --application "$entries/io.github.mimux.Gui.Ask.p7999.desktop" \
  --application "$entries/io.github.mimux.Gui.p7999.desktop" \
  --env CHECK_OUT="$output" --env CHECK_HARNESS="$harness" --env MIMUX_GUI="${MIMUX_GUI:-}" \
  -- bash -c 'for _ in $(seq 1 1500); do [[ -e $CHECK_OUT/done ]] && exit 0; sleep 0.1; done; exit 1' ||
  true
if [[ ! -e $output/done ]]; then
  echo "the checks did not finish; see $output/shell.log" >&2
  exit 1
fi
if [[ $(cat "$output/done") != ok ]]; then
  cat "$output/done" >&2
  exit 1
fi
failed=$(jq -r '.[] | select(.ok | not) | "\(.name): \(.error)"' "$output/results.json")
jq -r '.[] | "\(if .ok then "ok  " else "FAIL" end) \(.name)"' "$output/results.json"
if [[ -n $failed ]]; then
  printf '%s\n' "$failed" >&2
  exit 1
fi
