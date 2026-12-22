# Mimux

Before starting work, look for `AGENTS.local.md` in the main checkout (the first path in `git worktree list`) and read it if present. This applies in linked worktrees too.
Keep personal instructions in that ignored file.

Mimux is a terminal-based agentic development environment (ADE) with a Rust server, a CLI and a Leptos client that renders in the browser. The server also hosts gtl's Git module and pwf's tasks module.

Use Cargo for Rust dependencies and `just` as the repository command interface.

## Verification

In a fresh checkout or worktree, run `just setup` first. It creates the development database the SQL macros use at compile time and builds the web client the server embeds. The checks require both.

Run these commands before finishing a change, even if you ran focused Cargo checks earlier.

```sh
just fmt
just check
just test
```

Use `just --list` and `just --list <module>` to find recipes.
Run one check or build at a time per checkout. After a timeout, stop any surviving job before starting another.
Cargo copies binaries into `target/debug` even when it has nothing to rebuild. Replacing a binary while a test runs it can cause "Text file busy".
Stop your own process or job by ID. Broad matches such as `pkill -f` can interrupt checks in other worktrees.

Test pure decisions beside the code that makes them. Test persistence, protocols and process behavior at the relevant integration boundary. Keep fixtures as small as the test allows.
Each crate builds its `tests/` files as one `integration` target. Declare new files as modules in `tests/main.rs` and run one with `just test -p <crate> --test integration <file>::`.
Run desktop and GUI checks on a private headless display, as their recipes do. Follow the [isolation rules](docs/agents/verification.md#native-platforms).

## Crates

The CLI, MCP server, native terminal (`mimux-gui`), browser client and desktop pet generally talk to the server through the shared gRPC client in `mimux-client`.
The [crate instructions](crates/AGENTS.md) explain how to divide work among `mimux-models`, `mimux-wire`, `mimux-application` and `mimux-infra`.

- `mimux-replica-models`, `mimux-replica-application` and `mimux-replica-infra` replicate records between computers. Each module uses the corresponding replica layer.
- The [Git module](docs/agents/git/README.md) (`gtl-*`) provides a CLI, a terminal UI and the Git service in `mimux-server`.
- The [tasks module](docs/agents/tasks/README.md) (`pwf-*`) provides a CLI, a terminal UI, Neovim and MCP child processes, and the task service in `mimux-server`.

`just check` runs the [architecture check](xtask/src/verbs/check_structure.rs). See `PACKAGE_ROLES`, `module_of` and `allowed` for crate roles, module membership and permitted dependencies.

## Deployment

`just update` can restart running applications, install on remote hosts and [update connected phones](docs/agents/android.md#updating-the-phone).
Run it with the owner's authorization. The verification gates do not require deployment.

## Task guides

Read the instructions in the crate you're changing and the guide for the behavior you plan to change.

- [Files](docs/agents/files.md): browsing, search, previews, and uploads.
- [Apps](docs/agents/apps.md): configured local apps, their sockets, and how mimux fronts them.
- [Terminal](docs/agents/terminal.md): sessions, streams, tabs, panes, activity, quick-read, agents, and browser terminal controls, indexed by area.
- [GUI](docs/gui.md) covers the native terminal by feature, and [native terminal work](docs/agents/gui.md) its source owners and implementation contracts. See [GUI checks](docs/agents/gui-checks.md) for integration tests, scenes and the renderer oracle.
- [Architecture](docs/agents/architecture.md): which crate and module owns each responsibility, and the native terminal's boundaries.
- [CLI](docs/agents/cli.md): installed commands, service lifecycle, health, and private access.
- [MCP](docs/agents/mcp.md): the `mimux mcp` server coding agents use, its tools, output, and registration.
- [Backend](docs/agents/backend.md): database lifecycle, stores, diagnostics, resource monitors, and adapters.
- [Git](docs/agents/git/README.md): gtl's CLI and terminal UI, the git module mimux-server hosts, its database, and diff rendering.
- [Tasks](docs/agents/tasks/README.md): pwf's CLI, terminal UI, Neovim plugin and MCP server, the tasks module mimux-server hosts, its database, and its replication.
- [Client](docs/agents/client.md): workspace navigation and shared UI contracts.
- [Connections](docs/agents/connections.md): pairing credentials, WebTransport, moving between computers, SSH hosts, and waking them.
- [Desktop pet](docs/agents/pet.md): Mimo's recipes, server link, and directories.
- [Android](docs/agents/android.md): the Android app's crate, its screens and languages, its Gradle packaging and release key, and the `just android` recipes.
- [GNOME Shell](docs/agents/gnome-shell.md): Mimux Shell, the extension that docks the quake, its contract with mimux-gui, and its checks.
- [Installation checks](docs/agents/installation-checks.md): release rehearsal and the smoke tests for each platform.
- [Verification](docs/agents/verification.md): test targets, hermetic server and browser checks, native platform isolation, and benchmarks.
- [Vendored forks](docs/agents/vendored-forks.md): the patched upstream crates under `vendor/`, their bases, and their patches.

## Maintaining agent docs

`README.pt-BR.md` translates `README.md`. Update both in the same change.
Update the owning instruction or guide when a change alters its contract, source path, or verification procedure.
Keep each rule in one place and link to it elsewhere.
Link to source for flags, schemas, defaults, limits, and dependency policy instead of copying their values.
Describe current constraints and leave implementation history in Git.
