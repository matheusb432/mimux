# Project catalog cache

The browser and server retain the full project catalog, including paused projects. Consumers apply their existing active-project projections. Catalog entries remain in ascending project-ID order.

`AppShell` provides one `ProjectCatalogResource`. Files markers, terminal views, profile editors, and project settings reuse its `LocalResource` handle. Successful create, update, delete, pause, resume, and appearance mutations refetch that resource and invalidate project detail queries. Ambiguous mutation failures retain the existing reconciliation policy. Retry starts a fresh catalog request, including after a failed initial load.

The resource lasts until the app shell is disposed; directory navigation reuses it.
[Catalog changes](../crates/mimux-browser/src/app/catalog_changes.rs) invalidate affected catalogs after changes from any client, including across a page return, and poll while their stream is unavailable.
[The query owner](../crates/mimux-browser/src/views/projects/api/query.rs) owns staleness and reconciliation.

`AppState` shares one `SqliteAppDb` across project operations and affected consumers. Its feature-owned `ProjectCache` retains one immutable catalog snapshot and no error values. Ordinary store `get` and `list` calls reuse that snapshot without acquiring a database connection. Mutation workflows read exact preconditions, such as project status, through their supplied write transaction and observe earlier writes in that transaction.

Interactors explicitly begin and commit transactions and pass their handles into feature store methods. Store methods own SQL and decoding but never start or commit transactions. Project mutations and terminal-layout deletion invalidate the catalog before their SQL is submitted and mark the transaction for refresh. Unrelated writes leave the cache intact. Invalidation advances the cache generation; publication rejects fetches overtaken by newer writes.

Once the catalog has been loaded, database completion signals a coalescing background refresh. Mutation completion never waits for that refetch. A cache miss waits for pending writes and shares a bounded load with other readers. The adapter retains ownership of an accepted commit even if its caller is cancelled, so readers cannot publish an old snapshot while SQLite is still completing that commit. Failed loads remain retryable; rollbacks never publish uncommitted values.

The process root stops and joins the background worker during shutdown. Memory remains proportional to the project count. Direct SQLite edits require a server restart; multiple concurrent server processes are outside the cache contract.

## Measurement

`just bench-projects --update` records a local baseline. `just bench-projects` compares against it and checks the cache request counts. Both build release artifacts. Reports and statement logs live under `.artifacts/benchmarks/project-catalog`; normal mode rejects a missing or incompatible baseline and enforces the resource budgets. Updating replaces any existing baseline atomically after a successful measurement.

[The benchmark runner](../benchmarks/browser/src/bin/project_catalog_report.rs) owns workload identity, request-count assertions, resource budgets, and report schema.
It navigates Files in a Chromium phone viewport, then repeats direct catalog RPCs while SQLx statement logs reveal database reads.
Request and SELECT counts are the primary evidence; latency and process-tree RSS measurements on a shared desktop runner are noisier.
Fixtures and browser assertions run outside RPC timing intervals.

## Verification

The gRPC catalog test reads before and after every project mutation, including appearance changes. Persistence tests cover empty and populated cache hits while the project table is unavailable, retry after a failed load, and reads after explicit or dropped rollbacks. Adapter tests cover nonblocking background refresh, ordinary get/list cache hits with an exhausted pool, unrelated writes retaining the snapshot, cancellation while SQLite is inside its commit hook, rejected commits, write transactions observing their own project-status changes, and foreign-key changes from layout deletion. The benchmark measures Files resource reuse across directory navigation.

Follow the [repository gates](../AGENTS.md#verification). Inspect visible mutation reconciliation across settings and profile views through an isolated client from `just up`.
