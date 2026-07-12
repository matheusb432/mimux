# mimux — Linux-first recipes (ADR-0004/0005).
# Logic lives in Rust subcommands or tested scripts; root recipes are daily-driver forwarders.
set shell := ["bash", "-eu", "-o", "pipefail", "-c"]

mod serve 'just/serve.justfile'
mod tls 'just/tls.justfile'
mod agent 'just/agent.justfile'
mod md 'just/md.justfile'

# list recipes
default:
    @just --list

# build + install sapp-serve into ~/.cargo/bin
install:
    @just serve install

# build the sapp-serve release binary (crates/server/)
build:
    @just serve build

# build the Leptos client (Trunk -> crates/client/dist/, embedded by sapp-serve)
build-client:
    @just serve build-client

# regenerate the embedded terminal webfont CSS (Maple Mono 400+500) into crates/client/maple-mono.css
update *args:
    @cargo run --quiet -p xtask -- update-fonts {{ args }}

# Format Rust, Leptos view! macros, and Markdown in place.
fmt:
    @just serve fmt
    @just md fmt

# Check Rust/Leptos/Markdown formatting plus clippy; non-zero on drift or warnings.
fmt-check:
    @just serve fmt-check
    @just md fmt-check

# run tests + release-rebuild both halves, bring up the tailscale serve HTTPS proxy, smoke the tailnet URL (-f/--force skips the test preflight)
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

# loopback assertion + zellij session list (`just status --json` for machine output)
status *flags:
    @just serve status {{ flags }}

# interactive zellij session picker (what each multiplex connection runs)
pick:
    @just serve pick

# rebuild client + sapp-serve (re-embeds crates/client/dist) and restart
rebuild-serve:
    @just serve rebuild

# serve the desktop app locally with the committed demo transcript (`SAPP_MOCK_PORT`, default 7698)
mock-serve:
    @just serve mock-serve

# binding gate (fmt-check, check-no-legacy-mux, check-structure, workspace/client Rust tests), quiet by default; --e2e = browser smokes only (excl. --all); --all = gate + browser smokes; --verbose = full tool logs, composes with any scope
test *args:
    @cargo run --quiet -p xtask -- test {{ args }}

# add the hardened codex -p phone profile to ~/.codex/config.toml
codex-profile:
    @just agent codex-profile

# One-time repo setup: link .claude/skills -> .agents/skills so Claude Code sees cross-agent skills.
bootstrap:
    @just agent bootstrap
