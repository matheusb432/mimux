#!/usr/bin/env bash
# Runs the Mimux Shell checks in a private headless GNOME Shell: run.sh <x11|wayland> <output dir>.
# MIMUX_GUI names a built mimux-gui, whose recovery window the checks also open.
set -euo pipefail
harness="$(cd "$(dirname "$0")" && pwd)"
extension="$harness/../mimux-shell@mimux.github.io"
mode="$1"
output="$(realpath -m "$2")"
case $mode in x11 | wayland) ;; *) echo "mode is x11 or wayland" >&2; exit 2 ;; esac
mkdir -p "$output"
rm -f "$output"/done "$output"/results.json "$output"/*.png "$output"/*.log
root="$(mktemp -d /tmp/mimux-shell-check.XXXXXX)"
trap 'for mount in doc gvfs; do fusermount3 -u "$root/runtime/$mount" 2>/dev/null || true; done; rm -rf "$root"' EXIT
mkdir -m 700 "$root/runtime"
mkdir -p "$root/data/gnome-shell/extensions" "$root/data/applications" "$root/config"
cp -r "$extension" "$root/data/gnome-shell/extensions/"
glib-compile-schemas "$root/data/gnome-shell/extensions/mimux-shell@mimux.github.io/schemas"
cp -r "$harness/mimux-shell-check@mimux.github.io" "$root/data/gnome-shell/extensions/"
cat >"$root/data/applications/io.github.mimux.Gui.Quake.p7999.desktop" <<ENTRY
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
printf '[server]\nport = 7996\n' >"$output/config.toml"
display=$((90 + RANDOM % 9))
# The scope starts from an empty environment, so no live display, bus, or user configuration reaches it.
systemd-run --user --scope --slice-inherit --quiet -p MemoryMax=3G -p TasksMax=1024 -p RuntimeMaxSec=180 -- \
  env -i PATH="$PATH" LANG=C.UTF-8 HOME="$root" XDG_RUNTIME_DIR="$root/runtime" \
  XDG_CONFIG_HOME="$root/config" XDG_DATA_HOME="$root/data" XDG_STATE_HOME="$root/state" \
  XDG_CACHE_HOME="$root/cache" CHECK_OUT="$output" CHECK_HARNESS="$harness" MODE="$mode" \
  MIMUX_GUI="${MIMUX_GUI:-}" DISPLAY_NUMBER="$display" LIBGL_ALWAYS_SOFTWARE=1 \
  dbus-run-session -- bash -eu -c '
    gsettings set org.gnome.shell enabled-extensions "[\"mimux-shell@mimux.github.io\", \"mimux-shell-check@mimux.github.io\"]"
    gsettings set org.gnome.shell welcome-dialog-last-shown-version "999"
    if [[ $MODE == wayland ]]; then
      gnome-shell --headless --wayland --no-x11 --wayland-display=mimux-shell-check \
        --virtual-monitor 1920x1080 >"$CHECK_OUT/shell.log" 2>&1 &
      shell=$!
    else
      Xvfb ":$DISPLAY_NUMBER" -screen 0 1920x1080x24 +extension RANDR >"$CHECK_OUT/xvfb.log" 2>&1 &
      xvfb=$!
      for attempt in $(seq 1 50); do [[ -e /tmp/.X11-unix/X$DISPLAY_NUMBER ]] && break; sleep 0.1; done
      DISPLAY=":$DISPLAY_NUMBER" gnome-shell --x11 --replace >"$CHECK_OUT/shell.log" 2>&1 &
      shell=$!
    fi
    trap "kill \$shell 2>/dev/null || true; wait \$shell 2>/dev/null || true; [[ -n \${xvfb:-} ]] && kill \$xvfb 2>/dev/null || true" EXIT
    for attempt in $(seq 1 1500); do
      [[ -e $CHECK_OUT/done ]] && break
      kill -0 $shell 2>/dev/null || break
      sleep 0.1
    done
  ' >"$output/session.log" 2>&1 || true
if [[ ! -e $output/done ]]; then
  echo "the $mode checks did not finish; see $output/shell.log" >&2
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
