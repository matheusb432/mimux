set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'
set positional-arguments

scope_memory_max := '4G'
scope_tasks_max := '1024'
scope_runtime_max_sec := '900'
# Each test runs its own Xvfb and pet; this limits concurrent fixtures on a shared host.
test_threads := '4'

_default:
    @just --list pet

# Install Clawd, the desktop pet, as ~/.local/bin/mimux-pet, where the desktop launcher finds it; arguments reach `cargo install`.
[linux]
install *args:
    just share-zig-cc
    cargo install --locked --path crates/mimux-pet --root "$HOME/.local" --force --target-dir target/install "$@"

# Install the pet and restart a running Clawd on it, on this box only; other boxes get it with the next root `just update`.
[linux]
update:
    just pet _install-and-restart

# `mimux-pet restart` does nothing while no pet runs.
[linux]
_install-and-restart *args:
    just pet install "$@"
    "$HOME/.local/bin/mimux-pet" restart

# Run the desktop tests on private Xvfb displays in a bounded user scope, then check that stopping the scope left no process behind; arguments such as a test name reach the test binary.
[linux]
[script('bash')]
desktop *args:
    set -Eeuo pipefail
    tests=$(cargo test --quiet --locked --jobs "$(( ($(nproc) + 1) / 2 ))" -p mimux-pet --test desktop --no-run --message-format=json-render-diagnostics |
      grep '"kind":\["test"\]' | sed -n 's/.*"executable":"\([^"]*\)".*/\1/p')
    [[ -x $tests ]] || { echo "could not find the built desktop tests" >&2; exit 1; }
    # Each test runs its own Mimux server, whose agents and usage the pet follows.
    server=$(cargo build --quiet --locked -p mimux-server --bin mimux-dev --message-format=json-render-diagnostics |
      grep '"kind":\["bin"\]' | sed -n 's/.*"executable":"\([^"]*\)".*/\1/p')
    [[ -x $server ]] || { echo "could not find the built mimux-server" >&2; exit 1; }
    gui=$(cargo build --quiet --locked -p mimux-gui --bin mimux-gui --message-format=json-render-diagnostics |
      grep '"kind":\["bin"\]' | sed -n 's/.*"executable":"\([^"]*\)".*/\1/p')
    [[ -x $gui ]] || { echo "could not find the built mimux-gui" >&2; exit 1; }
    unit="mimux-pet-desktop-$$-$RANDOM"
    scope_processes() {
      local group
      group=$(systemctl --user show -P ControlGroup "$unit.scope" 2>/dev/null) || return 0
      [[ -n $group && -r /sys/fs/cgroup$group/cgroup.procs ]] || return 0
      cat "/sys/fs/cgroup$group/cgroup.procs" 2>/dev/null || true
    }
    finish() {
      local status=$? leftover= _
      # A pet a test detached exits shortly after its display closes; give it a second.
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
    # The scope starts from an empty environment, so no live display, bus, or user configuration reaches it.
    systemd-run --user --scope --slice-inherit --quiet --unit="$unit" \
      -p MemoryMax={{ scope_memory_max }} -p TasksMax={{ scope_tasks_max }} -p RuntimeMaxSec={{ scope_runtime_max_sec }} \
      -- env -i PATH="$PATH" LANG=C.UTF-8 MIMUX_TEST_SERVER="$server" MIMUX_TEST_REAL_GUI="$gui" \
      just pet _desktop-session "$unit.scope" "$tests" "$@"

[script('bash')]
_desktop-session scope tests *args:
    set -Eeuo pipefail
    scope=$1 tests=$2
    shift 2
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

    state=$(mktemp -d -t mimux-pet-desktop.XXXXXX)
    trap 'rm -rf "$state"' EXIT
    mkdir -m 700 "$state/runtime"
    # Each test also points the pet's runtime, state, and configuration homes at its own directory.
    export HOME="$state/home" XDG_CONFIG_HOME="$state/config" XDG_DATA_HOME="$state/data" \
      XDG_CACHE_HOME="$state/cache" XDG_STATE_HOME="$state/state" XDG_RUNTIME_DIR="$state/runtime" \
      TMPDIR="$state/tmp"
    mkdir -p "$HOME" "$TMPDIR"
    "$tests" --ignored --test-threads {{ test_threads }} "$@"
