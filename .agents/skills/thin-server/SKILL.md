---
name: thin-server
description: Use in mimux when adding, changing, reviewing, or debugging Rust in crates/server (the sapp-serve binary) — HTTP endpoints, WebSocket dispatch, the stream/PTY bridge, ops subcommands — and before verifying or committing any such change.
---

# Thin Server

## Overview

`crates/server` is the process shell of `sapp-serve`: transport, process lifetime, composition. If a handler contains a decision, it is in the wrong layer.

## Binding gate

Raw `cargo` skips the lint gates. Verify with:

```bash
just fmt
just test
```

`just test` = client host tests, `just serve test`, `xtask check-structure`, workspace clippy `-D warnings`, and the Rust suites (quiet by default; `--verbose` for full tool logs). Served-UI changes also need `just test --e2e` (browser smokes only) or `just test --all` (gate + browser smokes).

## Where code goes

| Concern | Home |
| -- | -- |
| Invariants, entities, value objects | `crates/domain` |
| Feature operations (commands/queries/handlers) | `crates/application/src/<feature>/<operation>.rs` |
| Ports | `crates/application/src/ports.rs` |
| Adapters (fs, zellij, PTY, hub, stores) | `crates/infra` |
| HTTP endpoint wrappers — thin | `crates/server/src/http/endpoints/<feature>/<operation>.rs` |
| Byte/event pumps | `crates/server/src/stream` |
| Ops, picker, CLI shell, bootstrap | `crates/server/src/{ops,picker,cli,main}` |
| Mediators (`HookMediator` = hook CLI; `AppMediator` = HTTP ops) | `crates/server/src/state.rs` |
| Shared serde DTOs | `crates/wire` |

Filtering, mapping, or validation logic inline in an endpoint handler is a placement bug even at 20 lines — move it into the application slice; the wrapper stays a thin adapter. Summary/session-tracking work: see `agent-session-tracking`.

## Stream & PTY lifetimes

- Every exit path converges on ONE cancellation owner (`BridgeCancellation`); no detached tasks. `abort` and `Drop` are safety nets, never the plan.
- A vanished peer usually never errors the socket: dead-but-OPEN WebSockets are caught by the 20s ping / 45s `LivenessTimeout`, not by `recv()` failing. Any inbound frame refreshes liveness.
- PTY output flows through a bounded `mpsc(256)`; the blocking reader `try_send`s and cancels on `Full` instead of buffering or blocking.
- Teardown order: cancel → `session.shutdown()` (SIGTERM, 2s grace, SIGKILL, always reap) → join the reader thread → drop your own senders → await the forward task. Shutdown and joins block: run them on `spawn_blocking`.
- Stream callers send the `{"type":"mode","attach":bool}` frame before bridging; the bridge stays session-agnostic.

## Hermetic tests

Unit-test pure logic near the code. For server surfaces, do NOT inject in-process mocks or fake ports: spawn the real binary (`CARGO_BIN_EXE_sapp-serve`) on an ephemeral port with `--zellij`/`--loom` pointed at stub executables in tempdirs (see `tests/support`, `tests/common`). Guard children with kill-on-drop so panics never leak processes. PTY children strip `ZELLIJ*` env so attach runs as an external client.

## Common mistakes

| Mistake | Fix |
| -- | -- |
| "`cargo test` passed → commit" | `just fmt` + `just test` is the gate |
| Logic in a wrapper "because it's small" | Application slice; wrapper stays thin |
| Cleanup triggered only by socket error | Liveness timeout catches silent peer death |
| Kill/join on the async worker | `spawn_blocking` |
| Mocked `ShellClient` for endpoint tests | Real binary + stub executables |
