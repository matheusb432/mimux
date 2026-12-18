# Server boundaries

The server composes processes, translates protocols, embeds HTTP assets, and owns connection lifecycles and byte/event pumps.
Endpoints decode requests, delegate feature decisions to application operations, and map results.
If a workflow spans several operations, coordinate them in `mimux-application`.

- Publish [committed changes](src/state.rs) after successful mutations that live views follow; watchers, attention pushes, and client caches depend on them.
- Give bridges a cancellation owner, join spawned work during ordinary shutdown, and bound queues, admission, waits, and shutdown.
- Use abort-on-drop for interrupted ownership; keep blocking reads, process shutdown, and thread joins off asynchronous workers.
- Install this process's `tracing` subscriber in the process root and emit structured events with named fields.
- To launch a hermetic server, set [`MIMUX_CONFIG`](src/config_file.rs) to a file that defines [`name` under `[remote]`](src/remote_hosts.rs).
- Keep checkout paths out of this library so the compiler cache can reuse it across checkouts.
  [`EmbeddedClient`](src/http/assets.rs) explains how `env!("CARGO_MANIFEST_DIR")` and the debug build of an embedding derive can introduce those paths.
  Use [`embedded_client!`](src/lib.rs) in each server binary to select its checkout's client build.

Use disposable application state and external-command fixtures for server tests; [Verification](../../docs/agents/verification.md) describes runtime isolation.
[Backend](../../docs/agents/backend.md) maps database, diagnostics, and usage owners; [Apps](../../docs/agents/apps.md) describes grants and socket proxy security.
