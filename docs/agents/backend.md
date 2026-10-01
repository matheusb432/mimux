# Backend work

Read [Project architecture](architecture.md) before changing backend ownership or dependencies.

## Server boundary

The server is the process shell. Keep gRPC and WebTransport translation, status and protocol mapping, `mimux-server` argument parsing, dependency composition, and process lifetime there. Put feature decisions in application operations and concrete external I/O in infrastructure adapters.

Endpoint adapters may validate transport shape and translate application values to wire responses. They call exactly one application operation. Endpoint-local filtering, ordering, access policy, or feature validation belongs in the owning application slice.

Keep application operations local to their feature. Add a shared helper or port only when a second production caller, a genuine external boundary, or substantial named complexity earns it.

## Diagnostics

The server process root installs the only `tracing` subscriber. It writes JSONL records to `mimux-server.jsonl` under the log directory selected by `paths::resolve_log_directory`: `~/.local/state/mimux/logs` for an installed release server, `$XDG_STATE_HOME/mimux/logs` when that variable is set, and `.run/dev-state/logs` for hermetic and debug runs. On Linux, and whenever stderr is a terminal, the same records reach stderr, so the systemd journal keeps a copy; launchd's unrotated stderr file on macOS receives only panics and startup failures. `MIMUX_LOG` accepts a `tracing` env-filter directive such as `debug` or `mimux_infra=debug` and defaults to `info`.

Emit diagnostics as structured `tracing` events with named fields. Log every external child process at the adapter boundary: the spawned command, its pid, each signal Mimux sends, and its exit status. Routine tmux pane scans and quick-read directory lookups log at debug level and their process failures at warn. Directory lookup diagnostics at info would feed back into quick-read when a terminal follows the server log.

## Database lifecycle

The migration catalog lives in `crates/mimux-migrator/migrations` and uses gapless four-digit versions such as `0001_initial_schema.sql`. `mimux-migrator` is a library consumed by infrastructure, not an installed process. Refresh `crates/mimux-infra/schema.sql` with `just infra schema`; `just check` rejects snapshot or migration-version drift.

SQLx checks queries online against the ignored `.run/dev-state/data/mimux/mimux.db`. `just setup`, `just infra migrate-dev`, and the build automation initialize that disposable database without a query cache.

Infrastructure applies the embedded catalog while constructing the server's runtime pool, before any listener is bound or application state is read. A per-database lock serializes concurrent starts, SQLx applies each migration transactionally, and readiness validation rejects dirty, unknown, or changed ledger entries. Starting the server is the only way to migrate the platform database; there is no shipped migrator executable.

## Application database stores

The server shares one `mimux_infra::app_db::SqliteAppDb` per runtime database. `mimux_application::ports::app_db::AppDb` exposes feature capabilities and explicit write transaction creation. Feature store contracts live beside their interactors. Infrastructure feature accessors return unit structs and hold no shared state; the database owns runtime state through one outer `Arc`. Pass the transaction into store methods; keep decisions, sequencing, and commit calls in interactors. Store methods must not begin, commit, or roll back transactions, including through transaction-control SQL.

`db.projects().get(&id, db)` and `db.projects().list(db)` automatically share an immutable, sorted committed snapshot without acquiring a connection on cache hits. Mutation workflows read exact preconditions, such as project status, through their supplied write transaction and observe earlier writes in that transaction. All runtime writes affecting projects, including terminal-layout deletion through `ON DELETE SET NULL`, must use the shared store. Direct database edits and multiple server processes are outside the cache contract.

The infrastructure project feature owns `ProjectCache`, including lookup, invalidation, load coalescing, and refresh. Before a project-affecting statement is submitted, its store invalidates that cache, advances the generation, and marks the transaction for project refresh. Starting a transaction or writing unrelated data leaves the project snapshot intact. The adapter owns accepted commit completion even when its caller is cancelled. After database completion it releases waiting readers and, if the catalog has been loaded, signals a coalescing background refetch; mutation completion never awaits that refetch. Refetches do not hold the writer gate while querying, and publication rejects results overtaken by a newer write. A cache miss waits for outstanding writes and shares a bounded load with other readers. Failed loads are not cached. Rollbacks never publish uncommitted data.

The process root stops and joins the adapter worker after draining requests. Worker abort on drop is a fallback for interrupted startup or owners without an orderly shutdown.

## Stream and process lifecycles

- Give each terminal bridge one cancellation owner and converge every exit path on its teardown.
- Join spawned work. Abort-on-drop is a safety net, not the normal lifecycle.
- Bound queues, admission, waits, and shutdown. Treat saturation as a visible stop or refusal instead of buffering without limit.
- Keep blocking reads, process shutdown, and thread joins off asynchronous workers.
- Let the WebTransport connection's QUIC keep-alive and idle timeout detect a vanished peer. A lost connection ends every stream on it, so streams carry no application heartbeats.
- Keep protocol frames, capacities, keep-alive timing, and shutdown timings in source-owned types and tests rather than duplicating their values in agent documentation.

## Backend tests

Test pure decisions beside their application operations. Test adapters and process behavior through their real boundaries.

Server surface tests spawn the built `mimux-server` binary on an ephemeral port. Isolate application state in a temporary directory, provide external executable fixtures through the child process environment, and guard every child with kill-on-drop cleanup. Do not replace endpoint dependencies with in-process mocks when the process boundary is the behavior under test.

Follow [Verification](verification.md) for focused feedback, runtime driving, and the binding gate.
