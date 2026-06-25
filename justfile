# mimux — Linux-first recipes (ADR-0004/0005).
# Logic lives in Rust subcommands or tested scripts; root recipes are daily-driver forwarders.
set shell := ["bash", "-eu", "-o", "pipefail", "-c"]

mod serve 'just/serve.justfile'
mod tls 'just/tls.justfile'
mod agent 'just/agent.justfile'

# list recipes
default:
    @just --list

# build + install sapp-serve into ~/.cargo/bin
install:
    @just serve install

# build the sapp-serve release binary (server/)
build:
    @just serve build

# build the Leptos client (Trunk -> client/dist/, embedded by sapp-serve)
build-client:
    @just serve build-client

# format Rust + Leptos view! macros (`just fmt --check` to gate on drift)
fmt *flags:
    @just serve fmt {{ flags }}

# run preflights/tests, then bring up sapp-serve + Caddy HTTPS proxy
[unix]
up:
    @cargo run --quiet -p xtask -- up

# stop sapp-serve
down:
    @just serve down

# loopback assertion + zellij session list (`just status --json` for machine output)
status *flags:
    @just serve status {{ flags }}

# interactive zellij session picker (what each multiplex connection runs)
pick:
    @just serve pick

# rebuild client + sapp-serve (re-embeds client/dist) and restart
rebuild-serve:
    @just serve rebuild

# serve the desktop app locally with the committed demo transcript (`SAPP_MOCK_PORT`, default 7698)
mock-serve:
    @just serve mock-serve

# run all local tests (full xtask suite covers env, caddy, proc, tls, agent, up, browser)
test:
    @just serve test
    @cargo test --quiet -p xtask

# browser smoke: idempotent npm/playwright install + drive the real served page
test-browser:
    @just serve test-browser

# point the DDNS A-record at an IP (default CADDY_LAN_IP from .env)
ddns-set *flags:
    @just tls ddns-set {{ flags }}

# start Caddy as the LAN HTTPS reverse proxy for sapp-serve
[unix]
caddy-up:
    @just tls up

# stop the LAN HTTPS reverse proxy
[unix]
caddy-down:
    @just tls down

# check the LAN HTTPS reverse proxy listener
[unix]
caddy-status:
    @just tls status

# render Caddyfile + obtain the real cert (staging by default; `just cert --prod` for production)
cert *flags:
    @just tls cert {{ flags }}

# build caddy from source (xcaddy + pinned ddns module)
build-caddy:
    @just tls build-caddy

# render the personal Phase 1 operator runbook (live .env secrets) into gitignored secrets/
operator-runbook:
    @just tls operator-runbook

# add the hardened codex -p phone profile to ~/.codex/config.toml
codex-profile:
    @just agent codex-profile

# One-time repo setup: link .claude/skills -> .agents/skills so Claude Code sees cross-agent skills.
bootstrap:
    @just agent bootstrap
