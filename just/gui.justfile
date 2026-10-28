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
