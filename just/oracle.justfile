set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'
set positional-arguments

scope_memory_max := '3G'
scope_tasks_max := '512'
scope_runtime_max_sec := '1200'
screen := '1920x1200x24'
hardware_monitor := '1920x1200@60'

_default:
    @just --list oracle

# List the fixtures with their grids and expectations.
list:
    @cargo run --quiet -p mimux-terminal-oracle -- list

# Capture missing Ghostty references on a private display; arguments such as `--force` or fixture names reach `terminal-oracle references`.
[linux]
references *args:
    @just oracle _private references "$@"

# Render fixtures through Mimux and compare them with their Ghostty references; arguments reach `terminal-oracle compare`.
[linux]
compare *args:
    @just oracle _private compare "$@"

# Measure Ghostty's and a release mimux-gui's throughput, startup, idle CPU, input latency, and frame time back to back, on a private Xvfb display with software GL and the caller's `MIMUX_GUI_SOFTWARE_RENDERING`, or with `--hardware` in a private headless GNOME Shell on the box's GPU; arguments such as `--terminal mimux` reach `terminal-oracle bench`. With `--hardware` it is a GPU-heavy check: docs/agents/verification.md#gpu-heavy-checks says when and how to run it.
[linux]
[script('bash')]
bench *args:
    set -Eeuo pipefail
    cargo build --quiet --release -p mimux-gui
    for argument in "$@"; do
      if [[ $argument == --hardware ]]; then
        exec just oracle _hardware bench "$@"
      fi
    done
    exec just oracle _private bench "$@"

# Runs `terminal-oracle` with the arguments in a private headless GNOME Shell, whose windows draw on the box's GPU, with animations off, so a new window shows its frames at once; the session runner owns its scope, buses, and teardown, and its logs go to `.artifacts/terminal-oracle/hardware-session/`.
[linux]
[script('bash')]
_hardware *args:
    set -Eeuo pipefail
    cargo build --quiet -p mimux-terminal-oracle
    oracle=$(realpath target/debug/terminal-oracle)
    artifacts=$(realpath -m .artifacts/terminal-oracle)
    mkdir -p "$artifacts"
    gnome-shell/harness/session.sh --monitor {{ hardware_monitor }} --runtime-max {{ scope_runtime_max_sec }} \
      --logs "$artifacts/hardware-session" --env MIMUX_ORACLE_PRIVATE_SESSION=1 \
      -- bash -c 'gsettings set org.gnome.desktop.interface enable-animations false && exec "$@"' bash \
      env GDK_DEBUG=no-portals GIO_USE_VFS=local NO_AT_BRIDGE=1 "$oracle" --artifacts "$artifacts" "$@"

# Runs `terminal-oracle` with the arguments in a bounded user scope, then checks that stopping the scope left no process behind.
[linux]
[script('bash')]
_private *args:
    set -Eeuo pipefail
    cargo build --quiet -p mimux-terminal-oracle
    oracle=$(realpath target/debug/terminal-oracle)
    artifacts=$(realpath -m .artifacts/terminal-oracle)
    mkdir -p "$artifacts"
    unit="mimux-oracle-$$-$RANDOM"
    scope_processes() {
      local group
      group=$(systemctl --user show -P ControlGroup "$unit.scope" 2>/dev/null) || return 0
      [[ -n $group && -r /sys/fs/cgroup$group/cgroup.procs ]] || return 0
      cat "/sys/fs/cgroup$group/cgroup.procs"
    }
    finish() {
      local status=$? leftover= _
      # Hung-up terminal children exit shortly after their terminal; give them a second.
      for _ in $(seq 1 10); do
        leftover=$(scope_processes)
        [[ -n $leftover ]] || break
        sleep 0.1
      done
      if [[ -n $leftover ]]; then
        echo "teardown left processes in $unit.scope:" >&2
        ps -o pid=,args= -p "$(paste -sd, <<<"$leftover")" >&2 || true
        status=1
      fi
      systemctl --user stop "$unit.scope" 2>/dev/null || true
      if [[ -n $(scope_processes) ]]; then
        echo "processes survived stopping $unit.scope" >&2
        status=1
      fi
      exit "$status"
    }
    trap finish EXIT
    environment=()
    if [[ ${1-} == bench && -n ${MIMUX_GUI_SOFTWARE_RENDERING-} ]]; then
      environment+=("MIMUX_GUI_SOFTWARE_RENDERING=$MIMUX_GUI_SOFTWARE_RENDERING")
    fi
    # The scope starts from an empty environment, so no live display, bus, or user configuration reaches it.
    systemd-run --user --scope --slice-inherit --quiet --unit="$unit" \
      -p MemoryMax={{ scope_memory_max }} -p TasksMax={{ scope_tasks_max }} -p RuntimeMaxSec={{ scope_runtime_max_sec }} \
      -- env -i PATH="$PATH" LANG=C.UTF-8 "${environment[@]}" \
      just oracle _session "$unit.scope" "$oracle" "$artifacts" "$@"

[script('bash')]
_session scope oracle artifacts *args:
    set -Eeuo pipefail
    scope=$1 oracle=$2 artifacts=$3
    shift 3
    fail() {
      echo "$*" >&2
      exit 1
    }
    group=$(sed -n 's|^0::||p' /proc/self/cgroup)
    [[ $group == */"$scope" ]] || fail "not running inside $scope"
    for limit in memory.max pids.max; do
      value=$(cat "/sys/fs/cgroup$group/$limit")
      [[ $value =~ ^[0-9]+$ ]] || fail "$scope has no $limit: $value"
    done
    # The empty environment hides the user manager, so name its runtime directory for this query.
    runtime_max=$(XDG_RUNTIME_DIR="/run/user/$(id -u)" systemctl --user show -P RuntimeMaxUSec "$scope")
    [[ -n $runtime_max && $runtime_max != infinity ]] || fail "$scope has no RuntimeMaxSec: $runtime_max"
    [[ -z ${DISPLAY-}${WAYLAND_DISPLAY-}${DBUS_SESSION_BUS_ADDRESS-}${XAUTHORITY-}${HOME-} ]] \
      || fail "live session variables leaked into $scope"

    state=$(mktemp -d -t mimux-oracle.XXXXXX)
    trap 'kill $(jobs -p) 2>/dev/null || true; wait; rm -rf "$state"' EXIT
    mkdir -m 700 "$state/runtime"
    export HOME="$state/home" XDG_CONFIG_HOME="$state/config" XDG_DATA_HOME="$state/data" \
      XDG_CACHE_HOME="$state/cache" XDG_STATE_HOME="$state/state" XDG_RUNTIME_DIR="$state/runtime" \
      TMPDIR="$state/tmp" GSETTINGS_BACKEND=memory GTK_A11Y=none NO_AT_BRIDGE=1 GDK_DEBUG=no-portals GIO_USE_VFS=local
    mkdir -p "$HOME" "$TMPDIR"

    # Waits up to ten seconds.
    wait_for() {
      local description=$1 _
      shift
      for _ in $(seq 1 100); do
        "$@" && return 0
        sleep 0.1
      done
      fail "timed out waiting for $description"
    }

    # No service directories: the private bus activates nothing from the host.
    printf '%s\n' '<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">' \
      "<busconfig><type>session</type><listen>unix:dir=$state/runtime</listen><auth>EXTERNAL</auth>" \
      '<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>' \
      >"$state/bus.conf"
    dbus-daemon --config-file="$state/bus.conf" --nofork --nopidfile --print-address=3 3>"$state/bus-address" 2>"$state/dbus.log" &
    wait_for "the private session bus" test -s "$state/bus-address"
    export DBUS_SESSION_BUS_ADDRESS=$(head -n 1 "$state/bus-address")

    # Xvfb picks a free display number and writes it to descriptor 3. The server loads every
    # cookie in its file whatever the display; clients look theirs up by the display number.
    cookie=$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')
    touch "$state/xauthority"
    xauth -q -f "$state/xauthority" add :0 . "$cookie"
    Xvfb -displayfd 3 -auth "$state/xauthority" -nolisten tcp -screen 0 {{ screen }} 3>"$state/display" 2>"$state/xvfb.log" &
    wait_for "the private display" test -s "$state/display"
    display=":$(head -n 1 "$state/display")"
    xauth -q -f "$state/xauthority" add "$display" . "$cookie"

    # Ghostty on Xvfb and the offscreen Mimux renderer both draw with Mesa's llvmpipe, so glvnd
    # skips the NVIDIA vendor; Mesa's warning about the render node it cannot drive is silenced.
    export DISPLAY="$display" XAUTHORITY="$state/xauthority" GDK_BACKEND=x11 LIBGL_ALWAYS_SOFTWARE=1 \
      __GLX_VENDOR_LIBRARY_NAME=mesa __EGL_VENDOR_LIBRARY_FILENAMES=/usr/share/glvnd/egl_vendor.d/50_mesa.json \
      EGL_LOG_LEVEL=fatal MIMUX_ORACLE_PRIVATE_DISPLAY=1
    "$oracle" --artifacts "$artifacts" "$@"
