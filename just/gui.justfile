set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'

_default:
    @just --list gui

# Build the native terminal application.
build *args:
    cargo build -p mimux-gui {{ args }}

# Cache the pinned libghostty-vt source, then install the native terminal application; arguments reach `cargo install`.
[linux]
install *args:
    just fetch-ghostty-vt
    cargo install --path crates/mimux-gui --locked --force --target-dir target/install {{ args }}

# Draw the Agents sidebar with invented agents on a private display, into `.artifacts/agents-sidebar/`, failing if a scene panics.
[linux]
[script('bash')]
agents-preview:
    set -Eeuo pipefail
    cargo build --quiet -p mimux-gui
    gui=$(realpath "$(cargo build -p mimux-gui --message-format=json 2>/dev/null | jq -r 'select(.executable != null and .target.name == "mimux-gui") | .executable' | tail -1)")
    output=$(realpath -m .artifacts/agents-sidebar)
    mkdir -p "$output"
    for scene in triage calm busy empty reopen restart restart-limit; do
      # The scope starts from an empty environment, so no live display, bus, or user configuration reaches it.
      systemd-run --user --scope --quiet -p MemoryMax=2G -p TasksMax=256 -p RuntimeMaxSec=120 \
        -- env -i PATH="$PATH" LANG=C.UTF-8 HOME="$(mktemp -d)" GDK_BACKEND=x11 GDK_SCALE=2 LIBGL_ALWAYS_SOFTWARE=1 \
        xvfb-run --auto-servernum --server-args='-screen 0 1600x1800x24' \
        dbus-run-session -- "$gui" dev-agents --scene "$scene" --output "$output/$scene.png"
      echo "$output/$scene.png"
    done
