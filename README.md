# mimux

Attach your phone to an already-running **Codex** (or **Claude Code**, or anything) session on your
desktop — a thin, self-hosted terminal mirror, $0, no third-party control plane. It is a
**zellij / terminal viewer first**: agnostic to what runs inside the session (Codex, Claude Code, a
build, `vim` — all just bytes on the wire). **Linux-first** since ADR-0004; the original Windows
stack lives at the `windows-v0.1.0` tag.

Server-side multiplexer is **zellij** (tmux retired, SSH-0023). Do not reintroduce tmux.

Design spec + phasing live in `docs/planning/specs/`, decisions in `docs/ADR/`, diagrams in
`docs/diagrams/`, and per-phase handoffs in `docs/handoffs/`.

## Status

- **Phase 0 — local mirror:** DONE. psmux + `sapp-serve` (our 64-bit Rust ConPTY web bridge; it
  replaced ttyd — see `docs/ADR/0001-ttyd-unusable-on-native-windows.md`) mirror a live session to
  a desktop browser at `http://127.0.0.1:7681`.
- **Phase 1 — TLS/WSS over LAN:** DONE. Caddy + a real Let's Encrypt cert (ACME DNS-01 via DDNS)
  front sapp-serve, so iPhone Safari gets a no-warning `wss://` terminal on the LAN.
- **Phase 2 — PWA + ergonomics:** code-complete on `main` (pending the on-device gate). Installable
  PWA (manifest + service worker + Add-to-Home-Screen), fixed **80×24** geometry with pixel-only
  zoom (the phone never resizes the desktop), a **⋯ command menu** (Interrupt / Close / Send) with
  double- and send-confirmations, an opt-in raw-key **keybar**, **idle re-auth** (drop the socket +
  explicit Resume), and **full theming** (Clay/Paper/Slate/Nocturne + a custom creator, encoded in
  `start_url`). Stack: a thin PWA shell over xterm.js — `docs/ADR/0002-phase-2-frontend-pwa-shell-over-xtermjs.md`.
  Details: `docs/handoffs/2026-06-04-phase-2-pwa-code-complete.md`.

## Develop on Linux (primary platform)

> Linux-first since `docs/ADR/0004-pivot-to-linux-first.md`; the retired Windows op-layer (scoop,
> psmux, Tabby, the PowerShell `up/down/status` scripts) is preserved at the `windows-v0.1.0` tag.

Prereqs: `rustup` (stable toolchain), `zellij`, and `node` for the browser smoke. One-time setup:

```bash
rustup target add wasm32-unknown-unknown
cargo install trunk --locked
```

The op-layer is `sapp-serve` Rust subcommands (`up`/`down`/`status`/`pick`); `just` recipes are
bash-runner, POSIX-first glue over the binary and small tested `.sh` wrappers (ADR-0005):

```bash
just build           # release sapp-serve (embeds client/dist via RustEmbed)
just build-client    # Leptos client (Trunk) -> client/dist/
just up              # full bring-up: preflights/tests, DDNS/cert, sapp-serve, Caddy
just status          # assert loopback-only + list zellij sessions (--json for machine output)
just pick            # the interactive zellij session picker (same one each connection runs)
just down            # stop it
just rebuild-serve   # client + server rebuild, then restart (client/dist is embedded at compile time)
just test            # full suite: serve domain + cargo test -p xtask (all xtask verbs)
just test-browser    # Playwright drives the real served page (xtask test-browser)
just build-caddy     # xcaddy build with the DDNS DNS provider
just ddns-set        # lower-level: point DDNS at CADDY_LAN_IP from .env
just cert --prod     # lower-level: render/validate Caddyfile and obtain the production cert
just caddy-up        # lower-level: start/reload Caddy on https://<ddns>:<CADDY_PORT>
just caddy-status    # lower-level: verify Caddy is listening on CADDY_LAN_IP:CADDY_PORT
just caddy-down      # lower-level: stop Caddy
```

`sapp-serve up` resolves the port from `--port`, then `$SAPP_PORT` (env or `.env`), then 7681;
`SAPP_SESSION=<name>` switches multiplex (picker per connection) to mirror (one shared session).

The phase-1 TLS layer (Caddy + DDNS certs: `just cert / ddns-set / build-caddy /
operator-runbook`) is Linux-first, with pure helpers covered by `cargo test -p xtask` (ShellSpec retired).

## Tests

- **Rust** (`just serve test`): pure logic (picker decisions, /proc/net/tcp parsing, loopback assert,
  wire adapter) plus behavior tests that run the real binary (`up`/`status`/`down` cycle, picker
  EOF) and the ws-stream integration test.
- **xtask** (`just test` / `just tls test` / `just agent test`): `cargo test -p xtask` covers env/dotenv parsing, Caddy/DDNS helper logic, operator runbook rendering, Codex profile migration, the Claude transcript shim helpers, TLS commands, agent commands, up orchestration, and browser install logic. ShellSpec is retired.
- **Browser** (`just test-browser`): `xtask test-browser` — idempotent npm +
  Playwright Chromium install (flake-guard retry, playwright >= 1.60 pinned), then `r2-app.mjs`
  and `r3-app.mjs` drive the REAL served Leptos page against a fixture session.

Secrets live in a gitignored `.env` (`.env.example` documents the keys); rendered configs and keys
stay in gitignored `secrets/`.
