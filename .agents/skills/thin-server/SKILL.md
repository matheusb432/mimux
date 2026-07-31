---
name: thin-server
description: Use in Mimux when adding, changing, reviewing, or debugging Rust in crates/backend/server (the mimux-serve binary) — HTTP endpoints, WebSocket dispatch, the stream/PTY bridge, ops subcommands — and before verifying or committing any such change.
---

# Thin Server

## Overview

`crates/backend/server` is the process shell of `mimux-serve`: transport, process lifetime, composition. If a handler contains a decision, it is in the wrong layer.

## Binding gate

Raw `cargo` skips the lint gates. Verify with:

```bash
just check
just test
```

`just check` runs the formatter checks, workspace Clippy with warnings denied, `xtask check-structure`, the SQLx cache check, and the ast-grep rules; `just test` runs the workspace and client host suites through the captured gate. Served-UI changes also need `just test --e2e` or `just test --all`.

## Where code goes

| Concern | Home |
| -- | -- |
| Invariants, entities, value objects | `crates/models` |
| Feature operations (commands/queries/handlers) | `crates/backend/application/src/<feature>/<operation>.rs` |
| Ports | `crates/backend/application/src/ports.rs` |
| Adapters (fs, multiplexer, PTY, config stores) | `crates/backend/infra` |
| HTTP endpoint wrappers — thin | `crates/backend/server/src/http/endpoints/<feature>/<operation>.rs` |
| Byte/event pumps | `crates/backend/server/src/stream` |
| Ops, picker, CLI shell, bootstrap | `crates/backend/server/src/{ops,picker,cli,main}` |
| Running-server dependencies (`AppState`) | `crates/backend/server/src/state.rs` |
| Shared serde DTOs | `crates/wire` |

Filtering, mapping, or validation logic inline in an endpoint handler is a placement bug even at 20 lines — move it into the application slice; the wrapper stays a thin adapter.

## Stream & PTY lifetimes

- Every exit path converges on ONE cancellation owner (`BridgeCancellation`); no detached tasks. `abort` and `Drop` are safety nets, never the plan.
- A vanished peer usually never errors the socket: dead-but-OPEN WebSockets are caught by the 20s ping / 45s `LivenessTimeout`, not by `recv()` failing. Any inbound frame refreshes liveness.
- PTY output flows through a bounded `mpsc(256)`; the blocking reader `try_send`s and cancels on `Full` instead of buffering or blocking.
- Teardown order: cancel → `session.shutdown()` (SIGTERM, 2s grace, SIGKILL, always reap) → join the reader thread → drop your own senders → await the forward task. Shutdown and joins block: run them on `spawn_blocking`.
- Stream callers send the `{"type":"mode","attach":bool}` frame before bridging; the bridge stays session-agnostic.

## Hermetic tests

Unit-test pure logic near the code. Server surface tests spawn the real binary (`CARGO_BIN_EXE_mimux-serve`) on an ephemeral port. Put a strict `--mux` executable fixture on child `PATH`; point `--loom` at a tempdir fixture (see `tests/support`, `tests/common`). Never inject in-process mocks or fake ports. Guard children with kill-on-drop. PTY children strip tmux and Zellij marker variables.

## Common mistakes

| Mistake | Fix |
| -- | -- |
| "`cargo test` passed → commit" | `just check` + `just test` is the gate |
| Logic in a wrapper "because it's small" | Application slice; wrapper stays thin |
| Cleanup triggered only by socket error | Liveness timeout catches silent peer death |
| Kill/join on the async worker | `spawn_blocking` |
| Mocked `TerminalClient` for endpoint tests | Real binary + stub executables |
