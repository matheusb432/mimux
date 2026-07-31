# Mimux

Mimux lets a phone control terminal sessions and browse files on a Linux workstation. The Rust server listens on loopback, serves an embedded Leptos PWA, and bridges terminal traffic over WebSockets. Tailscale Serve provides the phone-facing HTTPS endpoint.

## Capabilities

- Opens terminal tabs from profiles. A live multiplexer session is reattached; otherwise the server opens the user's login shell in an explicit working directory, a matching project directory, or the user's home directory.
- Renders terminals with xterm.js and supports touch input, a configurable keybar, tab switching, font settings, and terminal color schemes.
- Browses directories and reads text or image files through a read-only Files view.
- Stores themes and terminal settings locally. Profiles use an embedded local SQLite application database and require no external database service.
- Installs as a PWA. The service worker caches the static application shell while server data remains network-first.

The server refuses non-loopback binds. Remote access is expected to pass through `tailscale serve`, which terminates HTTPS and forwards to the local server.

## Requirements

Local development requires:

- Linux and mise 2026.7.18 or newer.
- The tools and Rust target declared in `mise.toml`.

Live terminal use also requires tmux by default. Zellij remains available through `--mux zellij`. Repository-aware terminal profiles use `loom` when it is available. `just ship` additionally requires Tailscale and `curl`. Nothing in the repository requires Node.js or npm: the client build uses the Tailwind v4 standalone CLI and the browser smokes use the Node binary bundled with the Playwright driver, both provisioned under `.cache/`.

Install the declared tools once:

```bash
mise bootstrap --yes
just doctor
```

## Develop locally

Run the hermetic development server:

```bash
just up
```

This builds the client, embeds it in a debug `mimux-serve`, and runs the server in the foreground at `http://127.0.0.1:7681`. Hermetic mode stores application data under `.run/dev-state/data/` and does not invoke the machine's multiplexer or `loom` installation.

Use the repository gates while editing:

```bash
just check
just fmt
just test
```

After a client change, rebuild both embedded halves:

```bash
just build
```

## Serve the phone build

Create the local environment file and confirm `MIMUX_PORT`:

```bash
cp .env.example .env
just ship
```

`just ship` runs the full gate, rebuilds the release client and server, configures Tailscale Serve, and checks the resulting HTTPS URL. It prints the phone URL when the checks pass. Tailscale MagicDNS and HTTPS must be enabled for the tailnet, and the phone must be joined to that tailnet.

## Commands

| Command | Purpose |
| -- | -- |
| `just up` | Builds both halves and runs the hermetic development server in the foreground. |
| `just up --release` | Builds both halves in release mode and runs them locally without replacing the shipped application. |
| `just build-client [--release]` | Builds only the Leptos client and its owned assets. |
| `just build [--release]` | Builds the frontend before the backend server that embeds it. |
| `just check` | Runs read-only formatting, architecture, Clippy, SQLx, and ast-grep checks. |
| `just fmt` | Formats Rust, Leptos view macros, and Markdown. |
| `just fmt-check` | Checks Rust, Leptos view macros, and Markdown formatting. |
| `just doctor` | Reports missing declared mise tools and bootstrap packages. |
| `just test` | Runs the workspace and client host-test suites. |
| `just test --e2e` | Runs the browser smokes on chromium and webkit; set `MIMUX_BROWSER` for one engine. |
| `just test --all` | Runs the binding gate and browser smokes. |
| `just status` | Reports listeners, loopback enforcement, the recorded process, and multiplexer sessions. |
| `just down` | Stops the detached server recorded in `.run/serve.pid`. |
| `just ship` | Runs the release bring-up through the Tailscale HTTPS smoke. |
| `just --list` | Lists the complete recipe surface. |

## Configuration

`.env.example` documents the runtime variables:

- `MIMUX_PORT` selects the loopback port. The default is `7681`.
- `MIMUX_SESSION` selects the fixed-session fallback bridge used by detached serve mode. Without it, that fallback opens the interactive picker.

Tmux is the release default. Pass `--mux zellij` before or after an operational subcommand to select Zellij, for example `mimux-serve up --mux zellij`. The JSON status report exposes the selected executable check as `muxOnPath`.

Set `MIMUX_TERM_CAPTURE` to a directory to record raw server-to-client terminal bytes for rendering diagnostics:

```bash
MIMUX_TERM_CAPTURE="$PWD/.run/captures" just ship
```

Each terminal bridge writes `term-<session>-<millis>.bin` in that directory. Capture is disabled when the variable is unset.

## Architecture

The workspace keeps decisions separate from transports and external tools:

| Crate | Responsibility |
| -- | -- |
| `crates/models` | Validated entities, value objects, and invariants. |
| `crates/wire` | Serde DTOs shared across HTTP and WebSocket boundaries. |
| `crates/backend/application` | Feature operations, pure policies, and external ports. |
| `crates/backend/infra` | Filesystem, multiplexer, PTY, project-source, and configuration adapters. |
| `crates/backend/server` | Axum process root, endpoint adapters, server-owned stream bridge, and operational CLI. |
| `crates/frontend/transport` | Client-only sans-I/O connection state machine. |
| `crates/frontend/client` | Leptos CSR phone interface organized as `app -> pages -> entities -> shared`. |

Dependencies point inward: shared crates do not depend on runtime crates, backend packages do not depend on frontend packages, and frontend packages do not depend on backend packages. Application operations live in operation-named files, and server endpoints call exactly one application operation in the form `<operation>::execute(...)`.

A named terminal request calls `OpenTerminal`. The application selects a live-session attach or opens the user's login shell in the explicit working directory, a matching project directory, the user's home directory, or `/` when no home directory is available. The server owns the bounded PTY/WebSocket bridge; the frontend transport crate owns only the client connection state machine.

Design specifications live in [`docs/planning/specs/`](docs/planning/specs/), and interactive diagrams live in [`docs/diagrams/`](docs/diagrams/).
