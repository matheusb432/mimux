set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set windows-shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set dotenv-load

mod backend 'just/backend.justfile'
mod frontend 'just/frontend.justfile'
mod tls 'just/tls.justfile'

_default:
    @just --list --unsorted

# Build the frontend before the backend server that embeds it.
build *args:
    @cargo run --quiet -p xtask -- build {{ args }}

# Build only the Leptos client.
build-client *args: (frontend::build args)

# Apply all repository formatters.
fmt *args:
    @cargo run --quiet -p xtask -- fmt {{ args }}

# Check formatting without modifying files.
fmt-check *args:
    @cargo run --quiet -p xtask -- fmt-check {{ args }}

# Run Clippy across the workspace with warnings denied.
lint *args:
    @cargo run --quiet -p xtask -- lint {{ args }}

# Run the complete read-only static gate.
check *args:
    @cargo run --quiet -p xtask -- check {{ args }}

# Apply machine-applicable fixes and reformat.
fix *args:
    @cargo run --quiet -p xtask -- fix {{ args }}

# Report missing repository-scoped mise tools without changing the host.
doctor:
    @mise ls --local --missing --locked --no-header

# Run the release gate, rebuild, and verify the tailnet URL.
[unix]
ship *args:
    @cargo run --quiet -p xtask -- ship {{ args }}

# Run the hot-reloading hermetic development server.
[unix]
up *args:
    @cargo run --quiet -p xtask -- up {{ args }}

# Stop the detached server.
down *args: (backend::down args)

# Report server and multiplexer status.
status *args: (backend::status args)

# Select a multiplexer session interactively.
pick *args: (backend::pick args)

# Run tests, or use `just test coverage`; coverage defaults to quiet and forwards cargo-llvm-cov arguments.
test *args:
    @cargo run --quiet -p xtask -- test {{ args }}

# Run named Criterion terminal benchmarks; --fast selects the bounded preset.
bench *args:
    @cargo run --quiet -p xtask -- bench {{ args }}

# Measure the vendored xterm renderer in a pinned Playwright browser.
bench-browser *args:
    @cargo run --quiet -p xtask -- bench-browser {{ args }}
