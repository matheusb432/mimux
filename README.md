# mimux

Attach your phone to an already-running **Codex** (or **Claude Code**, or anything) session on a
Windows desktop — a thin, self-hosted terminal mirror, $0, no third-party control plane. It is a
**psmux / terminal viewer first**: agnostic to what runs inside the session (Codex, Claude Code, a
build, `vim` — all just bytes on the wire).

Design spec + phasing live in `docs/superpowers/specs/`, decisions in `docs/ADR/`, diagrams in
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

## Run it

Prereq: [`scoop`](https://scoop.sh) is the toolchain manager (psmux + Caddy come from pinned
manifests in `config/scoop/`); `sapp-serve` builds from `server/`. `just install` bootstraps scoop
if missing.

```powershell
just install         # pinned psmux + Caddy via scoop; build sapp-serve
just codex-profile   # add the hardened `codex -p phone` profile
just patch-tabby     # Tabby shell/code launch inside psmux (close Tabby first)
just cert            # obtain/renew the Caddy cert (ACME DNS-01); `just cert -Prod` for production
just rebuild-serve   # build (re-embeds web/) + (re)start sapp-serve + Caddy
just status          # assert loopback-only sapp-serve + LAN-bound Caddy; list sessions
just down            # stop the stack
```

Open the PWA on the **desktop** at `http://127.0.0.1:7681`, or on the **phone** (same Wi-Fi, trusted
cert) at `https://<your-ddns>.ddns.example:8443` — then *Add to Home Screen* to install it.

> **Editing the web UI:** `web/` is embedded into `sapp-serve` **at compile time** (RustEmbed), so
> after changing anything under `web/` you must run **`just rebuild-serve`** — a plain `just up`
> would serve the previously-built bundle.

## Tests

- **PowerShell unit** (`just test`, ~8s): pure logic, no processes — picker decisions, sapp-serve
  command/liveness helpers, codex-profile migration, dotenv. Side effects are split behind libs so
  the decisions are testable in isolation.
- **Live flow** (`just test-flow`): the real stack — psmux ptys + sapp-serve on loopback (psmux is
  itself a scriptable pty, so `new-session -d` + `send-keys` + `capture-pane` reproduce a browser/
  phone with no browser).
- **Rust** (`just test-rust`): sapp-serve unit tests.
- **Browser** (`just test-browser`): Playwright drives the REAL embedded page — `browser-test.mjs`
  (T1–T4: picker render, keystroke reaches the shell, server stays alive, auto-reconnect) then
  `pwa-test.mjs` (manifest + service worker, command-menu bytes, confirmations, idle drop + Resume,
  fixed geometry/zoom, keymap + theming).
- `just test-all` runs the PowerShell unit + flow suites. Every suite **skips cleanly** when its
  deps (psmux / sapp-serve / node) are absent and exits non-zero on a real failure.

Every flow/browser session is prefixed `sapptest-` and killed in teardown, so your real sessions are
untouched.

Secrets live in a gitignored `.env` (`.env.example` documents the keys); rendered configs and keys
stay in gitignored `secrets/`.
