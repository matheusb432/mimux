set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set windows-shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'

_default:
    @just --list cli

# Build the embedded client and install mimux and mimux-server through `cargo install`, as `just install` does on macOS and Windows, and say how to uninstall them; arguments reach `cargo install`.
# A path install otherwise builds in `target/release`, replacing the server that `just ship` deployed.
[group('cli')]
update *args:
    @{{ if os() == "linux" { "just share-zig-cc" } else { "true" } }}
    @just infra migrate-dev
    @just cli install-prepared {{ args }}

# Install the CLI and server after the development database has been prepared.
[group('cli')]
install-prepared *args:
    @just frontend build --release
    @cargo install --path crates/mimux --locked --force --target-dir target/install {{ args }}
    @echo '`mimux uninstall` removes Mimux again, and with `--purge` also its configuration, data, logs, and caches.'

# Smoke-test installed binaries, the service lifecycle, and uninstalling on a disposable host.
[group('cli')]
[confirm("This replaces the current user's Mimux service registration and autostart setting, then uninstalls Mimux, which also removes its Tailscale Serve mapping and agent hooks. Continue?")]
[script('bash')]
smoke bin_directory port='7681' update_from='':
    set -Eeuo pipefail
    mimux={{ quote(bin_directory / "mimux") }}
    server={{ quote(bin_directory / "mimux-server") }}
    port={{ quote(port) }}
    update_from={{ quote(update_from) }}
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
        if [ "$exit_code" -eq "$expected_exit" ]; then
          # The HTTP listener can become healthy before the local CLI socket accepts requests.
          if [ "$expected_exit" -ne 0 ] || "$mimux" settings get >/dev/null 2>&1; then return 0; fi
        fi
        sleep 1
      done
      echo "service did not reach the expected state (status $expected_exit) within 120 attempts" >&2
      return 1
    }

    "$mimux" --version
    "$server" --version
    "$mimux" setup --non-interactive
    wait_for_status 3
    "$mimux" up
    wait_for_status 0
    "$mimux" status
    index=$(curl --fail --silent --show-error --max-time 10 "http://127.0.0.1:$port/")
    [[ $index == *"<html"* ]]
    if [[ -n $update_from ]]; then
      previous_pid=$("$mimux" status --json | jq -er '.pid')
      "$mimux" settings file-icon-theme material
      "$mimux" update --from "$update_from"
      wait_for_status 0
      "$mimux" status --json | jq -e --argjson previous "$previous_pid" '.pid != null and .pid != $previous'
      "$mimux" settings get | jq -e '.file_icon_theme == "material"'
      if [[ ${GITHUB_REF_TYPE:-} == tag ]]; then
        build="$MIMUX_RELEASE_VERSION ($MIMUX_BUILD_COMMIT)"
        [[ $("$mimux" --version | tr -d '\r') == "mimux $build" ]]
        [[ $("$server" --version | tr -d '\r') == "mimux-server $build" ]]
      fi
    fi
    "$mimux" down
    wait_for_status 3
    "$mimux" autostart enable
    "$mimux" autostart disable
    "$mimux" status || [ $? -eq 3 ]
    "$mimux" uninstall
    # `up` exits 5 once no service is registered.
    if "$mimux" up; then
      echo "mimux up started Mimux after mimux uninstall" >&2
      exit 1
    else
      [ $? -eq 5 ]
    fi
    echo "Installed Mimux lifecycle smoke test passed"
