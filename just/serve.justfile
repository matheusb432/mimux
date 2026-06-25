set shell := ["bash", "-eu", "-o", "pipefail", "-c"]
set working-directory := '..'

# build + install sapp-serve into ~/.cargo/bin
install:
    cargo install --path server --locked

# build the sapp-serve release binary (server/)
build:
    cargo build --release --manifest-path server/Cargo.toml

# build the Leptos client (Trunk -> client/dist/, embedded by sapp-serve)
build-client:
    NO_COLOR=true trunk --config client/Trunk.toml build --release

# start sapp-serve detached on 127.0.0.1 (mirror mode if SAPP_SESSION is set)
up: build
    target/release/sapp-serve up

# stop sapp-serve
down:
    target/release/sapp-serve down

# loopback assertion + zellij session list (`just status --json` for machine output)
status *flags:
    target/release/sapp-serve status {{flags}}

# interactive zellij session picker (what each multiplex connection runs)
pick: build
    target/release/sapp-serve pick

# rebuild client + sapp-serve (re-embeds client/dist) and restart
rebuild:
    -target/release/sapp-serve down
    NO_COLOR=true trunk --config client/Trunk.toml build --release
    cargo build --release --manifest-path server/Cargo.toml
    target/release/sapp-serve up

# serve the desktop app locally with the committed demo transcript (`SAPP_MOCK_PORT`, default 7698)
mock-serve: build-client build
    port="${SAPP_MOCK_PORT:-7698}"; \
    case "$port" in ''|*[!0-9]*) echo "SAPP_MOCK_PORT must be a numeric TCP port" >&2; exit 2;; esac; \
    mkdir -p .run/sessions; \
    cp server/tests/fixtures/claude/turn-bash-edit.ndjson .run/sessions/demo.ndjson; \
    printf 'mock session ready: http://127.0.0.1:%s (open demo)\n' "$port"; \
    exec target/release/sapp-serve --interface 127.0.0.1 --port "$port"

# fail loud if leptosfmt (the Leptos view! formatter) is missing, with a fix hint
_require-leptosfmt:
    @command -v leptosfmt >/dev/null 2>&1 || { echo "leptosfmt not found — install with: cargo install leptosfmt" >&2; exit 1; }

# format Rust (rustfmt, workspace + detached client) and Leptos view! macros (leptosfmt); `--check` exits non-zero on drift
fmt *flags: _require-leptosfmt
    cargo +"$(cat .rustfmt-nightly)" fmt --all {{flags}}
    cargo +"$(cat .rustfmt-nightly)" fmt --manifest-path client/Cargo.toml {{flags}}
    leptosfmt {{flags}} client/src

# fail if the legacy multiplexer is reintroduced into code/config/automation (SSH-0023)
check-no-legacy-mux:
    #!/usr/bin/env bash
    set -euo pipefail
    needle='t''mux'
    if git grep -niE "$needle" -- server config scripts spec just justfile; then
      echo "ERROR: legacy multiplexer reference reintroduced — SSH-0023 retired it for zellij" >&2
      exit 1
    fi
    echo "OK: no legacy-multiplexer references in code/config/automation"

# run the Rust tests (wire + sapp-serve: unit, ops behavior, ws integration) after the fmt + legacy-multiplexer gates
test: check-no-legacy-mux (fmt "--check")
    cargo test

# browser smoke: idempotent npm/playwright install + drive the real served page (xtask test-browser)
test-browser *flags:
    cargo run --quiet -p xtask -- test-browser {{flags}}
