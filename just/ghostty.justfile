set working-directory := '..'

_default:
    @just --list ghostty

# Build the pinned GTK integration without changing the system Ghostty, Zig, or launcher entries.
build:
    MIMUX_CONFIG="{{ justfile_directory() }}/.artifacts/ghostty/config.toml" XDG_DATA_HOME="{{ justfile_directory() }}/.artifacts/ghostty/data" cargo run --quiet -p mimux-cli -- ghostty setup --no-import --directory "{{ justfile_directory() }}/.artifacts/ghostty/bundle" --cache-dir "{{ justfile_directory() }}/.artifacts/ghostty"

# Check the integration's Zig formatting with its pinned compiler.
fmt-check:
    docker run --rm --volume {{ quote(justfile_directory() / "crates/mimux-infra/src/ghostty/setup") }}:/source:ro mimux-ghostty-builder:1.3.1 zig fmt --check control.zig
