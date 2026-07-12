set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'

# build + install sapp-serve into ~/.cargo/bin
install:
    @cargo install --path crates/server --locked

# build the sapp-serve release binary (crates/server/)
build:
    @cargo build --release --manifest-path crates/server/Cargo.toml

# build the Leptos client (Trunk -> crates/client/dist/, embedded by sapp-serve)
build-client:
    @NO_COLOR=true trunk --config crates/client/Trunk.toml build --release
    @touch crates/client/dist/.gitkeep

# start sapp-serve detached on 127.0.0.1 (mirror mode if SAPP_SESSION is set)
up: build
    @target/release/sapp-serve up

# stop sapp-serve
down:
    @target/release/sapp-serve down

# loopback assertion + zellij session list (`just status --json` for machine output)
status *flags:
    @target/release/sapp-serve status {{ flags }}

# interactive zellij session picker (what each multiplex connection runs)
pick: build
    @target/release/sapp-serve pick

# rebuild client + sapp-serve (re-embeds crates/client/dist) and restart
rebuild:
    @-target/release/sapp-serve down
    @NO_COLOR=true trunk --config crates/client/Trunk.toml build --release
    @touch crates/client/dist/.gitkeep
    @cargo build --release --manifest-path crates/server/Cargo.toml
    @target/release/sapp-serve up

# serve the desktop app locally with the committed demo transcript (`SAPP_MOCK_PORT`, default 7698)
mock-serve: build-client build
    @port="${SAPP_MOCK_PORT:-7698}"; \
    case "$port" in ''|*[!0-9]*) echo "SAPP_MOCK_PORT must be a numeric TCP port" >&2; exit 2;; esac; \
    state=".run/mock-state"; \
    rm -rf "$state"; mkdir -p "$state/sapp-phone-app"; \
    transcript="$PWD/crates/server/tests/fixtures/claude/turn-bash-edit.ndjson"; \
    printf '{"version":1,"sessions":{"demo":{"agent":"claude","cwd":"%s","started_at":"2026-07-01T09:00:00Z","last_seen":"2026-07-01T09:10:00Z","turn_count":3,"status":"running","ended_at":null,"session_id":"demo","transcript_path":"%s"}}}' "$PWD" "$transcript" > "$state/sapp-phone-app/agents.json"; \
    printf 'mock session ready: http://127.0.0.1:%s (open demo)\n' "$port"; \
    XDG_STATE_HOME="$PWD/$state" exec target/release/sapp-serve --interface 127.0.0.1 --port "$port"

# fail loud if leptosfmt (the Leptos view! formatter) is missing, with a fix hint
_require-leptosfmt:
    @command -v leptosfmt >/dev/null 2>&1 || { echo "leptosfmt not found — install with: cargo install leptosfmt" >&2; exit 1; }

# format Rust (workspace) and Leptos view! macros (leptosfmt)
fmt: _require-leptosfmt
    @cargo +"$(cat .rustfmt-nightly)" fmt --all
    @cargo +"$(cat .rustfmt-nightly)" fmt --manifest-path crates/client/Cargo.toml
    @leptosfmt crates/client/src

# check Rust + Leptos formatting and clippy; non-zero on drift or warnings
fmt-check: _require-leptosfmt
    @cargo +"$(cat .rustfmt-nightly)" fmt --all --check
    @cargo +"$(cat .rustfmt-nightly)" fmt --manifest-path crates/client/Cargo.toml --check
    @leptosfmt --check crates/client/src
    @cargo clippy --workspace --all-targets -- -D warnings

# fail if the legacy multiplexer is reintroduced into code/config/automation (SSH-0023)
check-no-legacy-mux:
    #!/usr/bin/env bash
    set -euo pipefail
    needle='t''mux'
    if git grep -niE "$needle" -- crates/application crates/domain crates/infra crates/server config scripts spec just justfile xtask; then
      echo "ERROR: legacy multiplexer reference reintroduced — SSH-0023 retired it for zellij" >&2
      exit 1
    fi
    echo "OK: no legacy-multiplexer references in code/config/automation"

# run structure/lint gates, then the Rust tests (wire + sapp-serve: unit, ops behavior, ws integration)
test *flags: check-no-legacy-mux fmt-check
    @cargo run --quiet -p xtask -- check-structure
    @cargo test {{ flags }}

# browser smoke: idempotent npm/playwright install + drive the real served page (xtask test-browser)
test-browser *flags:
    @cargo run --quiet -p xtask -- test-browser {{ flags }}
