set working-directory := '..'

_default:
    @just --list ghostty

# Build the pinned GTK integration without changing the system Ghostty, Zig, or launcher entries.
build:
    MIMUX_CONFIG="{{ justfile_directory() }}/.artifacts/ghostty/config.toml" XDG_DATA_HOME="{{ justfile_directory() }}/.artifacts/ghostty/data" cargo run --quiet -p mimux-cli -- ghostty setup --no-import --directory "{{ justfile_directory() }}/.artifacts/ghostty/bundle" --cache-dir "{{ justfile_directory() }}/.artifacts/ghostty"

# Exercise tab lifecycle and rendered appearance against a built renderer on private displays and buses.
test binary:
    MIMUX_GHOSTTY_TEST_BINARY={{ quote(binary) }} just test -p mimux-infra --features ghostty --test ghostty_control --run-ignored only

# Check the integration's Zig formatting with its pinned compiler.
fmt-check:
    docker run --rm --cpus=1 --memory=1g --pids-limit=128 --volume {{ quote(justfile_directory() / "crates/mimux-infra/src/ghostty/setup") }}:/source:ro mimux-ghostty-builder:1.3.1 zig fmt --check control.zig control

# Check request limits and batch capacity without GTK, D-Bus, or a display.
test-requests:
    docker run --rm --cpus=1 --memory=1g --pids-limit=128 --volume {{ quote(justfile_directory() / "crates/mimux-infra/src/ghostty/setup") }}:/source:ro mimux-ghostty-builder:1.3.1 zig test --cache-dir /tmp/zig-cache control/request.zig
