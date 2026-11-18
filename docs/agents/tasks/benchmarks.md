# Benchmarks

## Dependency traversal

For dependency traversal changes, capture a fresh baseline with `just bench dag-traversal --update`, then compare with `just bench dag-traversal`.
The Criterion cases call dependency gathering and DAG construction through the application with temporary task files and a real SQLite project registry.
Fixture setup, correctness assertions, allocation observations, RPC, and rendering stay outside the timed operation; repeated reads normally use the OS filesystem cache.
Cases cover fresh and watched adapters, chains, shared blockers, multiple projects, sparse reachability, large bodies, and all DAG directions.
Compare timings and application-thread allocation traffic, and investigate regressions against both adapters.
The infrastructure contracts count real directory scans, verify list/DAG cache reuse, and check immediate mutation reads alongside watched DAG refresh.

## Task creation

For task creation changes, use `just bench task-creation --update` for a baseline and `just bench task-creation` for comparison.
The cases time the complete application operation with 0, 100, and 1000 existing task files, warm filesystem reads, a primed project store, and built-in task-body presets without a settings-file read.
Fixture schema 2 uses the server migration and runtime pool setup, including WAL.
Compare compatible fixture schemas.
Fixture setup, request construction, correctness assertions, and removal of each created file stay outside the timed operation.
The disposable fixture resets its allocation counter outside timing every 1000 iterations to avoid exhausting the four-digit ID range.
A separate creation contract closes and reopens the database and adapters and verifies that allocation reads no task files after seeding.
The separate allocation observation includes request construction and cleanup and measures only the calling thread.
These measurements exclude RPC transport and server worker scheduling.

## Project registry mutations

For project-registry mutation changes, use `just bench project-store --update` for a baseline and `just bench project-store` for comparison.
The cases time add, pause, resume, and rename through the production `SqliteProjectStore` against file-backed WAL storage.
Fixture resets, request construction, and correctness assertions remain outside the timed operation; returned projects include an existing source record and begin with a cold result cache.

For replication-store changes, the same target includes `project-store/replica/{read,merge}/small-4-projects-128-tasks` and `project-store/replica/{read,merge}/large-64-projects-8192-tasks`.
These cases call the production SQLite adapter against file-backed WAL storage with nested groups, members, fold choices, task counters, and already-versioned entries.
Reads and merges see unchanged state after the peer's first sync, and each operation starts with the project cache primed.
Fixture setup, cache priming, full-state equality, no-op merge, and clock checks stay outside timing.

The `project-store/task-record-grouping` cases time complete single-task record reads with a tiny task file, 16 or 256 group definitions, and 0, 128, or 8192 retained memberships and fold choices.
The fixture uses WAL, a primed project cache and watched discovery, and warm filesystem reads.
Fixture setup and full record/inspection equality checks remain outside timing.
These cases retain every group definition so the application still validates the complete tree, while single-task reads select only that task's membership and fold choice.
They exclude RPC transport and do not measure allocation traffic or SQLite row visits.

## Startup task-file imports

For startup history reads, capture a baseline with `just bench obsidian-store-io obsidian-store-io/startup-import/2048-history --update`, then repeat without `--update`.
The cases import synthetic files through the production Obsidian observer and SQLite change log, using WAL and warm filesystem reads.
Shapes cover empty directories, 200 to 4096 tasks, missing or matching history, four retained versions, and first, second, or last-task edits.
Fixture setup, output checks, lookup counts, and append cleanup remain outside timing.

Startup reads prefetch at most 128 candidate histories per query and stop prefetching after the first append, because an append can prune history needed by later decisions.
Compare the early-edit controls as well as unchanged imports; full preloading adds avoidable work when an early edit invalidates it.
These timings exclude RPC and server startup, and do not measure heap usage.

## Watched task metadata

For directory-specific index invalidation, capture a baseline with `just bench obsidian-store-io obsidian-store-io/watched-summaries/one-edited-64-projects-2048-tasks --update`, then repeat without `--update`.
The case lists summaries through the watched Obsidian adapter across 64 projects with separate directory parents and 32 tasks each, after changing one task's title.
The edit, 100 ms event-settling wait, and checks of every ID and the changed title stay outside timing.
Flat sampling keeps the real-event waits bounded.
The measured operation includes all summary reads and their returned values; it excludes RPC transport and the server's separate task-file worker.

## MCP task reads

For MCP task-read changes, capture `just bench-mcp --update` before editing and compare with `just bench-mcp`.
The release harness reuses the isolated stdio fixture with synthetic 2 KiB and 128 KiB tasks.
It warms the server and child, then times complete `tools/call` requests through raw stdout capture.
Fixture creation, request construction, response parsing, and semantic checks stay outside timing.
Both body selections retain 100 raw latency and MCP JSON-byte samples by default; `--samples` changes the bounded sample count and baseline compatibility.

`--binaries DIR` selects a frozen matching `pwf`, `pwf-server`, and `pwf-mcp` set.
Executable SHA-256 hashes, schema, configuration, baseline, and current samples live under ignored `.artifacts/benchmarks/mcp-inspection/`.
The report separately calculates legacy and inspection task response protobuf sizes from production message shapes, excluding HTTP/2 framing and setup responses.
It verifies metadata, paths, and body inclusion independently of timing.
The 3 MiB case belongs to correctness coverage because the legacy read exceeds its transport limit.
Run timing with builds and tests idle, and compare repeated pairs before claiming a latency improvement.

## TUI resources on Linux

For TUI resource changes on Linux, capture `just bench-tui --update` before editing, then compare with `just bench-tui`.
Five release-process samples per collection cover startup, three seconds idle, 240 navigation keys, and 32 ASCII/Unicode content searches in a 140×40 PTY.
Collections include 200, 2000, and 4000 tasks with 2–4 KiB bodies, plus 24 tasks with 128 KiB bodies to exercise searches and previews deep into saved content.
The harness checks rendered match counts and normal exit.
Schema 4 selects at most 50 tasks per collection and searches that loaded set.
Compare baselines with the same selection policy.
CPU comes from process-wide `/proc` user/system ticks; loaded, final, and peak RSS come from `/proc` memory counters.
Fixture creation, server startup, priming, screen parsing, and reporting remain outside the measured frontend.
The PTY uses `close-range` to avoid charging descriptor cleanup to the TUI.
The baseline saves its server executable; `--server "$PWD/.artifacts/benchmarks/tui/pwf-server"` keeps that backend for frontend-only changes.
The default measures the current release pair and reports backend changes.
`--binary` and `--server` select saved release executables for repeated comparisons.
`--case large` (or `small`, `medium`, `long-bodies`) measures one collection and keeps its baseline in a separate case subdirectory for focused repeated comparisons.
Versioned raw samples and compatible configuration live under ignored `.artifacts/benchmarks/tui/`; an update replaces the baseline after successful measurement and screen checks.
These results measure the frontend process, not resident-server CPU.

The opt-in `--case long-paragraph` uses two 1.5 MiB soft-broken paragraphs, keeping the preview page below the existing 4 MiB RPC limit.
It waits for 48 real record switches and runs 32 content searches, checking visible body prefixes and match counts outside timing.
Raw switch latencies accompany the CPU and RSS samples.
This case uses fixture schema 2 and separate `tui/long-paragraph/` artifacts.

## Server and CLI resources on Linux

For server and CLI resources on Linux, capture `just bench-resources --update` before editing, then compare with `just bench-resources`.
Seven samples cover 200, 1024, and 2000 tasks with 512-byte, 2 KiB, and 3 KiB bodies.
The release server uses production migrations, watched discovery, IPC, and INFO logging to isolated stderr and JSONL files.
Warm summary measurements retrieve every page through one or four concurrent readers using ID and title ordering.
Detailed measurements retrieve the first page through four concurrent readers, including discovery and full-list materialization.
Concurrent detailed listings do not follow tokens because large snapshots can evict one another within the 16 MiB budget.
CLI cases capture the default capped summary and complete summary, Markdown, JSON, and rich output, including process startup, connection, settings reads, pagination, rendering, and output I/O.
List schema 4 holds claims on the two newest tasks, so baseline and candidate output remain identical while exercising running-task precedence.
`--capped` measures only the default ten-task CLI listing and keeps a separate baseline under `server-cli/capped/`, avoiding allocation history from the complete detailed-list workloads.
GNU time's wrapper cost is included in CLI latency; its maximum RSS measures the CLI child.
Server RSS and peak RSS come from `/proc` after each RPC sample and after the CLI cases.
Server peaks accumulate within each workload's fresh process; the final server observation is one sample per run.
Fixture creation, warmup, semantic checks, and report rendering remain outside timing.
The harness checks task counts and order, verbatim Markdown, bodies, successful exit, and empty CLI stderr.
Versioned configuration, executable hashes, and raw samples live under ignored `.artifacts/benchmarks/server-cli/`.
Normal comparison rejects missing or incompatible baselines before measurement.
Update mode atomically replaces the baseline after successful validation and saves `pwf-baseline` and `pwf-server-baseline`; `--binary` and `--server` select saved executables for component isolation and repeated baseline/candidate pairs.
Use three independent pairs when assessing latency variance or a memory/latency tradeoff.

For capped detailed listings, use `just bench-resources --detailed-capped --update` and then `just bench-resources --detailed-capped`.
This mode measures the default ten-task detailed RPC and Markdown CLI listing over 2000 tasks with 3 KiB bodies, using a fresh server primed only with summaries.
It validates selected IDs, bodies, source bytes, and the cap before reporting RPC latency, server RSS, and CLI latency and peak RSS.
Its baseline and saved executables live separately under `.artifacts/benchmarks/server-cli/detailed-capped/`; `--binary` and `--server` support repeated pairs with frozen executables.

For index capacity, use `just bench-resources --many-projects --update` and then `just bench-resources --many-projects`.
This mode warms complete summary listings across 64 synthetic projects with 32 tasks each and distinct task-directory parents, then reports latency and resident-server RSS.
Its artifacts live under `.artifacts/benchmarks/server-cli/many-projects/` and support the same saved-executable options.
The Criterion case `just bench list-tasks-rpc list-tasks-rpc/all-pages-64-projects-2048-tasks` measures the corresponding registry shape; capture its baseline with `--update` before the production change.
Use `obsidian-frontmatter-read/typed/frontmatter-only/large` as an unchanged I/O latency control on a busy host, and compare the eight-project `list-tasks-rpc/single-rpc-256-tasks` case as a smaller registry control.

For live-claim RPC changes, capture `just bench list-tasks-rpc list-tasks-rpc/claimed-search-256-tasks-8-claims --update`, then compare without `--update`.
Use the companion `list-tasks-rpc/claimed-list-256-tasks-8-claims` case for listing.
Both retain eight live claim streams over 256 tasks; title-only search bypasses semantic ranking.
Fixture setup and output/claim checks stay outside timing.

For `pwf task query`, use `just bench-resources --queries --update` before editing and `just bench-resources --queries` for comparison.
This mode measures complete CLI queries over the same collection sizes with synthetic titles and varied Markdown bodies.
Cases cover exact matches, one typo, no match, multiple words, accent normalization, title/body filters, and JSON, verbatim Markdown, and rich output.
Each case warms up once and verifies the five expected results and their ordering outside timing; JSON and Markdown also verify body content.
The fixture disables Claude ranking, so results measure local search and exclude model latency.
Query schema 3 records CLI user plus system CPU time from GNU time; each component has 10 ms reporting precision, so small CPU samples can round to zero.
CPU time excludes the resident server and helps distinguish frontend work from scheduling delays on a busy host.
Schema 3 includes one first-query sample per collection and repeated queries immediately after rewriting a selected task's body; body assertions use the edited source.
First-query samples start after listing has primed filesystem discovery and may benefit from the server's background search preparation.
Server CPU samples read process-wide user/system ticks around each CLI invocation, including background worker activity; aggregate them across samples because tick precision is coarse.
Query baselines, saved executables, and raw samples live separately under `.artifacts/benchmarks/task-query/`.
Use `--binary` and `--server` with saved executables for repeated pairs.
Query memory measurements cover the CLI process; the resident server's final sample retains the same cumulative-peak limitation as listing benchmarks.

Use `--case large --samples 200` for repeated median and p99 query comparisons over 2000 tasks.
The case-specific baseline lives under `.artifacts/benchmarks/task-query/large/`; sample count and workload selection are part of baseline compatibility.
Percentiles use the nearest-rank sample; seven default samples are a smoke measurement, not tail-latency evidence.
Freeze both CLI and server for backend comparisons and run timing without concurrent repository builds or tests.

