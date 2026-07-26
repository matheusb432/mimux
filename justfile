# mimux recipes.
# Root recipes forward to the embedded xtask or workspace crates.
set shell := ["bash", "-eu", "-o", "pipefail", "-c"]

mod serve 'just/serve.justfile'
mod tls 'just/tls.justfile'
mod agent 'just/agent.justfile'

# List recipes.
default:
    @just --list

# build + install sapp-serve into ~/.cargo/bin
install:
    @just serve install

# build the sapp-serve release binary (crates/backend/server/)
build:
    @just serve build

# build the Leptos client (Trunk -> crates/frontend/client/dist/, embedded by sapp-serve)
build-client:
    @just serve build-client

# regenerate the embedded terminal webfont CSS (Maple Mono 400+500) into crates/frontend/client/maple-mono.css
update *args:
    @cargo run --quiet -p xtask -- update-fonts {{ args }}

# refresh the committed SQLx query cache; pass --check to verify drift
prepare *args:
    @cargo run --quiet -p xtask -- prepare {{ args }}

# Format Rust, Leptos view! macros, and Markdown in place.
fmt *args:
    @cargo run --quiet -p xtask -- fmt {{ args }}

# Check Rust/Leptos/Markdown formatting without modifying files; non-zero on drift.
fmt-check *args:
    @cargo run --quiet -p xtask -- fmt-check {{ args }}

# run clippy across the workspace with warnings denied
lint:
    @cargo run --quiet -p xtask -- lint

# read-only static gate: formatter checks + clippy + check-structure + sqlx cache + ast-grep
check:
    @cargo run --quiet -p xtask -- check

# apply clippy fixes, then format
fix *args:
    @cargo run --quiet -p xtask -- fix {{ args }}

# static gate + full test matrix, release-rebuild both halves, bring up the tailscale serve HTTPS proxy, smoke the tailnet URL (-f/--force skips the gate preflights)
[unix]
ship *args:
    @cargo run --quiet -p xtask -- ship {{ args }}

# dev run: rebuild the client (debug) + run sapp-serve --hermetic in the foreground; -r/--release for release builds
[unix]
up *args:
    @cargo run --quiet -p xtask -- up {{ args }}

# stop sapp-serve
down:
    @just serve down

# loopback assertion + multiplexer session list (`just status --json` for machine output)
status *flags:
    @just serve status {{ flags }}

# interactive multiplexer session picker (what each multiplex connection runs)
pick:
    @just serve pick

# rebuild client + sapp-serve (re-embeds crates/frontend/client/dist) and restart
rebuild-serve:
    @just serve rebuild

# test matrix through the captured gate (tests only; static checks live in `just check`); --e2e = browser only; --all = both; --evidences = keep e2e screenshots under .artifacts/e2e; --verbose = live logs
test *args:
    @cargo run --quiet -p xtask -- test {{ args }}

# add the hardened codex -p phone profile to ~/.codex/config.toml
codex-profile:
    @just agent codex-profile

# One-time repo setup: link .claude/skills -> .agents/skills so Claude Code sees cross-agent skills.
bootstrap:
    @just agent bootstrap
