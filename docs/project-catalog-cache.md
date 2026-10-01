# Project catalog cache

The browser and server retain the full project catalog, including paused projects. Consumers apply their existing active-project projections. Catalog entries remain in ascending project-ID order.

`AppShell` provides one `ProjectCatalogResource`. Files markers, terminal views, profile editors, and project settings reuse its `LocalResource` handle. Successful create, update, delete, pause, resume, and appearance mutations refetch that resource and invalidate project detail queries. Ambiguous mutation failures retain the existing reconciliation policy. Retry starts a fresh catalog request, including after a failed initial load.

The resource lasts until the app shell is disposed. Directory navigation and the passage of time do not reload it. Another browser's mutations become visible after reloading the page; there is no cross-browser catalog subscription.

`AppState` shares one `SqliteAppDb` across project operations and affected consumers. Its feature-owned `ProjectCache` retains one immutable catalog snapshot and no error values. Ordinary store `get` and `list` calls reuse that snapshot without acquiring a database connection. Mutation workflows read exact preconditions, such as project status, through their supplied write transaction and observe earlier writes in that transaction.

Interactors explicitly begin and commit transactions and pass their handles into feature store methods. Store methods own SQL and decoding but never start or commit transactions. Project mutations and terminal-layout deletion invalidate the catalog before their SQL is submitted and mark the transaction for refresh. Unrelated writes leave the cache intact. Invalidation advances the cache generation; publication rejects fetches overtaken by newer writes.

Once the catalog has been loaded, database completion signals a coalescing background refresh. Mutation completion never waits for that refetch. A cache miss waits for pending writes and shares a bounded load with other readers. The adapter retains ownership of an accepted commit even if its caller is cancelled, so readers cannot publish an old snapshot while SQLite is still completing that commit. Failed loads remain retryable; rollbacks never publish uncommitted values.

The process root stops and joins the background worker during shutdown. Memory remains proportional to the project count. Direct SQLite edits require a server restart; multiple concurrent server processes are outside the cache contract.

## Measurement

`just bench-projects --update` records a local baseline. `just bench-projects` compares against it and checks the cache request counts. Both build release artifacts. Reports and statement logs live under `.artifacts/benchmarks/project-catalog`; normal mode rejects a missing or incompatible baseline and enforces the resource budgets. Updating replaces any existing baseline atomically after a successful measurement.

Each comparison contains three isolated launches by default, adjustable with `--launches`, with 32 projects, a Chromium phone viewport, 24 Files directory moves, a 31-second pause between the two navigation batches, and 12 direct ListProjects calls. The pause crosses the previous query cache's 30-second stale time. Fixtures are created before measurement.

The benchmark server calls the production process root with SQLx JSON logging enabled. The report counts full catalog SELECT statements from those logs, observes completed browser requests through Playwright's Rust bindings, records request timings, and checks catalog identities and order through the generated client. It also samples RSS across the harness, browser, server, and child processes, and records the server process tree's memory high-water mark. Browser interaction assertions establish that each intended directory loaded; they are outside RPC timing intervals.

Acceptance requires one browser catalog request and one catalog SELECT per launch, followed by zero catalog SELECTs for the repeated requests. Compared with a compatible baseline, the median across launches of peak process-tree RSS may increase by at most 32 MiB, and the median of each launch's repeated-request p95 latency by at most 1 ms. Timing and memory measurements come from a shared desktop runner; request and SELECT counts are the primary performance evidence.

## Verification

The gRPC catalog test reads before and after every project mutation, including appearance changes. Persistence tests cover empty and populated cache hits while the project table is unavailable, retry after a failed load, and reads after explicit or dropped rollbacks. Adapter tests cover nonblocking background refresh, ordinary get/list cache hits with an exhausted pool, unrelated writes retaining the snapshot, cancellation while SQLite is inside its commit hook, rejected commits, write transactions observing their own project-status changes, and foreign-key changes from layout deletion. The browser project-management journey covers visible mutation reconciliation across settings and profile views; the benchmark covers Files resource reuse across directory navigation.

Run `just fmt`, `just check`, `just test`, and `just test-e2e` for the binding gates. Run the project-management journey in Chromium as focused coverage alongside the default WebKit journey matrix and Chromium PWA gate.
