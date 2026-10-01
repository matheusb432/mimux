set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set windows-shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set positional-arguments

mod infra 'just/infra.justfile'
mod cli 'just/cli.justfile'
mod frontend 'just/frontend.justfile'
mod server 'just/server.justfile'
mod tls 'just/tls.justfile'

_default:
    @just --list --unsorted

# Build the frontend before the backend server that embeds it.
[group('build')]
build *args:
    @cargo run --quiet -p xtask -- build {{ args }}

# Build only the Leptos client.
[group('build')]
build-client *args:
    @just frontend build "$@"

# Serve the development-only component preview gallery.
# Holt locates its preview stylesheet output through an OUT_DIR ancestor named `target`.
[group('build')]
preview-components *args:
    @CARGO_BUILD_BUILD_DIR='{{ justfile_directory() }}/target/build' NO_COLOR=true trunk --config crates/mimux-browser/dev/Trunk.toml serve {{ args }}

# Apply all repository formatters.
[group('quality')]
fmt *args:
    buf format -w
    cargo fmt --all
    leptosfmt --quiet crates/mimux-browser/src crates/mimux-browser/dev

# Check formatting without modifying files.
[group('quality')]
fmt-check *args:
    buf format --diff --exit-code
    cargo fmt --all --check
    leptosfmt --quiet --check crates/mimux-browser/src crates/mimux-browser/dev

# Run Clippy across the workspace and the browser's wasm32 build with warnings denied.
[group('quality')]
lint *args:
    buf lint
    PLAYWRIGHT_SKIP_DRIVER_DOWNLOAD=1 cargo clippy --workspace --all-targets -- -D warnings
    cargo clippy -p mimux-browser --all-targets --target wasm32-unknown-unknown -- -D warnings
    CARGO_BUILD_BUILD_DIR='{{ justfile_directory() }}/target/build' cargo clippy -p mimux-browser --example component-preview --features component-preview --target wasm32-unknown-unknown -- -D warnings

# Run the complete read-only static gate.
[group('quality')]
check *args: fmt-check lint
    cargo run --quiet -p xtask -- check-structure
    cargo run --quiet -p xtask -- check-shared-libraries
    cargo run --quiet -p xtask -- schema --check
    ast-grep scan --globs '!vendor/**'
    ast-grep test --test-dir rule-tests --skip-snapshot-tests

# Apply machine-applicable fixes and reformat.
[group('quality')]
fix *args:
    PLAYWRIGHT_SKIP_DRIVER_DOWNLOAD=1 cargo clippy --fix --workspace --all-targets --allow-dirty {{ args }}
    just fmt

# Provision system packages and fetch workspace dependencies with Mise.
[group('setup')]
bootstrap *args:
    mise bootstrap --yes {{ args }}

# Fetch dependencies and initialize the disposable development database.
[group('setup')]
setup *args:
    cargo fetch {{ args }}
    cargo run --quiet -p xtask -- database-setup
    @just install-browsers

# Run the release gate, rebuild, and deploy the loopback server.
[group('release')]
[unix]
ship *args:
    @cargo run --quiet -p xtask -- ship {{ args }}

# Build the embedded client and update the installed CLI and server binaries.
[group('release')]
update *args: (cli::update args)

# Run the hot-reloading hermetic development server.
[group('development')]
[unix]
up *args:
    @cargo run --quiet -p xtask -- up {{ args }}

# Stop the detached server.
[group('development')]
down *args: (server::down args)

# Install matching Playwright browsers; defaults to Chromium.
[group('setup')]
install-browsers *args:
    @PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-e2e --bin install-browsers -- "$@"

# Report server and multiplexer status.
[group('development')]
status *args: (server::status args)

# Select a multiplexer session interactively.
[group('development')]
pick *args: (server::pick args)

# Windows cannot link duplicate executable names from the distribution and process-root packages.
test_exclusions_windows := if os() == "windows" { "--exclude mimux" } else { "" }

# Run the non-E2E workspace with Nextest. Extra arguments select a focused Cargo scope.
[group('quality')]
test *args:
    @if [ "$#" -eq 0 ]; then \
      cargo nextest run --workspace --exclude mimux-e2e {{ test_exclusions_windows }}; \
      CARGO_BUILD_BUILD_DIR='{{ justfile_directory() }}/target/build' cargo nextest run -p mimux-browser --example component-preview --features component-preview -E 'test(stories::)'; \
    else \
      cargo nextest run "$@"; \
    fi

# Run workspace doctests, which Nextest does not execute.
[group('quality')]
test-docs:
    @cargo test --doc --workspace --exclude mimux-e2e

# Build release artifacts, then run the Chromium phone journeys.
[group('quality')]
test-e2e *args:
    @just build --release
    @just _test-e2e "$@"

# Run browser journeys and retain screenshots for passing specs.
[group('quality')]
test-e2e-evidences *args:
    @MIMUX_E2E_EVIDENCES=1 just test-e2e "$@"

# Verify xterm renderer and phone layout contracts against the release client.
[group('quality')]
test-rendering *args:
    @just build --release
    @just _test-rendering "$@"

[private]
_test-rendering *args:
    @PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo nextest run --locked -p mimux-e2e --test rendering --profile e2e "$@"

# Run every host test, doctest, and release-built browser journey.
[group('quality')]
test-all *args:
    @just test "$@"
    @just test-docs
    @just test-e2e
    @just _test-rendering

[private]
_test-e2e *args:
    @PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo nextest run --locked -p mimux-e2e --test browser --profile e2e "$@"

# Run the full test matrix against release artifacts already built by the caller.
[private]
_test-all-prebuilt:
    @just test
    @just test-docs
    @just _test-e2e
    @just _test-rendering

# Collect Nextest and doctest coverage, then remove the isolated coverage target.
[group('quality')]
coverage *args:
    @if [ "$#" -eq 0 ]; then \
      cargo llvm-cov nextest --workspace --exclude mimux-e2e; \
    else \
      cargo llvm-cov nextest "$@"; \
    fi
    @cargo +nightly llvm-cov --doc --workspace
    @cargo clean --target-dir target/llvm-cov-target

# Compare Criterion terminal benchmarks against the local baseline. Use --update to replace it.
[arg("benchmark", help="Benchmark target or all", pattern="all|terminal-quick-read|terminal-transport|terminal-wire")]
[arg("case", help="Exact Criterion benchmark case")]
[arg("update", long="update", value="--save-baseline local", help="Compare and replace the local baseline")]
[arg("quick", long="quick", value="--quick", help="Stop once Criterion reaches statistical significance")]
[group('performance')]
bench benchmark="all" case="" update="--baseline local" quick="":
    CRITERION_HOME="{{ justfile_directory() }}/.artifacts/benchmarks/criterion" cargo bench --locked -p mimux-benchmarks {{ if benchmark == "all" { "--bench terminal_quick_read --bench terminal_transport --bench terminal_wire" } else { "--bench " + replace(benchmark, "-", "_") } }} -- {{ if case == "" { "" } else { quote(case) + " --exact" } }} {{ update }} {{ quick }}

# Measure project Git-ignore filtering through the release server's gRPC boundary.
[group('performance')]
bench-files *args:
    @cargo build --locked --release -p mimux-server
    @cargo run --locked --release -p mimux-benchmarks --bin file_ignore_report -- {{ args }}

# Measure Files catalog requests and SQLite reads with the release application.
[group('performance')]
bench-projects *args:
    @just build-client --release
    @cargo build --locked --release -p mimux-benchmarks --bin project_catalog_server
    @MIMUX_SERVER_EXE="{{ justfile_directory() }}/target/release/project_catalog_server" PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" MIMUX_BROWSER=chromium cargo run --locked --release -p mimux-e2e --bin project_catalog_report -- {{ args }}

# Measure the vendored xterm renderer in a pinned Playwright browser.
[arg("case", help="Run one xterm case, such as write/4k")]
[arg("fast", long="fast", value="write/4k", help="Run only the bounded write/4k case")]
[group('performance')]
bench-browser case="" fast="":
    @just build --release
    @PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked -p mimux-e2e --bin install-browsers
    @{{ if fast + case == "" { "" } else { "MIMUX_BENCH_CASE=" + quote(if fast == "" { case } else { fast }) } }} PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo bench --locked -p mimux-e2e --bench terminal_xterm

# Compare release-browser Terminal, Files, and Settings swipes with local baselines.
[group('performance')]
bench-swipes *args:
    @just build --release
    @MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked --release -p mimux-e2e --bin terminal_swipe_report -- {{ args }}

# Compare browser renderer memory and CPU for 4-10 open terminals.
[group('performance')]
bench-terminal-browser *args:
    @just build --release
    @MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked --release -p mimux-e2e --bin terminal_browser_report -- {{ args }}

# Compare visible TUI catch-up and simulated foreground recovery through isolated tmux.
[group('performance')]
bench-terminal-stream *args:
    @just build --release
    @MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked --release -p mimux-e2e --bin terminal_stream_report -- {{ args }}

# Compare profile workspace project-list rendering against the local baseline.
[group('performance')]
bench-terminal-picker *args:
    @just build --release
    @MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked --release -p mimux-e2e --bin terminal_picker_report -- {{ args }}

# Compare profile editor rendering with the local baseline, excluding setup and saving.
[group('performance')]
bench-profile-projects *args:
    @just build --release
    @MIMUX_BROWSER=chromium PLAYWRIGHT_DRIVER_CACHE_DIR="{{ justfile_directory() }}/.cache/playwright-driver" cargo run --locked --release -p mimux-e2e --bin profile_projects_report -- {{ args }}
