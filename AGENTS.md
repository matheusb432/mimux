# Agent Instructions

`mimux` is a Linux-first phone terminal and file viewer. The workspace contains a Rust server, a Leptos CSR client, shared application layers, and repository automation in `xtask`.

## Architecture

| Path | Responsibility |
| -- | -- |
| `crates/wire` | Serde request and response types shared across the HTTP boundary. |
| `crates/models` | Entities, value objects, and invariants. |
| `crates/backend/application` | Feature operations, pure policies, and external ports. |
| `crates/backend/infra` | Filesystem, multiplexer, PTY, project-source, and configuration adapters. |
| `crates/frontend/transport` | Sans-I/O client connection state machine. |
| `crates/backend/server` | The `sapp-serve` process root, Axum adapters, WebSocket dispatch, stream pumps, and operational subcommands. |
| `crates/frontend/client` | The Leptos phone UI. |
| `xtask` | Build, test, TLS, browser, agent, and release automation. |
| `tests/e2e` | The `playwright-rs` browser harness and the browser smokes. |

Dependencies point inward. `models` owns validated entities, value objects, and invariants; `wire` owns the Serde DTOs shared across HTTP and WebSocket boundaries. Backend packages do not depend on frontend packages, frontend packages do not depend on backend packages, `infra` does not depend on `wire`, and `server` does not depend on `transport`.

Each application operation lives in one operation-named file under `crates/backend/application/src/<feature>/` and exposes one public `execute` function. Server endpoints call exactly one application operation in the form `<operation>::execute(...)`. Private support modules such as `persistence.rs` remain private and do not expose operations.

Keep `crates/backend/server` thin. HTTP endpoints translate Axum requests and responses; feature decisions belong in `crates/backend/application`; external I/O belongs in `crates/backend/infra`; long-lived byte and event pumps belong in `crates/backend/server/src/stream`.

Named terminal opens go through `OpenTerminal`. An existing live session is reattached without `--create`; otherwise the application opens the user's login shell in the explicit working directory, a matching project directory, the user's home directory, or `/` when no home directory is available. `TerminalClient` keeps `crates/backend/application` and `crates/models` multiplexer-agnostic. `xtask check-structure` enforces this boundary.

## Client

- Use Leptos 0.8 CSR patterns from `.agents/skills/leptos/`.
- Style components with literal Tailwind v4 utilities in `view!`. Theme variables, safe-area layout, and keyframes belong in `crates/frontend/client/styles/tailwind.css`.
- Tailwind scans literal strings in Rust source. Do not construct utility names at runtime.
- Keep browser APIs in component shells and pure logic in host-testable modules.
- `sapp-serve` embeds `crates/frontend/client/dist` at compile time. After a client change, run `just build-client && just build`; rebuilding one half leaves the served application stale.

## Automation and verification

- Put automation logic in `xtask`. Keep `just` recipes as thin forwarders.
- Use `just check` plus `just test` for the binding gate. `check` owns every read-only static check (formatter checks, clippy, check-structure, the SQLx cache check, ast-grep rules); `test` runs only tests, through the captured gate (summary table, `RESULT` line, full log under `target/xtask/logs/`). Raw `cargo test` omits the static checks and the client host tests.
- Use `just test --e2e` for browser smokes only and `just test --all` for the full test matrix.
- Browser smokes live in `tests/e2e` and run through `cargo test`, which discovers them; a new spec needs a module line in `tests/e2e/tests/browser.rs` and nothing else.
- Add `--evidences` to keep a screenshot for every spec under `.artifacts/e2e/success/<engine>/`. The run prints each engine directory that contains screenshots once. Failing specs write to `.artifacts/e2e/fail/<engine>/` with or without the flag.
- Use `just up` for the hermetic development loop. It builds both halves, stores configuration under `.run/dev-state/`, and uses null multiplexer and project adapters.
- Linux is the supported platform.

## Repository skills

- Read `.agents/skills/thin-server/` before changing, reviewing, or debugging `crates/backend/server`.
- Read `.agents/skills/leptos/` before changing Leptos client code.
- Use `.agents/skills/verify/` when a server or application change needs a runtime drive.

## Planning

Write a focused spec or plan before significant product, architecture, or workflow changes. Store specs in `docs/planning/specs/` and plans in `docs/planning/plans/`.

## Claude Code skill bridge

Portable skills live in `.agents/skills/`. `just bootstrap` creates the gitignored `.claude/skills` symlink that lets Claude Code discover them. Never replace that symlink with a real directory.
