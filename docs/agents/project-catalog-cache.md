# Project catalog cache

The browser and server cache the full catalog in ascending project-ID order, including paused projects. Views that show active projects filter the catalog themselves.

## Browser

`AppShell` provides one `ProjectCatalogResource` for Files markers, terminal views, profile editors and project settings. They share its `LocalResource` until the shell closes, so navigating between folders reuses the catalog.

Creating, editing, deleting, pausing or resuming a project refreshes the catalog and invalidates project details. Appearance changes do the same.
[Catalog changes](../../crates/mimux-browser/src/app/catalog_changes.rs) invalidate affected catalogs when another client makes a change, including while the page was away. The browser polls if the stream is unavailable.
[Project queries](../../crates/mimux-browser/src/views/projects/api/query.rs) determine when data is stale and how to reconcile a write whose outcome is uncertain. Retry sends a fresh request even if the first load failed.

## Server

`AppState` shares one `SqliteAppDb` across project operations and their callers. Its `ProjectCache` stores one immutable snapshot. Ordinary `get` and `list` calls can read it without a database connection.
Writes check preconditions such as project status inside the transaction, where they can see earlier writes in that transaction.

The application starts and commits transactions. It passes the transaction handle to the store, which runs SQL and decodes rows.
Project changes and terminal-layout deletions invalidate the snapshot before submitting SQL and mark the transaction for refresh. Unrelated writes leave the snapshot intact.
Each invalidation advances a generation counter. A fetch that started before a newer invalidation cannot publish its result.

Once the catalog has loaded, committing a transaction marked for refresh schedules a background reload. Multiple requests can share one refresh, and writers return without waiting for it.
On a cache miss, readers wait for pending writes and share a single load with a time limit. They can retry a failed load.
Once the adapter accepts a commit, it finishes the commit even if the caller cancels. That prevents readers from publishing a stale snapshot while SQLite commits. Rolled-back changes stay out of the cache.

The server stops and joins the refresh worker at shutdown. Memory use grows with the number of projects.
Run one server per database and restart it after editing SQLite directly.

## Measurement

`just bench-projects --update` records a local baseline. `just bench-projects` compares against it and checks the cache request counts. Both build release artifacts. Reports and statement logs live under `.artifacts/benchmarks/project-catalog`; normal mode rejects a missing or incompatible baseline and enforces the resource budgets. Updating replaces any existing baseline atomically after a successful measurement.

[The benchmark runner](../../benchmarks/browser/src/bin/project_catalog_report.rs) defines the workload, expected request counts, resource limits and report format.
It navigates Files in Chromium at phone size, then repeats direct catalog RPCs while SQLx logs database reads.
Compare request and SELECT counts first. Latency and process memory (RSS) vary more on a shared desktop.
Fixtures and browser assertions run outside RPC timing intervals.

## Verification

- The gRPC test reads the catalog before and after each project change, including appearance changes.
- Persistence tests read empty and populated snapshots while the project table is unavailable, retry failed loads and check reads after explicit and implicit rollbacks.
- Adapter tests cover background refresh without blocking writers, cached reads with an exhausted pool, unrelated writes, cancellation during SQLite's commit hook, rejected commits, reads of earlier status changes in the same transaction and foreign-key changes after layout deletion.
- The benchmark checks that Files reuses the catalog as you navigate between folders.

Run the [repository checks](../../AGENTS.md#verification). In an isolated client started with `just up`, check that changes appear in both settings and profile views.
