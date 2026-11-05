# Backend work

Use [Architecture](architecture.md) for crate ownership and operation boundaries.
This guide covers adapters and shared runtime contracts.

## Server process

The server owns process composition, argument parsing, gRPC and WebTransport translation, embedded HTTP assets, and connection lifecycles.
An endpoint decodes the request, calls exactly one application operation, and maps its result.
Compose feature decisions or multiple operations in the application crate.
Keep byte and event pumps in the server.
After every successful mutation of state that live views follow, publish its [committed change](../../crates/mimux-server/src/state.rs); stream watchers, attention pushes, and clients' catalog caches reload only from these events.
Give each bridge one cancellation owner, join spawned work, and bound queues, admission, waits, and shutdown.
Abort-on-drop is a fallback; join work on ordinary shutdown.
Keep blocking reads, process shutdown, and thread joins off asynchronous workers.
Install the `tracing` subscriber only in this process root.
The server refuses to start without `[remote] name`, [this machine's name](../../crates/mimux-server/src/remote_hosts.rs) among the hosts that share agent threads; a hermetic server reads it only from the file `MIMUX_CONFIG` names, so every harness and recipe that starts one writes it there.

[The client build](../../xtask/src/verbs/client.rs) replaces each [compressible client file](../../xtask/src/verbs/client/precompress.rs) with its brotli and zstd encodings, which [the asset handler](../../crates/mimux-server/src/http/assets.rs) embeds and negotiates by `Accept-Encoding` without compressing at runtime.

## Infrastructure adapters

Infrastructure owns concrete SQL, storage decoding, filesystem access, external executables, multiplexer drivers, and PTYs.
Keep business decisions in application operations.

## Diagnostics

[Observability](../../crates/mimux-server/src/observability.rs) owns the server subscriber, JSONL output, stderr routing, and `MIMUX_LOG` filter.
[Path resolution](../../crates/mimux-server/src/paths.rs) owns installed and hermetic log locations.
For `just up`, inspect `.run/dev-state/logs/mimux-server.jsonl`; set `MIMUX_LOG=debug` before startup to include routine scans.

Emit structured `tracing` events with named fields.
[Child-process logging](../../crates/mimux-infra/src/child_process_log.rs) records commands, pids, signals, and exit status at adapter boundaries.
Keep routine tmux pane scans and quick-read directory lookups at debug and their process failures at warn.
Logging directory lookups at info can feed back into quick-read when a terminal follows the server log.

## Claude and Codex usage

[The usage monitor](../../crates/mimux-server/src/claude_usage.rs) keeps each Claude and Codex account's plan usage in [its ledger](../../crates/mimux-models/src/claude_usage/ledger.rs) and streams it as `WatchUsage`; the MUX-0320 specification's Usage section, in that pwf task's docs, owns its sources, accounts, and policy.
Status lines report usage through `ReportClaudeUsage` from any session on the machine.
The fetcher runs one worker per account [`usage.accounts`](../../crates/mimux-infra/src/claude_usage/accounts.rs) lists, and none without a list, because it reads OAuth tokens and calls an unofficial endpoint.
[The refresh operation](../../crates/mimux-application/src/claude_usage/refresh_claude_usage.rs) owns refresh, backoff, and credential waits; the ledger owns staleness, and the monitor republishes when a sample or failure turns out of date or a window resets.
[The adapter](../../crates/mimux-infra/src/claude_usage.rs) reads each stored login without writing it and never sends an expired token; once a token has expired or been refused, it runs the account's own `claude` with hooks disabled and the OAuth and API key variables removed.
A Codex account, which `harness = "codex"` lists, reads through [its own `codex app-server`](../../crates/mimux-infra/src/claude_usage/codex_app_server.rs) with `CODEX_HOME` set to the account's home and the API key variables removed; it places each rate-limit window by its length, since a plan with only a weekly limit reports it first.
Hermetic mode uses [the null adapter](../../crates/mimux-infra/src/hermetic.rs).

## Database lifecycle

[The migration catalog](../../crates/mimux-migrator/migrations) owns the gapless version sequence and schema changes.
Refresh [the schema snapshot](../../crates/mimux-infra/schema.sql) with `just infra schema` after changing migrations.
`just check` rejects version or snapshot drift.

SQLx checks queries online against the disposable database prepared by [database setup](../../xtask/src/verbs/database.rs).
Use `just infra migrate-dev` to refresh it; `just setup` and build automation also prepare it.
There is no query cache to maintain.

Infrastructure applies the embedded catalog while constructing the runtime pool, before binding listeners or reading application state.
A database lock serializes startup; each SQLx migration is transactional, and ledger validation rejects dirty, unknown, or changed entries.
The installed server migrates its database on startup; there is no separate installed migrator.

## Application database stores

The process shares one [SqliteAppDb](../../crates/mimux-infra/src/app_db.rs) per database.
[AppDb](../../crates/mimux-application/src/ports/app_db.rs) composes feature capabilities and explicit write transactions; [project store contracts](../../crates/mimux-application/src/projects/project_store.rs) define the project projections and persistence operations.
Application operations own transaction sequencing and business decisions; infrastructure owns SQL, decoding, and cache coordination.
Feature stores receive an explicit database or transaction context.
Operations start and complete transactions; store methods must not begin, commit, roll back, or create savepoints, including through transaction-control SQL.
Slices using SQLx directly keep their database workflow in the operation.

[ProjectCache](../../crates/mimux-infra/src/projects/project_cache.rs) shares an immutable, sorted committed snapshot for `get` and `list`.
Mutation preconditions use the supplied write transaction so they see earlier writes in that transaction.
All runtime project changes, including foreign-key effects from layout deletion, go through the shared stores.
Direct database edits and multiple server processes are outside the cache contract.

Before submitting a project-affecting statement, [the store](../../crates/mimux-infra/src/projects/project_store.rs) invalidates the cache, advances its generation, and marks the transaction for refresh.
Unrelated writes leave the snapshot intact.
The adapter completes an accepted commit even if its caller is cancelled and releases waiting readers after database completion.
It schedules a coalesced refetch for a loaded catalog without delaying mutation completion.
Refetches query without holding the writer gate and reject publication if a newer write overtakes them.
Cache misses wait for outstanding writes and share a bounded load; failed loads and uncommitted data are never cached.

[Agent threads](../../crates/mimux-application/src/agents/agent_thread_store.rs) are written behind the agent registry by [one writer](../../crates/mimux-server/src/agents/persistence.rs) per process, one transaction per drained batch; it publishes each commit's last sync revision for replication watchers and stores what is left before the database worker stops.
A save leaves a thread as the store holds it when another host's claim of its row outranks the registry's, and the registry yields the thread.
Replication watchers read a host's own rows by sync revision up to the last revision a commit published, so the thread and review reads of a page see every row in that range whatever commits meanwhile; reviews take revisions from the same series in their own transactions.
A merge writes only the rows it takes that differ from those held, with each thread's settling instant, and stores the peer's cursor; the agent thread view rereads after commits and merges rather than per stream frame, its closed-history pages read the settling index after a cursor, and whether a host holds closed threads older than the history lists reads that host's settling index once past it.

The process root drains requests before stopping and joining the database worker.
Abort-on-drop handles interrupted startup or owners without orderly shutdown.
Read [the catalog cache reference](../project-catalog-cache.md) when changing this coordination.

## Adapter and process verification

Use focused tests for pure decisions and the real adapter or executable boundary for external behavior.
Server integration tests under [mimux-server/tests](../../crates/mimux-server/tests) launch the built server on an ephemeral port.
Provide temporary application state and external executable fixtures through the child environment, with kill-on-drop cleanup.
Keep tests independent of the user's application state.

[Verification](verification.md) owns command selection and runtime driving.
[Terminal](terminal.md#stream-and-resume-contracts) owns terminal backpressure and recovery behavior.
