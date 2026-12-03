set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set windows-shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'

_default:
    @just --list cli

# Build the embedded client and update all installed Mimux executables.
# A path install otherwise builds in `target/release`, replacing the server that `just ship` deployed.
[group('cli')]
update *args:
    @{{ if os() == "linux" { "just share-zig-cc" } else { "true" } }}
    @just infra migrate-dev
    @just frontend build --release
    @cargo install --path crates/mimux --locked --force --target-dir target/install {{ args }}

# Smoke-test installed binaries and the service lifecycle on a disposable host.
[group('cli')]
[confirm("This replaces the current user's Mimux service registration and autostart setting. Continue?")]
[script('bash')]
smoke bin_directory port='7681':
    set -Eeuo pipefail
    mimux={{ quote(bin_directory / "mimux") }}
    server={{ quote(bin_directory / "mimux-server") }}
    port={{ quote(port) }}
    export MIMUX_PORT="$port"

    diagnose() {
      "$mimux" status --json >&2 || true
      case "$(uname -s)" in
        Darwin)
          launchctl print "gui/$(id -u)/com.mimux.server" >&2 || true
          tail -n 50 "$HOME/Library/Logs/Mimux/"*.log >&2 || true
          tail -n 50 "$HOME/Library/Application Support/mimux/logs/mimux-server.jsonl" >&2 || true
          ;;
        MINGW* | MSYS* | CYGWIN*)
          schtasks.exe //Query //TN "Mimux Server" //V //FO LIST >&2 || true
          tail -n 50 "$LOCALAPPDATA/mimux/logs/mimux-server.jsonl" >&2 || true
          ;;
        Linux)
          systemctl --user status mimux --no-pager >&2 || true
          ;;
      esac
    }
    trap diagnose ERR

    # `status` exits 0 when healthy and 3 when stopped.
    wait_for_status() {
      local expected_exit=$1 exit_code _
      for _ in $(seq 1 120); do
        if "$mimux" status --json >/dev/null; then exit_code=0; else exit_code=$?; fi
        [ "$exit_code" -eq "$expected_exit" ] && return 0
        sleep 1
      done
      echo "status did not exit $expected_exit within 120 seconds" >&2
      return 1
    }

    "$mimux" --version
    "$server" --version
    # The server refuses to start without this machine's name.
    case "$(uname -s)" in
      Darwin) config_directory="$HOME/Library/Application Support/mimux" ;;
      MINGW* | MSYS* | CYGWIN*) config_directory="$APPDATA/mimux" ;;
      *) config_directory="${XDG_CONFIG_HOME:-$HOME/.config}/mimux" ;;
    esac
    config="${MIMUX_CONFIG:-$config_directory/config.toml}"
    mkdir -p "$(dirname "$config")"
    if ! grep -qs '^\[remote\]' "$config"; then
      printf '\n[remote]\nname = "smoke-host"\n' >>"$config"
    fi
    "$mimux" setup
    wait_for_status 3
    "$mimux" up
    wait_for_status 0
    "$mimux" status
    index=$(curl --fail --silent --show-error --max-time 10 "http://127.0.0.1:$port/")
    [[ $index == *"<html"* ]]
    "$mimux" down
    wait_for_status 3
    "$mimux" autostart enable
    "$mimux" autostart disable
    "$mimux" status || [ $? -eq 3 ]
    echo "Installed Mimux lifecycle smoke test passed"
