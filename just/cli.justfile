set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set windows-shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'

_default:
    @just --list cli

# Build the embedded client and update all installed Mimux executables.
[group('cli')]
update *args:
    @just frontend build --release
    @cargo install --path crates/mimux --locked --force {{ args }}
