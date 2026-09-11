# Backend work

Read [Project architecture](architecture.md) before changing backend ownership or dependencies.

## Server boundary

The server is the process shell. Keep gRPC and WebSocket translation, status and protocol mapping, `mimux-server` argument parsing, dependency composition, and process lifetime there. Put feature decisions in application operations and concrete external I/O in infrastructure adapters.

Endpoint adapters may validate transport shape and translate application values to wire responses. They call exactly one application operation. Endpoint-local filtering, ordering, access policy, or feature validation belongs in the owning application slice.

Keep application operations local to their feature. Add a shared helper or port only when a second production caller, a genuine external boundary, or substantial named complexity earns it.

## Diagnostics

The server process root installs the only `tracing` subscriber. It writes JSONL records to `mimux-server.jsonl` under the log directory selected by `paths::resolve_log_directory`: `~/.local/state/mimux/logs` for an installed release server, `$XDG_STATE_HOME/mimux/logs` when that variable is set, and `.run/dev-state/logs` for hermetic and debug runs. The same records reach stderr, so the systemd journal keeps a copy. `MIMUX_LOG` accepts a `tracing` env-filter directive such as `debug` or `mimux_infra=debug` and defaults to `info`.

Emit diagnostics as structured `tracing` events with named fields. Log every external child process at the adapter boundary: the spawned command, its pid, each signal Mimux sends, and its exit status. The periodic tmux pane scan logs at debug level and its failures at warn.

## Database lifecycle

The migration catalog lives in `crates/mimux-migrator/migrations` and uses gapless four-digit versions such as `0001_initial_schema.sql`. `mimux-migrator` is a library consumed by infrastructure, not an installed process. Refresh `crates/mimux-infra/schema.sql` with `just infra schema`; `just check` rejects snapshot or migration-version drift.

SQLx checks queries online against the ignored `.run/dev-state/data/mimux/mimux.db`. `just setup`, `just infra migrate-dev`, and the build automation initialize that disposable database without a query cache.

Infrastructure applies the embedded catalog while constructing the server's runtime pool, before any listener is bound or application state is read. A per-database lock serializes concurrent starts, SQLx applies each migration transactionally, and readiness validation rejects dirty, unknown, or changed ledger entries. `just infra migrate` enters the same library through xtask for explicit maintenance; there is no shipped migrator executable.

## Stream and process lifecycles

- Give each terminal bridge one cancellation owner and converge every exit path on its teardown.
- Join spawned work. Abort-on-drop is a safety net, not the normal lifecycle.
- Bound queues, admission, waits, and shutdown. Treat saturation as a visible stop or refusal instead of buffering without limit.
- Keep blocking reads, process shutdown, and thread joins off asynchronous workers.
- Keep protocol frames, capacities, heartbeat policy, and shutdown timings in source-owned types and tests rather than duplicating their values in agent documentation.

## Backend tests

Test pure decisions beside their application operations. Test adapters and process behavior through their real boundaries.

Server surface tests spawn the built `mimux-server` binary on an ephemeral port. Isolate application state in a temporary directory, provide external executable fixtures through the child process environment, and guard every child with kill-on-drop cleanup. Do not replace endpoint dependencies with in-process mocks when the process boundary is the behavior under test.

Follow [Verification](verification.md) for focused feedback, runtime driving, and the binding gate.
