set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set windows-shell := ["bash", "-eu", "-o", "pipefail", "-c"]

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

# Build the embedded client and install all Mimux executables into Cargo's binary directory.
install *args:
    @just frontend build --release
    @cargo install --path crates/mimux --locked --force {{ args }}

# Serve the development-only component preview gallery.
# Holt locates its preview stylesheet output through an OUT_DIR ancestor named `target`.
preview-components *args:
    @CARGO_BUILD_BUILD_DIR='{{ justfile_directory() }}/target/build' NO_COLOR=true trunk --config crates/mimux-browser/dev/Trunk.toml serve {{ args }}

# Apply all repository formatters.
fmt *args:
    cargo fmt --all
    leptosfmt --quiet crates/mimux-browser/src crates/mimux-browser/dev

# Check formatting without modifying files.
fmt-check *args:
    cargo fmt --all --check
    leptosfmt --quiet --check crates/mimux-browser/src crates/mimux-browser/dev

# Run Clippy across the workspace with warnings denied.
lint *args:
    buf lint
    PLAYWRIGHT_SKIP_DRIVER_DOWNLOAD=1 cargo clippy --workspace --all-targets -- -D warnings

# Run the complete read-only static gate.
check *args: fmt-check lint
    cargo run --quiet -p xtask -- check-structure
    cargo run --quiet -p xtask -- check-shared-libraries
    cargo run --quiet -p xtask -- schema --check
    ast-grep scan
    ast-grep test --test-dir rule-tests --skip-snapshot-tests

# Apply machine-applicable fixes and reformat.
fix *args:
    PLAYWRIGHT_SKIP_DRIVER_DOWNLOAD=1 cargo clippy --fix --workspace --all-targets --allow-dirty {{ args }}
    just fmt

# Report missing repository-scoped mise tools without changing the host.
doctor:
    @mise ls --local --missing --locked --no-header

# Provision system packages and development tools with Mise.
bootstrap *args:
    mise bootstrap --yes {{ args }}

# Fetch dependencies and initialize the disposable development database.
setup *args:
    cargo fetch {{ args }}
    cargo run --quiet -p xtask -- database-setup

# Run the release gate, rebuild, and deploy the loopback server.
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

# Run non-E2E workspace tests by default; use --e2e, --all, or `just test coverage` for broader scopes.
test *args:
    @cargo run --quiet -p xtask -- test {{ args }}

# Run named Criterion terminal benchmarks; --fast selects the bounded preset.
bench *args:
    @cargo run --quiet -p xtask -- bench {{ args }}

# Compare raw and Protobuf terminal WebSockets with fixed release workloads and reports.
bench-transport *args:
    @cargo run --quiet --release -p mimux-benchmarks --bin terminal_transport_report -- {{ args }}

# Measure the vendored xterm renderer in a pinned Playwright browser.
bench-browser *args:
    @cargo run --quiet -p xtask -- bench-browser {{ args }}
