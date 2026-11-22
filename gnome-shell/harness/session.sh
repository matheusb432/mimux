#!/usr/bin/env bash
# Runs a command in a private headless GNOME Shell's Wayland session:
#
#   session.sh [option]... -- command [argument]...
#
#   --monitor WxH[@R]   the virtual monitor's size in pixels and refresh in Hz (default 1920x1080, at 60 Hz)
#   --removable         plug the monitor in as a process the command can end, as a monitor switched
#                       off, SESSION_MONITOR_PID, and start again with
#                       `gjs -m "$SESSION_HARNESS/virtual-monitor.js" "$SESSION_MONITOR_SIZE"`;
#                       implies --media
#   --scale N           the monitor's scale, whole or fractional, such as 1.25, from the scales
#                       Mutter offers for the monitor's size (default 1)
#   --extension DIR     also install and enable the extension in DIR; repeatable
#   --application FILE  also install the desktop entry FILE; repeatable
#   --env NAME=VALUE    set NAME for the shell and the command; repeatable
#   --logs DIR          keep the shell's and the session bus's logs in DIR
#   --media             also run PipeWire, for Mutter's screen casts, with a session manager
#                       that links streams and opens no audio, Bluetooth, or camera device
#   --runtime-max SEC   stop everything after SEC seconds (default 300)
#
# Everything runs in a bounded user scope that starts from an empty environment, with a disposable
# HOME and XDG directories beneath it, a private session bus, and an empty private system bus, so
# no live display, bus, or user configuration reaches it. The command runs once the shell finished starting and left its
# overview, with WAYLAND_DISPLAY and GDK_BACKEND=wayland set, and the script exits with its status.
# Mutter's remote desktop on the private bus takes emulated input through libei.
set -euo pipefail
harness="$(cd "$(dirname "$0")" && pwd)"
display_name=mimux-session

# Inside the scope's private session bus: starts the shell, waits for it, and runs the command,
# whose output goes to the descriptors 3 and 4 the scope kept for it.
if [[ ${1-} == --in-bus ]]; then
  group=$(sed -n 's|^0::||p' /proc/self/cgroup)
  [[ $group == */"$SESSION_UNIT.scope" ]] || { echo "not running inside $SESSION_UNIT.scope" >&4; exit 1; }
  for limit in memory.max pids.max; do
    [[ $(cat "/sys/fs/cgroup$group/$limit") =~ ^[0-9]+$ ]] || { echo "$SESSION_UNIT.scope has no $limit" >&4; exit 1; }
  done
  mapfile -d '' command <"$SESSION_COMMAND"
  if [[ $SESSION_MEDIA == yes ]]; then
    pipewire >"$SESSION_LOGS/pipewire.log" 2>&1 &
    for _ in $(seq 1 50); do
      [[ -S $XDG_RUNTIME_DIR/pipewire-0 ]] && break
      sleep 0.1
    done
    [[ -S $XDG_RUNTIME_DIR/pipewire-0 ]] || { echo "the private PipeWire did not start" >&4; exit 1; }
    # The policy profile links streams and leaves out the monitors that open devices.
    wireplumber --profile policy >"$SESSION_LOGS/wireplumber.log" 2>&1 &
  fi
  gsettings set org.gnome.shell enabled-extensions "$SESSION_EXTENSIONS"
  gsettings set org.gnome.shell welcome-dialog-last-shown-version "999"
  # Places a window where the monitor's middle falls within it, where scenes aim their first
  # emulated pointer motion to find the window.
  gsettings set org.gnome.mutter center-new-windows true
  # The pointer starts in the top-left corner, where the hot corner would open the overview.
  gsettings set org.gnome.desktop.interface enable-hot-corners false
  # A whole scale applies as the shell starts; a fractional one once it runs.
  if [[ $SESSION_SCALE =~ ^[0-9]+$ ]]; then
    gsettings set org.gnome.desktop.interface scaling-factor "$SESSION_SCALE"
  fi
  monitors=(--virtual-monitor "$SESSION_MONITOR")
  [[ $SESSION_REMOVABLE == yes ]] && monitors=()
  "$SHELL_EXECUTABLE" --headless --wayland --no-x11 --wayland-display="$display_name" \
    "${monitors[@]}" >"$SESSION_LOGS/shell.log" 2>&1 &
  shell=$!
  trap 'kill $shell 2>/dev/null || true; wait $shell 2>/dev/null || true' EXIT
  if [[ $SESSION_REMOVABLE == yes ]]; then
    # The shell finishes starting only once a monitor shows it, so the monitor plugs in first.
    export SESSION_MONITOR_SIZE="${SESSION_MONITOR%@*}"
    gjs -m "$SESSION_HARNESS/virtual-monitor.js" "$SESSION_MONITOR_SIZE" >>"$SESSION_LOGS/virtual-monitor.log" 2>&1 &
    export SESSION_MONITOR_PID=$!
  fi
  for _ in $(seq 1 300); do
    [[ -s $MIMUX_SESSION_READY ]] && break
    kill -0 "$shell" 2>/dev/null || break
    sleep 0.1
  done
  if [[ $(cat "$MIMUX_SESSION_READY" 2>/dev/null) != ready ]]; then
    {
      echo "the private GNOME Shell did not get ready; the end of its log:"
      cat "$MIMUX_SESSION_READY" 2>/dev/null || true
      tail -n 20 "$SESSION_LOGS/shell.log"
    } >&4
    exit 1
  fi
  if [[ ! $SESSION_SCALE =~ ^[0-9]+$ ]]; then
    connector=$(timeout 10 gdctl show | sed -n 's/^.*Monitor \([^ ]*\) .*$/\1/p' | head -n 1)
    if ! timeout 10 gdctl set --logical-monitor --primary --monitor "$connector" --scale "$SESSION_SCALE" \
      >>"$SESSION_LOGS/shell.log" 2>&1; then
      echo "the private GNOME Shell did not take the scale $SESSION_SCALE; see $SESSION_LOGS/shell.log" >&4
      exit 1
    fi
    scaled() {
      timeout 10 gdctl show | awk -v want="$SESSION_SCALE" \
        '/Scale:/ { found = 1; diff = $NF - want; exit } END { exit !(found && diff * diff < 1e-6) }'
    }
    for _ in $(seq 1 50); do
      scaled && break
      sleep 0.1
    done
    scaled || { echo "the private GNOME Shell's monitor did not reach the scale $SESSION_SCALE" >&4; exit 1; }
  fi
  if [[ $SESSION_MEDIA == yes ]]; then
    devices=$(pw-cli list-objects Device 2>&1 | grep -c 'type PipeWire:Interface:Device' || true)
    [[ $devices == 0 ]] || { echo "the private PipeWire opened $devices devices" >&4; exit 1; }
  fi
  status=0
  # The private bus cannot start the accessibility registry, a systemd user service, so GTK
  # applications would fail to register with it.
  WAYLAND_DISPLAY="$display_name" GDK_BACKEND=wayland GTK_A11Y=none \
    "${command[@]}" >&3 2>&4 3>&- 4>&- || status=$?
  exit "$status"
fi

monitor=1920x1080
scale=1
extensions=("$harness/mimux-session@mimux.github.io")
applications=()
environment=()
logs=
media=no
removable=no
runtime_max=300
while (($#)); do
  case $1 in
    --monitor) monitor=$2 ;;
    --scale) scale=$2 ;;
    --extension) extensions+=("$(realpath "$2")") ;;
    --application) applications+=("$(realpath "$2")") ;;
    --env) environment+=("$2") ;;
    --logs) logs=$(realpath -m "$2") ;;
    --runtime-max) runtime_max=$2 ;;
    --media)
      media=yes
      shift
      continue
      ;;
    --removable)
      removable=yes
      media=yes
      shift
      continue
      ;;
    --)
      shift
      break
      ;;
    *)
      echo "unknown option $1" >&2
      exit 2
      ;;
  esac
  shift 2
done
(($#)) || { echo "usage: session.sh [option]... -- command [argument]..." >&2; exit 2; }
[[ $monitor =~ ^[1-9][0-9]*x[1-9][0-9]*(@[1-9][0-9]*)?$ ]] || { echo "--monitor takes WxH or WxH@R, not $monitor" >&2; exit 2; }
[[ $scale =~ ^[1-4](\.[0-9]{1,4})?$ ]] || { echo "--scale takes a scale from 1 to 4, such as 2 or 1.25, not $scale" >&2; exit 2; }
[[ $runtime_max =~ ^[1-9][0-9]*$ ]] || { echo "--runtime-max takes seconds, not $runtime_max" >&2; exit 2; }
for assignment in "${environment[@]}"; do
  [[ $assignment =~ ^[A-Za-z_][A-Za-z0-9_]*= ]] || { echo "--env takes NAME=VALUE, not $assignment" >&2; exit 2; }
done

# A short path, since a Wayland socket's path must fit in a socket address.
root="$(mktemp -d /tmp/mimux-session.XXXXXX)"
unit="mimux-session-$$-$RANDOM"
cleanup() {
  # Stopping the scope ends the services the private bus started, which outlive the bus.
  systemctl --user stop "$unit.scope" 2>/dev/null || true
  for mount in doc gvfs; do fusermount3 -u "$root/runtime/$mount" 2>/dev/null || true; done
  rm -rf "$root"
}
trap cleanup EXIT
mkdir -m 700 "$root/runtime"
mkdir -p "$root/data/gnome-shell/extensions" "$root/data/applications" "$root/config" "$root/tmp"
# Without GDM on the private system bus the shell has no lock screen, and it says so once, over
# the scenes, unless this file says it already did.
touch "$root/data/gnome-shell/lock-warning-shown"
logs=${logs:-$root/logs}
mkdir -p "$logs"
# A copy outside the packaged directories keeps a crash of the private shell, such as GNOME 51's
# while it shuts down, away from Apport, which would report it on the live display.
cp /usr/bin/gnome-shell "$root/gnome-shell"
uuids=()
for extension in "${extensions[@]}"; do
  uuid=$(basename "$extension")
  cp -r "$extension" "$root/data/gnome-shell/extensions/"
  if [[ -d $extension/schemas ]]; then
    glib-compile-schemas "$root/data/gnome-shell/extensions/$uuid/schemas"
  fi
  uuids+=("\"$uuid\"")
done
for application in "${applications[@]}"; do
  cp "$application" "$root/data/applications/"
done
enabled="[$(IFS=,; echo "${uuids[*]}")]"
# An empty system bus of the session's own stands in for the real one, where the shell would
# register with GDM and follow the live login session through logind.
cat >"$root/system-bus.conf" <<CONFIGURATION
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <listen>unix:path=$root/runtime/system-bus</listen>
  <auth>EXTERNAL</auth>
  <!-- The session bus's policy; without its eavesdrop rule a client's Hello goes unanswered. -->
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
CONFIGURATION
# systemd-run expands `${...}` in its arguments, so the command reaches the scope in a file.
printf '%s\0' "$@" >"$root/command"

# The scope starts from an empty environment, so no live display, bus, or user configuration reaches it.
status=0
systemd-run --user --scope --slice-inherit --quiet --unit="$unit" \
  -p MemoryMax=3G -p TasksMax=1024 -p RuntimeMaxSec="$runtime_max" -- \
  env -i PATH="$PATH" LANG=C.UTF-8 HOME="$root" XDG_RUNTIME_DIR="$root/runtime" \
  XDG_CONFIG_HOME="$root/config" XDG_DATA_HOME="$root/data" XDG_STATE_HOME="$root/state" \
  XDG_CACHE_HOME="$root/cache" TMPDIR="$root/tmp" \
  SHELL_EXECUTABLE="$root/gnome-shell" SESSION_EXTENSIONS="$enabled" SESSION_MONITOR="$monitor" \
  SESSION_SCALE="$scale" SESSION_LOGS="$logs" SESSION_COMMAND="$root/command" SESSION_UNIT="$unit" \
  SESSION_MEDIA="$media" SESSION_REMOVABLE="$removable" SESSION_HARNESS="$harness" \
  MIMUX_SESSION_READY="$root/ready" "${environment[@]}" \
  SYSTEM_BUS_CONFIGURATION="$root/system-bus.conf" \
  bash -c 'exec 3>&1 4>&2 >>"$SESSION_LOGS/session.log" 2>&1
    DBUS_SYSTEM_BUS_ADDRESS=$(dbus-daemon --config-file="$SYSTEM_BUS_CONFIGURATION" --fork --print-address) || exit
    export DBUS_SYSTEM_BUS_ADDRESS
    exec dbus-run-session -- bash "$@"' \
  bash "$harness/session.sh" --in-bus || status=$?
exit "$status"
