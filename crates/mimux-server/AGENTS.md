# Server boundaries

The server composes processes, translates protocols, embeds HTTP assets, and owns connection lifecycles and byte/event pumps.
Endpoints decode requests, delegate feature decisions to application operations, and map results.
Compose multi-operation business workflows in application.

- Publish [committed changes](src/state.rs) after successful mutations that live views follow; watchers, attention pushes, and client caches depend on them.
- Give bridges a cancellation owner, join spawned work during ordinary shutdown, and bound queues, admission, waits, and shutdown.
- Use abort-on-drop for interrupted ownership; keep blocking reads, process shutdown, and thread joins off asynchronous workers.
- Install this process's `tracing` subscriber in the process root and emit structured events with named fields.
- Supply `[remote] name` in an explicit `MIMUX_CONFIG` when launching a hermetic server: [the server's configuration file](src/config_file.rs) requires the explicit file, and [host configuration](src/remote_hosts.rs) the name.
- Keep checkout paths out of this library, whether from `env!("CARGO_MANIFEST_DIR")` or the debug build of an embedding derive: [`EmbeddedClient`](src/http/assets.rs) describes how each breaks the library's sharing through a compiler cache.
  Each server binary names its checkout's client build with [`embedded_client!`](src/lib.rs) instead.

Use disposable application state and external-command fixtures for server tests; [Verification](../../docs/agents/verification.md) describes runtime isolation.
[Backend](../../docs/agents/backend.md) maps database, diagnostics, and usage owners; [Apps](../../docs/agents/apps.md) describes grants and socket proxy security.
