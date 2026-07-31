# Mimux

Mimux is a Linux phone terminal and file viewer. The workspace contains a Rust server, a Leptos CSR client, shared domain crates, and Rust automation.

## Ownership

| Path | Responsibility |
| -- | -- |
| `crates/models` | Validated entities, value objects, and invariants |
| `crates/wire` | Serde DTOs for HTTP and WebSocket boundaries |
| `crates/backend/application` | Feature operations, pure policies, and external ports |
| `crates/backend/infra` | Filesystem, multiplexer, PTY, project-source, and configuration adapters |
| `crates/backend/server` | Axum adapters, WebSocket dispatch, stream pumps, operational commands, and process startup |
| `crates/frontend/transport` | Sans-I/O connection state machine |
| `crates/frontend/client` | Leptos phone UI |
| `xtask` | Build, test, TLS, browser, and release automation |
| `tests/e2e` | `playwright-rs` browser tests |

## Architecture

Dependencies point toward domain and application policy:

- `models` has no transport, framework, or adapter concerns.
- `wire` owns boundary serialization, not domain behavior.
- Backend crates do not depend on frontend crates; frontend crates do not depend on backend crates.
- `infra` does not depend on `wire`; `server` does not depend on `transport`.

Each application operation lives in `crates/backend/application/src/<feature>/<operation>.rs` and exposes one public `execute` function. A server endpoint translates boundary types and calls exactly one operation as `<operation>::execute(...)`. Support modules remain private.

`server` is an adapter and process root. Feature decisions belong in `application`, external I/O belongs in `infra`, and long-lived byte or event pumps belong in `server/src/stream`.

Named terminal opens go through `OpenTerminal`. A live session is reattached without `--create`. A new session opens the login shell in the first available location: the explicit working directory, a matching project directory, the user's home directory, or `/`. `TerminalClient` keeps application and model code independent of the multiplexer.

`xtask check-structure` enforces these boundaries.

## Client

The client dependency direction is `app -> pages -> entities -> shared`:

- `app` composes providers, routing, persistent navigation, global styles, and application-lifetime listeners.
- `pages` owns route screens, page state, and page-specific browser adapters.
- `entities` owns reusable product state and operations.
- `shared` contains domain-free UI and browser infrastructure.

Add no `features` or `widgets` layer until concrete ownership or reuse requires it.

Modules with children use sibling facades: `foo.rs` declares and exposes selected items from `foo/`. Do not add `mod.rs`, import another slice's children, import between sibling slices, or depend upward. Routable components use the name `XView` and live in `x_view.rs` at the page-slice root. Facades contain only module declarations and selected imports or re-exports.

`app::router::AppRoute` owns route paths. Pages receive navigation callbacks instead of importing `app` or sibling pages. Normalize `/?term=<name>` to `/terminal?term=<name>` before router startup.

Use literal Tailwind v4 utilities in `view!`; generated class names are not scanned. Global styles and the application icon live under `src/app/`, xterm assets under `src/pages/terminal/assets/`, and Trunk-managed PWA files under `pwa/`.

Keep browser APIs in component shells and pure decisions in host-testable modules. `mimux-serve` embeds `crates/frontend/client/dist`, serves its index for extensionless HTML navigation, and returns 404 for missing static assets.

## Automation

Implement automation in `xtask`; keep `just` recipes as thin forwarders. Run the binding gate after changes:

```sh
just fmt
just check
just test
```

`just check` owns static analysis. `just test` runs the binding suite through `xtk_test`, including client host tests. Raw `cargo test` is not the repository gate.

Use `just build-client --release` for a client-only artifact. For client routing, lifecycle, DOM, PWA, or served-client changes, build the embedding server before the browser gate:

```sh
just build --release
just test --e2e
```

Run `just test --all` for the full matrix. Add `--evidences` to retain successful browser screenshots; failures always retain evidence.

Discover the current repository and module recipes from their help:

```sh
just --list
just --list frontend
just --list backend
```

Use `just up` for the hermetic development loop. It stores configuration under `.run/dev-state/` and uses null multiplexer and project adapters.

## Repository skills

- Read `.agents/skills/thin-server/` before changing, reviewing, or debugging `crates/backend/server`.
- Read `.agents/skills/leptos-client/` before changing the Leptos client.
- Use `.agents/skills/verify/` for runtime verification of server or application changes.

## Planning

Write significant product, architecture, or workflow specifications under `docs/planning/specs/`. Store executable plans under `docs/planning/plans/`.
