# Project architecture

[Cargo.toml](../../Cargo.toml) owns workspace membership.
The [architecture gate](../../xtask/src/verbs/check_structure.rs) owns crate classification and allowed dependency edges and runs through `just check`.
Use its `PACKAGE_ROLES` and `allowed` definitions when adding a crate or changing dependencies.

## Crate owners

| Responsibility | Source owner |
| -- | -- |
| Domain vocabulary and local invariants | [Models](../../crates/mimux-models/src/lib.rs) |
| Serialized contracts and protocol encoding | [Wire](../../crates/mimux-wire/src/lib.rs) |
| Use cases, business decisions, capability ports, and transactions | [Application](../../crates/mimux-application/src/lib.rs) |
| Pure syntax highlighting | [AST parser](../../crates/mimux-ast-parser/src/lib.rs) |
| Database, filesystem, multiplexer, PTY, and SSH adapters | [Infrastructure](../../crates/mimux-infra/src/lib.rs) |
| Native current-user service registration and lifecycle | [Native service](../../crates/mimux-native-service/src/lib.rs) |
| Embedded migration catalog and ledger validation | [Migrator](../../crates/mimux-migrator/src/lib.rs) |
| Process composition, endpoints, embedded assets, and stream lifecycles | [Server](../../crates/mimux-server/src/main.rs) |
| Installed command parsing, output, and process composition | [CLI](../../crates/mimux-cli/src/lib.rs) |
| Model Context Protocol server that `mimux mcp` runs for coding agents, a frontend over the client library | [MCP server](../../crates/mimux-mcp/src/lib.rs); [MCP](mcp.md) owns its contracts |
| CLI and server binary packaging | [Distribution manifest](../../crates/mimux/Cargo.toml) |
| Reusable gRPC client for the CLI, native client, MCP server, and browser | [Client library](../../crates/mimux-client/src/lib.rs) |
| Local configuration, port, credential, and connection discovery for native processes | [Local server](../../crates/mimux-client/src/local_server.rs) |
| Terminal emulation, render snapshots, and input encoding over libghostty-vt | [Terminal engine](../../crates/mimux-terminal-engine/src/lib.rs) |
| Sans-I/O connection and reconnect state | [Transport](../../crates/mimux-transport/src/lib.rs) |
| Leptos composition, views, and browser UI | [Browser](../../crates/mimux-browser/src/main.rs) |
| Linux GTK application, windows, and GL terminal surfaces | [Native client](../../crates/mimux-gui/src/main.rs) |
| Toolkit-independent font discovery, shaping, glyph atlases, cell metrics, cell building, custom shader translation, and OpenGL drawing for the native client | [Terminal renderer](../../crates/mimux-terminal-renderer/src/lib.rs) |
| Shared UI values and localization | [UI contracts](../../crates/mimux-ui-contracts/src/lib.rs) and [i18n](../../crates/mimux-i18n/src/lib.rs) |
| Repository automation | [xtask](../../xtask/src/main.rs) |
| Performance workloads and browser measurement support | [Benchmarks](../../benchmarks/src/lib.rs) and [browser benchmarks](../../benchmarks/browser/src/lib.rs) |
| Native client integration tests against a real server | [GUI tests](../../crates/mimux-gui-tests/tests) |
| Ghostty screenshot oracle, offscreen fixture rendering, and terminal window benchmarks | [Terminal oracle](../../crates/mimux-terminal-oracle/src/lib.rs) |
| Clawd, the Linux desktop pet that follows the local server's agents and Claude and Codex usage | [Desktop pet](../../crates/mimux-pet/src/main.rs) |
| Mimux Shell, the GNOME Shell extension that docks, shows, and hides the quake | [Extension](../../gnome-shell/mimux-shell@mimux.github.io/extension.js); [GNOME Shell](gnome-shell.md) owns its contract |

## Implementation boundaries

[Crate instructions](../../crates/AGENTS.md) own shared boundaries; [application](../../crates/mimux-application/AGENTS.md) and [model](../../crates/mimux-models/AGENTS.md) instructions own their internal rules.
[Backend](backend.md), [CLI](cli.md), and [Client](client.md) map their runtime contracts.
The gate checks dependency edges; review file placement, operation boundaries, and purity separately.
Automation stays independent of product and test crates so invoking xtask does not rebuild them before a task starts.

## Native terminal boundaries

The native client composes application interactors and shared clients without infrastructure or the server.
Its [desktop task](../../crates/mimux-gui/src/desktop.rs) implements [desktop capability ports](../../crates/mimux-application/src/ghostty/ports.rs), owns local settings, forwards RPCs, and sends renderer requests to [the window shell](../../crates/mimux-gui/src/window_shell.rs) on the GTK main thread.
Typed tab records survive profile subscriptions; wire state is a projection of them.
The [quake task](../../crates/mimux-gui/src/quake.rs) uses the same rendering and server boundaries but keeps its own sessions and settings without saved tabs, and so does [the Ask task](../../crates/mimux-gui/src/ask.rs), which shows one Claude Code conversation at a time and writes the Ask home it embeds.
The three tasks share [controller scaffolding](../../crates/mimux-gui/src/controller.rs): the server follower's lifecycle, notices of changed values to the window, and, for the two that keep their own sessions, their session tab keys, failure messages, and retried reconnects.
[The summon context](../../crates/mimux-gui/src/summon_context.rs) is what the session and quake windows publish on the session bus for `mimux-gui ask toggle` to read.
The CLI reaches server resources through the shared client and desktop-local actions through the settings bus.

| Concern | Owner and constraint |
| -- | -- |
| Session ownership, creation, and target resolution | [Terminal operations](../../crates/mimux-application/src/terminal.rs); [catalog projection](../../crates/mimux-models/src/terminal_catalog.rs) and [search](../../crates/mimux-models/src/terminal_catalog/search.rs) stay pure and serve the GUI palette and CLI picker. |
| Profiles, tab reconciliation, and appearance preview/save/revert | [Desktop interactors](../../crates/mimux-application/src/ghostty.rs); [appearance transactions](../../crates/mimux-gui/src/desktop/appearance/shared.rs) coordinate the main, quake, and Ask processes and end previews whose owner stopped; each window loads the configuration they write for it. |
| Appearance values and configuration text | [Models](../../crates/mimux-models/src/ghostty.rs) enforce values; [appearance encoding](../../crates/mimux-wire/src/ghostty/appearance.rs) constructs them and writes configuration. |
| Settings and keybinds | [Configuration models](../../crates/mimux-models/src/ghostty/config.rs) and [decoder](../../crates/mimux-wire/src/ghostty/config.rs); callers own file reads, resource directories, and watching. |
| Themes, fonts, and shader choices | [Appearance choices](../../crates/mimux-gui/src/appearance_choices.rs), [shader catalog model](../../crates/mimux-models/src/ghostty/shader_catalog.rs), and [shared catalog reader](../../crates/mimux-client/src/local_server/shader_catalog.rs); [shader requirements](../../crates/mimux-application/src/ghostty/require_desktop_shader.rs) check current files through the settings port. |
| Desktop bus endpoint and bounds | [Wire contract](../../crates/mimux-wire/src/ghostty/desktop_bus.rs), [gio server](../../crates/mimux-gui/src/desktop_bus.rs), and the [zbus client](../../crates/mimux-client/src/desktop_bus.rs) the CLI and the MCP server share, behind the client library's `desktop-bus` feature. |
| Rendering and font grid | [Renderer](../../crates/mimux-terminal-renderer/src/lib.rs) consumes configuration models rather than text; [its manifest](../../crates/mimux-terminal-renderer/Cargo.toml) records system font-library linking and vendored shader compilers. It stays toolkit-independent and draws through caller-supplied GL entry points. |
| VT implementation | [Engine](../../crates/mimux-terminal-engine/src/lib.rs) hides libghostty-vt types; [sys patch](../../vendor/libghostty-vt-sys/MIMUX-PATCH.md) and [safe-wrapper patch](../../vendor/libghostty-vt/MIMUX-PATCH.md) own pins, bindings, offline fetch, and upgrades. |
| Launcher files and development PTY | [Wire encoding](../../crates/mimux-wire/src/desktop_entry.rs) and [GUI PTY](../../crates/mimux-gui/src/tab_terminal/program.rs) avoid an infrastructure dependency. |

Read [Terminal client architecture](../terminal-client-architecture.md) when adding a native client or replacing the renderer.
Native lifecycle adapters register current-user services; CLI process/listener health stays separate from platform mechanics.
[Platform installation](../platform-installation.md) and [native verification](verification.md#native-platforms) cover setup and checks.

## Server monitors

[Remote hosts](../../crates/mimux-server/src/remote_hosts.rs) owns discovery, retries, and last-known listings; clients consume snapshots and request refreshes.
[App items](../../crates/mimux-server/src/app_items.rs) owns feed retries, icons, and project matching under [the apps contract](apps.md#items-feeds).
[Resource monitors](../../crates/mimux-server/src/resource_monitors.rs) own the recording tasks under [the resource monitor contract](backend.md#resource-monitors).
[Backend stores](backend.md#application-database-stores) describes shared database capabilities and cache coordination.
