# Project catalog cache

The browser and server retain the full project catalog, including disabled projects. Consumers apply their existing enabled-project projections. Catalog entries remain in ascending project-ID order.

`AppShell` provides one `ProjectCatalogResource`. Files markers, terminal views, profile editors, and project settings reuse its `LocalResource` handle. Successful create, update, delete, enable, disable, and appearance mutations refetch that resource and invalidate project detail queries. Ambiguous mutation failures retain the existing reconciliation policy. Retry starts a fresh catalog request, including after a failed initial load.

The resource lasts until the app shell is disposed. Directory navigation and the passage of time do not reload it. Another browser's mutations become visible after reloading the page; there is no cross-browser catalog subscription.

`AppState` owns one `ProjectCatalogCache` shared by every project operation. It retains one immutable catalog snapshot and no error values. Reads and mutations share a mutex, so concurrent cold readers reuse one load and a mutation cannot race with publication of an older snapshot. Each mutation invalidates before writing and holds the guard through completion; a failed mutation can therefore cause an extra catalog load.

Cold loads and mutations use SQLite immediate transactions. A cold reader waits for an interrupted write's SQLite worker to finish its commit or rollback before publishing a snapshot. Hot catalog reads execute no SQL. The cache retains one catalog until invalidation or server shutdown, with memory proportional to the project count. Direct SQLite edits require a server restart.

## Measurement

`just bench-projects --update` records a local baseline. `just bench-projects` compares against it and checks the cache request counts. Both build release artifacts. Reports and statement logs live under `.artifacts/benchmarks/project-catalog`; normal mode rejects a missing or incompatible baseline. Updating replaces the baseline atomically only after successful measurement and applicable resource checks.

Each comparison contains three isolated launches with 32 projects, a Chromium phone viewport, 24 Files directory moves, a 31-second pause between the two navigation batches, and 12 direct ListProjects calls. The pause crosses the previous query cache's 30-second stale time. Fixtures are created before measurement.

The benchmark server calls the production process root with SQLx JSON logging enabled. The report counts full catalog SELECT statements from those logs, observes completed browser requests through Playwright's Rust bindings, records request timings, and checks catalog identities and order through the generated client. It also samples RSS across the harness, browser, server, and child processes, and records the server process tree's memory high-water mark. Browser interaction assertions establish that each intended directory loaded; they are outside RPC timing intervals.

Acceptance requires one browser catalog request and one catalog SELECT per launch, followed by zero catalog SELECTs for the repeated requests. Compared with a compatible baseline, median peak process-tree RSS may increase by at most 32 MiB and repeated-request p95 latency by at most 1 ms. Timing and memory measurements come from a shared desktop runner; request and SELECT counts are the primary performance evidence.

## Verification

The gRPC catalog test reads before and after every project mutation, including appearance changes. Persistence tests cover empty and populated cache hits while the project table is unavailable, retry after a failed load, and a cancelled mutation followed by a reload while SQLite still has a writer. The browser project-management journey covers visible mutation reconciliation across settings and profile views; the benchmark covers Files resource reuse across directory navigation.

Run `just fmt`, `just check`, `just test`, and `just test-e2e` for the binding gates. Run the project-management journey in Chromium as focused coverage alongside the default WebKit journey matrix and Chromium PWA gate.
