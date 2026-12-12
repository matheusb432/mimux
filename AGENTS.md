# Mimux

Mimux is a phone terminal and file viewer with a Rust server, installed CLI, and Leptos CSR client; its server also hosts gtl's git module and pwf's tasks module.

Use Cargo for Rust dependencies and `just` as the repository command interface.

## Verification

Finish changes with:

```sh
just fmt
just check
just test
```

Focused Cargo commands do not replace these gates.
Run `just setup` once in a fresh checkout or worktree: it creates the development database that SQL macros compile against and builds the client the server embeds, and the gates stop until it has.
Use `just --list` and `just --list <module>` to discover recipes in the checkout.
Other checkouts may run the same gates concurrently; stop your run through its own process or job rather than broad command-line matching such as `pkill -f`.
Within one checkout, stop an earlier run, including one a tool timeout left running, before starting another: tests execute the binaries Cargo copies from its build directory into `target/debug`, and any Cargo command that builds binaries copies them again, even with nothing to rebuild, which fails those tests with "Text file busy".

Test pure decisions beside their owner, and persistence, protocol, or process behavior at its owning integration boundary; size fixtures to the behavior under test rather than to production scale.
Each crate builds its `tests/` files as one `integration` target whose `tests/main.rs` declares every file as a module; declare a new file there, and select one with `just test -p <crate> --test integration <file>::`.
Run desktop and GUI checks on a private headless display, as their recipes do; [Verification](docs/agents/verification.md#native-platforms) owns the isolation rules.

## Crates

`mimux-models` holds domain invariants, `mimux-wire` serialization, `mimux-application` use cases and capability ports, and `mimux-infra` external adapters; the server, CLI, MCP server, native terminal (`mimux-gui`), browser client, and desktop pet compose them, mostly through the shared gRPC client in `mimux-client`.
The replica module's `mimux-replica-models`, `-application` and `-infra` replicate every module's records between boxes; modules reach them through their own layers.
The git module's `gtl-*` crates are gtl's CLI, terminal UI, and server role, which mimux-server hosts; [Git](docs/agents/git/README.md) owns their boundaries.
The tasks module's `pwf-*` crates are pwf's CLI, terminal UI, Neovim and MCP children, and server role, which mimux-server hosts; [Tasks](docs/agents/tasks/README.md) owns their boundaries.
[The architecture gate](xtask/src/verbs/check_structure.rs) owns crate roles, modules, and allowed dependency edges, through its `PACKAGE_ROLES`, `module_of` and `allowed` definitions, and runs in `just check`; [crate instructions](crates/AGENTS.md) own the boundary rules.

## Rules

- Never edit the [README](./README.md).
- Run `just update` from the main checkout without asking once a verified change to the CLI, server, mimux-gui, Mimux Shell, gtl, pwf, mimux-pet, or the Android app is committed on `main`.
  It reinstalls them here and on the other box, restarts a running server and Clawd on the new build, and stops a running quake window, which Mimux Shell starts again hidden, and a running Ask window, which the recipe starts again minimized when it ran in GNOME.
  Last, on a box with the Android toolchain, it reinstalls the Android app over adb on the home phone when the app's sources changed since the build there, which writes the phone's computer list from this box's configuration and restarts the app and its wake relay on the phone; [the Android guide](docs/agents/android.md#updating-the-phone) owns which phones it updates.
  This permits Clawd to redraw his windows on the live display, the quake and Ask windows to close, the Ask window to start again minimized there, and the app to restart and its computer list to be rewritten on the phone; terminal sessions reattach, and the Ask window's conversations keep running in their sessions, so run it without waiting for a quiet moment.
  When the other box is asleep, the update can't reach it: leave it asleep and say in your report that it still needs the update.
  A change to mimux-pet alone needs only `just pet update`, which updates this box.
- Write artifacts such as screenshots, logs, reports, and audition mockups with their media and scripts under `.artifacts/<topic>/` in the main checkout, the first path `git worktree list` prints, even from a worktree, so they outlive it.
  Recipes and tools that write their own `.artifacts/` output keep writing it in the checkout that runs them.
- For several pictures, use the contact sheets GUI scene recipes write, or tile one with `just contact-sheet`.
- Keep specifications and implementation plans in their pwf task's files: the plan beside the task and other documents in its docs folder.

### Git guidance

- Land a task developed on another branch with `pwf task land` after squashing its commits into one per major outcome.

## Task guides

Crate-local instructions own implementation rules.
Read the guide for the affected behavior and implementation boundary.

- [Files](docs/agents/files.md): browsing, search, previews, and uploads.
- [Apps](docs/agents/apps.md): configured local apps, their sockets, and how mimux fronts them.
- [Terminal](docs/agents/terminal.md): sessions, streams, tabs, panes, activity, quick-read, agents, and browser terminal controls, indexed by area.
- [GUI](docs/gui.md): what the native terminal, mimux-gui, does, indexed by area; [its checks](docs/agents/gui-checks.md) list its integration tests, scenes, and renderer oracle.
- [Architecture](docs/agents/architecture.md): which crate and module owns each responsibility, and the native terminal's boundaries.
- [CLI](docs/agents/cli.md): installed commands, service lifecycle, health, and private access.
- [MCP](docs/agents/mcp.md): the `mimux mcp` server coding agents use, its tools, output, and registration.
- [Backend](docs/agents/backend.md): database lifecycle, stores, diagnostics, resource monitors, and adapters.
- [Git](docs/agents/git/README.md): gtl's CLI and terminal UI, the git module mimux-server hosts, its database, and diff rendering.
- [Tasks](docs/agents/tasks/README.md): pwf's CLI, terminal UI, Neovim plugin and MCP server, the tasks module mimux-server hosts, its database, and its replication.
- [Client](docs/agents/client.md): workspace navigation and shared UI contracts.
- [Desktop pet](docs/agents/pet.md): Clawd's recipes, server link, and directories.
- [Android](docs/agents/android.md): the Android app's crate, its screens and languages, its Gradle packaging and release key, and the `just android` recipes.
- [GNOME Shell](docs/agents/gnome-shell.md): Mimux Shell, the extension that docks the quake, its contract with mimux-gui, and its checks.
- [Verification](docs/agents/verification.md): test targets, hermetic server and browser checks, native platform isolation, and benchmarks.
- [Vendored forks](docs/agents/vendored-forks.md): the patched upstream crates under `vendor/`, their bases, and their patches.

## Maintaining agent docs

Update the owning instruction or guide when a change alters its contract, source path, or verification procedure.
Keep each rule in one place and link to it elsewhere.
Link to source for flags, schemas, defaults, limits, and dependency policy instead of copying their values.
Describe current constraints; keep implementation history in Git.
