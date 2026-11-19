# Tasks module

The tasks module is pwf's server role inside mimux-server: its gRPC services, task-file and snapshot workers, record kinds, and live claims.
`pwf`, its terminal UI, the Neovim plugin's `pwf-nvim` child, and the `pwf-mcp` server reach it on pwf's own socket; mimux's clients reach the same services on mimux-server's authenticated listener, sending pwf's release in `pwf-client-version` as [the shared client's `tasks_request`](../../../crates/mimux-client/src/lib.rs) does, and mimux's task tracker calls it in process.
The browser's [Tasks section](../client.md#git-and-tasks-modules) follows task changes through mimux-server's `StreamOpen.task_changes`, which [the module's in-process watch](../../../crates/pwf-server/src/module.rs) serves.
[Architecture](../architecture.md#crate-owners) places the module's crates; this guide owns their boundaries.

## Crates

[pwf's architecture](architecture.md) owns the feature slices, interactors, wire contracts, and client boundary inside these crates.

| Crate | Responsibility |
| --- | --- |
| `pwf-app` | The installed `pwf`, `pwf-nvim`, and `pwf-mcp` executables |
| `pwf-cli` | CLI parsing, interaction, rendering, session effects, and exit behavior |
| `pwf-tui` | Terminal UI |
| `pwf-nvim` | The Neovim plugin's child process; the plugin's Lua runtime lives in `crates/pwf-nvim/runtime` |
| `pwf-mcp` | The MCP server coding agents start |
| `pwf-land` | Task landing on the frontend's host |
| `pwf-client` | Local RPC clients over pwf's socket |
| `pwf-local-transport` | The private per-user socket or named pipe |
| `pwf-application` | Feature interactors, policies, and capability ports |
| `pwf-models` | Domain values and local validation |
| `pwf-wire` | Operation contracts, protobuf source, and mappings |
| `pwf-search`, `pwf-text-query`, `pwf-marker-sections` | Pure text search and marked sections |
| `pwf-infra` | Persistence, task files, settings, the legacy database import, and the record kinds |
| `pwf-server` | The module handle mimux-server starts: services, workers, release check, and claims |
| `pwf-tests` | Integration tests, the process suites, and the test server they run |

The crates keep pwf's own version, `0.1.0`, which the release check compares with each client's.

## Hosting

[The host](../../../crates/mimux-server/src/tasks_module.rs) binds pwf's socket, `$PWF_RUNTIME_DIR` or `$XDG_RUNTIME_DIR/pwf`, starts [the module](../../../crates/pwf-server/src/module.rs), and serves the socket until shutdown; the application serves on without the module when the socket stays taken.
A hermetic server keeps the socket, pwf's settings, and the legacy database it would import under `pwf` in its data root.
The module's tables live in mimux's database under the tasks catalog, `crates/mimux-migrator/migrations_tasks/`, whose names start with `tasks_`; [Backend](../backend.md#database-lifecycle) owns catalogs and ledgers.
The module's projects are core's: [the host](../../../crates/mimux-server/src/tasks_module.rs) gives it a project catalogue over core's projects and profiles, and the module keeps only its settings for each, as [the architecture](architecture.md#application-interactors) describes.
[The legacy import](../../../crates/pwf-infra/src/database/legacy_import.rs) moves pwf-server's own database, `PWF_DATABASE_PATH` or `pwf/pwf.sqlite3` in the data directory, into those tables on the first start that owns pwf's socket, keeping the versions pwf's replication gave each row, and renames it `pwf.sqlite3.imported`.
pwf's `config.toml` and `session.toml` stay pwf's settings files, and the Markdown task files stay the task authority, synced between boxes by Syncthing.

The module's fleet is this box's machine name and its joined replica peers; it picks the box that resolves Syncthing conflict copies first, and `GetFleet` names the peers whose main `pwf task land` fast-forwards.
[Replication](replication.md) owns the module's record kinds and live claims.
`pwf server status` and `pwf doctor` reach the module through pwf's socket, `pwf doctor` reading the module's own checks through `SettingsService.Diagnose`; `pwf server`'s lifecycle verbs point at `mimux up` and `mimux down`.

Read [tasks](task.md), [groups](group.md), [sessions](session.md), [notes](note.md), [settings](settings.md), [the CLI](cli.md), [the terminal UI](tui.md), [the Neovim plugin](nvim.md), and [the MCP server](mcp.md) for each feature's contract.
User-facing behavior lives in [the pwf guides](../../tasks/).
