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

# Serve the development-only component preview gallery.
preview-components *args:
    @NO_COLOR=true trunk --config crates/frontend/mimux-client/dev/Trunk.toml serve {{ args }}

# Apply all repository formatters.
fmt *args:
    cargo fmt --all
    leptosfmt --quiet crates/frontend/mimux-client/src crates/frontend/mimux-client/dev

# Check formatting without modifying files.
fmt-check *args:
    cargo fmt --all --check
    leptosfmt --quiet --check crates/frontend/mimux-client/src crates/frontend/mimux-client/dev

# Run Clippy across the workspace with warnings denied.
lint *args:
    PLAYWRIGHT_SKIP_DRIVER_DOWNLOAD=1 cargo clippy --workspace --all-targets -- -D warnings

# Run the complete read-only static gate.
check *args: fmt-check lint
    cargo run --quiet -p xtask -- check-structure
    cargo run --quiet -p xtask -- check-shared-libraries
    cargo run --quiet -p xtask -- prepare --check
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

# Fetch the Rust dependencies for this checkout.
setup *args:
    cargo fetch {{ args }}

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

# Run non-E2E workspace tests by default; use --e2e, --all, or `just test coverage` for broader scopes.
test *args:
    @cargo run --quiet -p xtask -- test {{ args }}

# Run named Criterion terminal benchmarks; --fast selects the bounded preset.
bench *args:
    @cargo run --quiet -p xtask -- bench {{ args }}

# Measure the vendored xterm renderer in a pinned Playwright browser.
bench-browser *args:
    @cargo run --quiet -p xtask -- bench-browser {{ args }}
