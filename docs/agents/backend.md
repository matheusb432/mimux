# Backend work

Use [Architecture](architecture.md) for crate ownership and operation boundaries.
This guide covers adapters and shared runtime contracts.

## Server and adapter boundaries

[Server instructions](../../crates/mimux-server/AGENTS.md) own endpoint, event, and lifecycle rules; [infrastructure instructions](../../crates/mimux-infra/AGENTS.md) own adapters and store coordination.
[The client build](../../xtask/src/verbs/client.rs) precompresses [eligible files](../../xtask/src/verbs/client/precompress.rs) to brotli and zstd; [the asset handler](../../crates/mimux-server/src/http/assets.rs) embeds and negotiates them without runtime compression.

## Diagnostics

[Observability](../../crates/mimux-server/src/observability.rs) owns the server subscriber, JSONL output, stderr routing, and `MIMUX_LOG` filter.
[Path resolution](../../crates/mimux-server/src/paths.rs) owns installed and hermetic log locations.
For `just up`, inspect `.run/dev-state/logs/mimux-server.jsonl`; set `MIMUX_LOG=debug` before startup to include routine scans.

[Child-process logging](../../crates/mimux-infra/src/child_process_log.rs) records commands, pids, signals, and exit status at adapter boundaries.

Each paired browser page reports how it started, and the server logs a `client page started` event with its device.
[Page starts](../../crates/mimux-browser/src/views/connections/page_start.rs) own the session-storage marker that separates a page that ended without unloading, as when iOS ends its process, from one the app or the user replaced, with the app's reason.

## Claude and Codex usage

[The usage monitor](../../crates/mimux-server/src/claude_usage.rs) keeps each Claude and Codex account's plan usage in [its ledger](../../crates/mimux-models/src/claude_usage/ledger.rs) and streams it as `WatchUsage`.
Status lines report usage through `ReportClaudeUsage` from any session on the machine.
The fetcher runs one worker per account [`usage.accounts`](../../crates/mimux-infra/src/claude_usage/accounts.rs) lists, and none without a list, because it reads OAuth tokens and calls an unofficial endpoint.
[The refresh operation](../../crates/mimux-application/src/claude_usage/refresh_claude_usage.rs) owns refresh, backoff, and credential waits; the ledger owns staleness, and the monitor republishes when a sample or failure turns out of date or a window resets.
[The adapter](../../crates/mimux-infra/src/claude_usage.rs) reads each stored login without writing it and never sends an expired token; once a token has expired or been refused, it runs the account's own `claude` with hooks disabled and the OAuth and API key variables removed.
A Codex account, which `harness = "codex"` lists, reads through [its own `codex app-server`](../../crates/mimux-infra/src/claude_usage/codex_app_server.rs) with `CODEX_HOME` set to the account's home and the API key variables removed; it places each rate-limit window by its length, since a plan with only a weekly limit reports it first.
Hermetic mode uses [the null adapter](../../crates/mimux-infra/src/hermetic.rs).

## pwf tasks

[The pwf adapter](../../crates/mimux-infra/src/pwf.rs) reads and adds the owner's tasks through this machine's `pwf` command, one instance on [the server's state](../../crates/mimux-server/src/state.rs) shared by the agent monitor, which names agents' linked tasks with `pwf task get`, and [the task tracker service](../../crates/mimux-wire/proto/mimux/v1/task_tracker_service.proto).
The service lists every project's active tasks with `pwf task list --all --status active --long=json`, since without `--all` pwf narrows a listing to the box's default projects and a page, and reads the choices `pwf session` accepts with `pwf session-options --json`, whose contract pwf's CLI guide owns.
It adds a task with `pwf task add --json --request-id=ID PROJECT -- SHORTHAND`, where the client's request ID makes pwf return the first task to a retry instead of adding another, and drafts one with `pwf task add --dry-run --json PROJECT -- SHORTHAND`, which adds nothing; the `--` passes shorthand that starts with `-` as text.
[The task model](../../crates/mimux-models/src/task_tracker.rs) owns the shorthand and request ID rules the server checks before running pwf.
Each command runs within the adapter's time and output bounds, and a listing that outgrows its bound fails as too large rather than being read in part; the task model cuts each body, a draft's included, to its preview bound on a character boundary and marks it cut.
A listed task whose fields do not parse is left out and counted, and the options leave out agents and efforts mimux does not know; other output the adapter cannot read fails the request.
A missing `pwf` command and pwf's exit statuses 69 and 75, for a server it cannot reach or that never answered, fail with their own reasons, and other failures carry pwf's stderr without clap's usage block, as the service contract lists.
An add that fails as unreachable or out of time may have added its task, and one whose stderr says pwf added the task but could not read it back fails as unconfirmed rather than as pwf's other failures do; a retry with the same request ID returns the task either way.

## Resource monitors

Resource monitors record what this machine's tmux server, each session's processes, mimux-server, mimux-gui, and the system use, so an agent can look for optimization chances over a stretch of work.
[The service contract](../../crates/mimux-wire/proto/mimux/v1/resource_monitor_service.proto) and [`mimux monitor`](../cli-api.md#resource-monitors) expose them on this machine only.

[The reader](../../crates/mimux-infra/src/resource_monitors.rs) scans every process's `/proc/<pid>/stat` with the system's load and memory, and, under the tmux lifecycle, [one tmux client run](../../crates/mimux-infra/src/tmux/resource_layout.rs) that lists the server's panes and clients.
Other lifecycles and hermetic servers record no tmux figures, and servers on other platforms report monitors as unavailable.
When that tmux run fails or times out, the sample keeps its system and process figures and marks its tmux server and session figures missing, which reports and snapshots note.
[Sampling](../../crates/mimux-models/src/resource_monitors/sample.rs) gives each process to its nearest owning ancestor: a pane's process for that pane's session, mimux-server, or a mimux-gui process.
A group's CPU share sums what each process it holds now used since the previous sample, with the children it reaped meanwhile less what they had used by then, so builds of short-lived processes count and a pane that moves to another session brings only its time since; a process's share counts its own time, and resident memory sums count shared pages once per process.
The same module bounds the sessions and top processes one sample keeps.

[The server runtime](../../crates/mimux-server/src/resource_monitors.rs) runs one sampling task per running recording on the recording's interval grid, timed by the monotonic clock so a step of the system clock neither stretches nor shortens it, serializes starts, and stops the tasks as soon as serving ends without ending their recordings, refusing starts from then on.
[The store](../../crates/mimux-infra/src/resource_monitors/recording_files.rs) holds [an advisory lock](../../crates/mimux-infra/src/resource_monitors/directory_lock.rs) on the monitors directory for the server's life, so a second server sharing the state directory keeps no recordings and reports monitors as unavailable, naming the holder's process.
When the server starts, [the resume operation](../../crates/mimux-application/src/resource_monitors/resume_resource_monitors.rs) resumes a recording without an ending while its deadline is ahead, leaving a gap the report notes, and otherwise ends it as interrupted at its last sample.
[The schedule model](../../crates/mimux-models/src/resource_monitors.rs) owns duration, interval, interval-count, running, and retention limits; [the start operation](../../crates/mimux-application/src/resource_monitors/start_resource_monitor.rs) enforces the running limit and deletes the oldest ended recordings beyond those kept, along with every recording the store cannot read.

[Recording files](../../crates/mimux-infra/src/resource_monitors/recording_files.rs) keep one `<id>.jsonl` per recording in the `monitors` directory beside the server log, as [path resolution](../../crates/mimux-server/src/paths.rs) places it: a `monitor` line with the plan, a `sample` line per sample, and an `ended` line.
The store reads each recording's summary from its file once and keeps it in memory through its own writes, so getting, listing, and `mimux monitor wait` read no files; reports read the recording's file.
A sample line that a crash cut short costs only itself, while a recording whose `monitor` line it cut short is unreadable and waits for the next start to delete it; reading a recording restores the sample bounds.
A recording stops taking samples short of the file size bound and ends as interrupted.
[Reports](../../crates/mimux-models/src/resource_monitors/report.rs) are a pure function of the samples and own the observation thresholds; the server renders their compact text, which `mimux monitor report` prints for agents, and [snapshots](../../crates/mimux-models/src/resource_monitors/snapshot.rs) render one instant the same way.

## Database lifecycle

[The migration catalog](../../crates/mimux-migrator/migrations) owns the gapless version sequence and schema changes.
[Infrastructure instructions](../../crates/mimux-infra/AGENTS.md) own schema refresh and online query-check commands.

SQLx checks queries online against the disposable database prepared by [database setup](../../xtask/src/verbs/database.rs).

Infrastructure applies the embedded catalog while constructing the runtime pool, before binding listeners or reading application state.
A database lock serializes startup; each SQLx migration is transactional, and ledger validation rejects dirty, unknown, or changed entries.
The installed server migrates its database on startup; there is no separate installed migrator.

## Application database stores

The process shares one [SqliteAppDb](../../crates/mimux-infra/src/app_db.rs) per database.
[AppDb](../../crates/mimux-application/src/ports/app_db.rs) composes feature capabilities and explicit write transactions; [project store contracts](../../crates/mimux-application/src/projects/project_store.rs) define the project projections and persistence operations.
[ProjectCache](../../crates/mimux-infra/src/projects/project_cache.rs) shares an immutable, sorted committed snapshot for `get` and `list`.
Mutation preconditions use the supplied write transaction so they see earlier writes in that transaction.
All runtime project changes, including foreign-key effects from layout deletion, go through the shared stores.
Direct database edits and multiple server processes are outside the cache contract.

[The cache reference](../project-catalog-cache.md) describes invalidation, generation checks, cancellation-safe commit completion, coalesced refetches, and bounded cache loads.

[Agent threads](../../crates/mimux-application/src/agents/agent_thread_store.rs) are written behind the agent registry by [one writer](../../crates/mimux-server/src/agents/persistence.rs) per process, one transaction per drained batch; it publishes each commit's last sync revision for replication watchers and stores what is left before the database worker stops.
A save leaves a thread as the store holds it when another host's claim of its row outranks the registry's, and the registry yields the thread.
Replication watchers read a host's own rows by sync revision up to the last revision a commit published, so the thread and review reads of a page see every row in that range whatever commits meanwhile; reviews take revisions from the same series in their own transactions.
A merge writes only the rows it takes that differ from those held, with each thread's settling instant, and stores the peer's cursor; the agent thread view rereads after commits and merges rather than per stream frame, its closed-history pages read the settling index after a cursor, and whether a host holds closed threads older than the history lists reads that host's settling index once past it.

The process root drains requests before stopping and joining the database worker.
Abort-on-drop handles interrupted startup or owners without orderly shutdown.

## Verification

[Verification](verification.md) owns test boundaries and disposable runtime checks.
[Terminal](terminal.md#stream-and-resume-contracts) owns terminal backpressure and recovery behavior.
