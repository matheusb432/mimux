# mimux

Attach your phone to an already-running **Codex** (or **Claude Code**, or anything) session on your desktop — a thin, self-hosted terminal mirror, $0, no third-party control plane. It is a **zellij / terminal viewer first**: agnostic to what runs inside the session (Codex, Claude Code, a build, `vim` — all just bytes on the wire). **Linux-first** since ADR-0004; the original Windows stack lives at the `windows-v0.1.0` tag.

Server-side multiplexer is **zellij** (tmux retired, SSH-0023). Do not reintroduce tmux.

Design spec + phasing live in `docs/planning/specs/`, decisions in `docs/adr/`, diagrams in `docs/diagrams/`, and per-phase handoffs in `docs/handoffs/`.

## Status

- **Phase 0 — local mirror:** DONE. psmux + `sapp-serve` (our 64-bit Rust ConPTY web bridge; it replaced ttyd — see `docs/adr/0001-ttyd-unusable-on-native-windows.md`) mirror a live session to a desktop browser at `http://127.0.0.1:7681`.
- **Phase 1 — TLS/WSS over the tailnet:** DONE. `tailscale serve` fronts sapp-serve with a managed cert on the node's MagicDNS name, so the phone gets a no-warning `wss://` terminal at `https://<node>.<tailnet>.ts.net` — no DDNS, no Caddy, no port-forwarding. (History: this began as Caddy + a DDNS ACME DNS-01 cert; see `docs/planning/specs/2026-07-09-native-shell-vs-pwa-evaluation-design.md`.)
- **Phase 2 — PWA + ergonomics:** code-complete on `main` (pending the on-device gate). Installable PWA (manifest + service worker + Add-to-Home-Screen), fixed **80×24** geometry with pixel-only zoom (the phone never resizes the desktop), a **⋯ command menu** (Interrupt / Close / Send) with double- and send-confirmations, an opt-in raw-key **keybar**, **idle re-auth** (drop the socket + explicit Resume), and **full theming** (Clay/Paper/Slate/Nocturne + a custom creator, encoded in `start_url`). Stack: a thin PWA shell over xterm.js, since superseded by the structured-stream renderer direction (`docs/adr/0003-phone-renderer-structured-stream-app-view.md`). Details: `docs/handoffs/2026-06-04-phase-2-pwa-code-complete.md`.

## Develop on Linux (primary platform)

> Linux-first since `docs/adr/0004-pivot-to-linux-first.md`; the retired Windows op-layer (scoop, psmux, Tabby, the PowerShell `up/down/status` scripts) is preserved at the `windows-v0.1.0` tag.

Prereqs: `rustup` (stable toolchain), `zellij`, and `node` for the browser smoke. One-time setup:

```bash
rustup target add wasm32-unknown-unknown
cargo install trunk --locked
```

Day-to-day:

```bash
just fmt
just test
just --list   # full recipe set
```

The op-layer is `sapp-serve` Rust subcommands (`up`/`down`/`status`/`pick`); `just` recipes are bash-runner, POSIX-first glue over the binary and small tested `.sh` wrappers (ADR-0005):

```bash
just build           # release sapp-serve (embeds crates/client/dist via RustEmbed)
just build-client    # Leptos client (Trunk) -> crates/client/dist/
just ship            # full bring-up: preflights/tests, sapp-serve rebuild, tailscale serve, URL smoke
just up              # hermetic dev run (debug builds of both halves, scratch state under .run/dev-state/, Ctrl-C to stop); -r for release builds
just status          # assert loopback-only + list zellij sessions (--json for machine output)
just pick            # the interactive zellij session picker (same one each connection runs)
just down            # stop it
just rebuild-serve   # crates/client + crates/server rebuild, then restart (crates/client/dist is embedded at compile time)
just test            # binding gate: fmt-check + check-no-legacy-mux + check-structure + workspace/client Rust tests, quiet by default
just test --e2e      # browser smokes only (xtask test-browser), mutually exclusive with --all
just test --all      # the gate plus browser smokes
just test --verbose  # full tool logs instead of the terse default; composes with any of the above
just tls up          # expose sapp-serve on the tailnet via `tailscale serve` (HTTPS 443)
just tls status      # verify tailscale serve exposes HTTPS on the tailnet (exit 3 when not)
just tls down        # stop the HTTPS proxy (`tailscale serve reset`)
```

> Phone HTTPS runs over Tailscale. One-time: enable MagicDNS + "Enable HTTPS" in the tailnet admin console and join the phone to the tailnet; then `just tls up` serves the phone URL.

### Capturing raw terminal output (debugging garbled rendering)

Set `SAPP_TERM_CAPTURE` to a directory before bringing the server up; every terminal attach then tees its raw server→client byte stream to `<dir>/term-<session>-<millis>.bin`. Reproduce the garble on the phone, then inspect/share the `.bin`. Unset by default (zero overhead).

```
SAPP_TERM_CAPTURE="$PWD/.run/captures" just ship
```

`sapp-serve up` resolves the port from `--port`, then `$SAPP_PORT` (env or `.env`), then 7681; `SAPP_SESSION=<name>` switches multiplex (picker per connection) to mirror (one shared session).

The phase-1 TLS layer is `tailscale serve` (`just tls up / down / status`): it provisions a managed cert for the node's MagicDNS name and reverse-proxies HTTPS to sapp-serve, with pure arg/JSON helpers covered by `cargo test -p xtask` (ShellSpec retired).

## Tests

- **Rust** (`just serve test`): pure logic (picker decisions, /proc/net/tcp parsing, loopback assert, wire adapter) plus behavior tests that run the real binary (`up`/`status`/`down` cycle, picker EOF) and the ws-stream integration test.
- **xtask** (`just test` / `just tls test` / `just agent test`): `cargo test -p xtask` covers env/dotenv parsing, `tailscale serve` arg/JSON helpers, Codex profile migration, the Claude transcript shim helpers, TLS commands, agent commands, ship orchestration, and browser install logic. The crate lives at repo-root `xtask/`; ShellSpec is retired.
- **Browser** (`just test --e2e`): `xtask test-browser` — idempotent npm + Playwright Chromium install (flake-guard retry, playwright >= 1.60 pinned), then `r2-app.mjs` and `r3-app.mjs` drive the REAL served Leptos page against a fixture session.

Secrets live in a gitignored `.env` (`.env.example` documents the keys); rendered configs and keys stay in gitignored `secrets/`.
