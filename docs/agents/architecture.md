# Project architecture

[Cargo.toml](../../Cargo.toml) owns workspace membership, and [the root instructions](../../AGENTS.md#crates) summarize the layers and the architecture gate.

## Crate owners

| Responsibility | Source owner |
| -- | -- |
| Domain vocabulary and local invariants | [Models](../../crates/mimux-models/src/lib.rs) |
| Serialized contracts and protocol encoding | [Wire](../../crates/mimux-wire/src/lib.rs) |
| Use cases, business decisions, capability ports, and transactions | [Application](../../crates/mimux-application/src/lib.rs) |
| Pure syntax highlighting | [AST parser](../../crates/mimux-ast-parser/src/lib.rs) |
| Database, filesystem, multiplexer, PTY, and SSH adapters | [Infrastructure](../../crates/mimux-infra/src/lib.rs) |
| Native current-user service registration and lifecycle | [Native service](../../crates/mimux-native-service/src/lib.rs) |
| Codex home lookup and Linux thread writer lock snapshots shared by infrastructure and pwf-mcp | [Codex locks](../../crates/mimux-codex-locks/src/lib.rs) |
| Sending Wake-on-LAN packets over UDP, an adapter the server shares with native apps | [Wake-on-LAN sender](../../crates/mimux-wake-on-lan/src/lib.rs) |
| Whether a client offers to wake a host, how its wake goes, and when the host counts as answering, for the phone, mimux-gui, and `mimux wake --wait` | [Wake progress](../../crates/mimux-models/src/terminal/remote_host/wake_progress.rs) |
| Embedded migration catalog and ledger validation | [Migrator](../../crates/mimux-migrator/src/lib.rs) |
| gtl's server role: services, project and worktree status watches, the box sync of checkouts shared with the other boxes, record kinds, and the diff window's launch, which mimux-server starts on core's project list and serves | [Git module](../../crates/gtl-server/src/lib.rs) and [its host](../../crates/mimux-server/src/git_module.rs); [Git](git/README.md) owns the module's crates |
| gtl's installed command and terminal UI | [gtl CLI](../../crates/gtl-cli/src/lib.rs) and [terminal UI](../../crates/gtl-tui/src/lib.rs) |
| pwf's server role: services, task-file and snapshot workers, record kinds, and live claims, which mimux-server starts and serves | [Tasks module](../../crates/pwf-server/src/lib.rs) and [its host](../../crates/mimux-server/src/tasks_module.rs); [Tasks](tasks/README.md) owns the module's crates |
| pwf's installed commands: the CLI and terminal UI, the Neovim plugin's child, and the MCP server | [pwf distribution](../../crates/pwf-app/Cargo.toml) |
| Replication between boxes, which every module replicates its records through: versions, envelopes, applying and parking, joins, the change sequence, and the record kind port | Replica module: [models](../../crates/mimux-replica-models/src/lib.rs), [operations](../../crates/mimux-replica-application/src/lib.rs), and [store](../../crates/mimux-replica-infra/src/lib.rs); [Backend](backend.md#replication) owns the contract |
| Process composition, endpoints, embedded assets, and stream lifecycles | [Server](../../crates/mimux-server/src/main.rs) |
| The local socket, which serves core and every module that started to this user's own clients, such as the `mimux` CLI, the MCP server, mimux-gui, mimux-pet, pwf's and gtl's: its endpoint, private directory, and listener | [Local transport](../../crates/mimux-local-transport/src/lib.rs) and [its host](../../crates/mimux-server/src/local_socket.rs); [Backend](backend.md#local-socket) owns its contract |
| Installed command parsing, output, and process composition | [CLI](../../crates/mimux-cli/src/lib.rs) |
| Model Context Protocol server that `mimux mcp` runs for coding agents, a frontend over the client library | [MCP server](../../crates/mimux-mcp/src/lib.rs); [MCP](mcp.md) owns its contracts |
| CLI and server binary packaging | [Distribution manifest](../../crates/mimux/Cargo.toml) |
| Reusable gRPC client for the CLI, native client, MCP server, and browser | [Client library](../../crates/mimux-client/src/lib.rs), with typed [profile](../../crates/mimux-client/src/profiles.rs) and [project](../../crates/mimux-client/src/projects.rs) edits |
| Project form drafts, folder-name suggestions, and the changes a form selects | [Text draft](../../crates/mimux-models/src/project/text_draft.rs) and [metadata](../../crates/mimux-models/src/project/metadata.rs) |
| Local configuration, port, credential, and connection discovery for native processes | [Local server](../../crates/mimux-client/src/local_server.rs) |
| Terminal emulation, render snapshots, and input encoding over libghostty-vt | [Terminal engine](../../crates/mimux-terminal-engine/src/lib.rs) |
| Sans-I/O connection and reconnect state | [Transport](../../crates/mimux-transport/src/lib.rs) |
| Leptos composition, views, and browser UI | [Browser](../../crates/mimux-browser/src/main.rs) |
| Linux GTK application, windows, and terminal surfaces drawn on render threads | [Native client](../../crates/mimux-gui/src/main.rs) |
| The git window: the git module's projects dashboard and diff tabs | [Its GTK views](../../crates/mimux-gui/src/git_window.rs) and [their models](../../crates/mimux-gui/src/git_viewer.rs); [Git window](../gui/git.md) owns its behavior |
| Toolkit-independent font discovery, shaping, glyph atlases, cell metrics, cell building, custom shader translation, and OpenGL drawing for the native client | [Terminal renderer](../../crates/mimux-terminal-renderer/src/lib.rs) |
| Shared UI values and localization | [UI contracts](../../crates/mimux-ui-contracts/src/lib.rs) and [i18n](../../crates/mimux-i18n/src/lib.rs) |
| Repository automation | [xtask](../../xtask/src/main.rs) |
| Performance workloads and browser measurement support | [Benchmarks](../../benchmarks/src/lib.rs) and [browser benchmarks](../../benchmarks/browser/src/lib.rs) |
| Native client integration tests against a real server | [GUI tests](../../crates/mimux-gui-tests/tests) |
| Ghostty screenshot oracle, offscreen fixture rendering, and terminal window benchmarks | [Terminal oracle](../../crates/mimux-terminal-oracle/src/lib.rs) |
| Mimux's Android app: its Slint screens and their state, and on Android its process root | [Android app](../../crates/mimux-android/src/lib.rs) and [its Gradle project](../../crates/mimux-android/android); [Android](android.md) owns its build |
| Mimo, the Linux desktop pet that follows the local server's agents and Claude and Codex usage | [Desktop pet](../../crates/mimux-pet/src/main.rs) |
| Mimux Shell, the GNOME Shell extension that docks, shows, and hides the quake | [Extension](../../gnome-shell/mimux-shell@mimux.github.io/extension.js); [GNOME Shell](gnome-shell.md) owns its contract |

## Implementation boundaries

[Crate instructions](../../crates/AGENTS.md) own shared boundaries; [application](../../crates/mimux-application/AGENTS.md) and [model](../../crates/mimux-models/AGENTS.md) instructions own their internal rules.
[Backend](backend.md), [CLI](cli.md), and [Client](client.md) map their runtime contracts.
The gate checks dependency edges; review file placement, operation boundaries, and purity separately.
Across modules, only process roots and clients depend on another module's crates, apart from the replica module's, which modules reach through their own layers, the local transport, which a module's server library and clients reach, and the exceptions the gate's `CROSS_MODULE_EDGES` lists with their reasons; only mimux-server depends on a module's server library.
Automation stays independent of product and test crates so invoking xtask does not rebuild them before a task starts.

## Native terminal boundaries

The native client composes application interactors and shared clients without infrastructure or the server.
Its [desktop task](../../crates/mimux-gui/src/desktop.rs) implements [desktop capability ports](../../crates/mimux-application/src/ghostty/ports.rs), owns local settings, forwards RPCs, and sends renderer requests to [the window shell](../../crates/mimux-gui/src/window_shell.rs) on the GTK main thread.
Typed tab records survive profile subscriptions; wire state is a projection of them.
The [quake task](../../crates/mimux-gui/src/quake.rs) uses the same rendering and server boundaries but keeps its own sessions and settings without saved tabs, and so does [the Ask task](../../crates/mimux-gui/src/ask.rs), which shows one Claude Code conversation at a time and writes the Ask home from the persona and settings it embeds and [the user's overrides](../gui/ask.md).
The quake's rules for which sessions still run, which lie outside every project, and the names of project shells are [quake session rules](../../crates/mimux-application/src/ghostty/quake_sessions.rs), and it starts catalog sessions through [the start rule](../../crates/mimux-application/src/ghostty/start_catalog_session.rs) the desktop's session opening shares.
The three tasks share [controller scaffolding](../../crates/mimux-gui/src/controller.rs): the server follower's lifecycle, notices of changed values to the window, and, for the two that keep their own sessions, their sessions' tab keys and lookup, failure messages, and retried reconnects.
The quake and Ask windows' appearance editors share their task's client and take the shared tab title setting from that task's follower.
A quake launched while its server does not answer runs [its server wait](../../crates/mimux-gui/src/quake/server_wait.rs) as its controller, which starts the quake task and its appearance editor once the server answers and hands the window its terminal connector then.
[Window capabilities](../../crates/mimux-gui/src/window_capabilities.rs) describe what each window offers around its terminals, its layout and features such as the Agents sidebar, the Settings tab, path peeks, the quake's session list, local shell tabs, and its needs-you inbox; the window shell, the launch, and [the session window](../../crates/mimux-gui/src/session_window.rs), which builds each offered feature beside its layout's frame, read them rather than the window's role, and [window roles](../../crates/mimux-gui/src/window_role.rs) keep each window's identity.
[The summon context](../../crates/mimux-gui/src/summon_context.rs) is what the session and quake windows publish on the session bus for `mimux-gui ask toggle` to read.
The CLI reaches server resources through the shared client and desktop-local actions through the settings bus, and opens Ctrl+clicked links through the shared opener the concern table names.

| Concern | Owner and constraint |
| -- | -- |
| Session ownership, creation, and target resolution | [Terminal operations](../../crates/mimux-application/src/terminal.rs); [catalog projection](../../crates/mimux-models/src/terminal_catalog.rs) and [search](../../crates/mimux-models/src/terminal_catalog/search.rs) stay pure and serve the GUI palette and CLI picker. |
| Profiles, tab reconciliation, and appearance preview/save/revert | [Desktop interactors](../../crates/mimux-application/src/ghostty.rs); [appearance transactions](../../crates/mimux-gui/src/desktop/appearance/shared.rs) coordinate the main, quake, and Ask processes and end previews whose owner stopped; each window loads the configuration they write for it. |
| Appearance values and configuration text | [Models](../../crates/mimux-models/src/ghostty.rs) enforce values; [appearance encoding](../../crates/mimux-wire/src/ghostty/appearance.rs) constructs them and writes configuration. |
| Settings and keybinds | [Configuration models](../../crates/mimux-models/src/ghostty/config.rs) and [decoder](../../crates/mimux-wire/src/ghostty/config.rs); callers own file reads, resource directories, and watching. |
| Themes, fonts, and shader choices | [Appearance choices](../../crates/mimux-gui/src/appearance_choices.rs), [shader catalog model](../../crates/mimux-models/src/ghostty/shader_catalog.rs), and [shared catalog reader](../../crates/mimux-client/src/local_server/shader_catalog.rs); [shader requirements](../../crates/mimux-application/src/ghostty/require_desktop_shader.rs) check current files through the settings port. |
| mimux-gui's card that edits profiles and projects | [Toolkit-free editor](../../crates/mimux-gui/src/window_shell/catalog_editor.rs), [desktop calls](../../crates/mimux-gui/src/desktop/catalog_editor.rs), [card](../../crates/mimux-gui/src/catalog_editor_view.rs), and [keys](../../crates/mimux-gui/src/catalog_editor_keys.rs) |
| Profile and project icons and their search | [Icon catalog](../../crates/mimux-models/src/appearance_icons.rs), which the browser's [icon picker](../../crates/mimux-browser/src/shared/ui/icon_picker.rs) and mimux-gui's [icon grid](../../crates/mimux-gui/src/look_picker/icon_grid.rs) draw |
| Desktop bus endpoint and bounds | [Wire contract](../../crates/mimux-wire/src/ghostty/desktop_bus.rs), [gio server](../../crates/mimux-gui/src/desktop_bus.rs), and the [zbus client](../../crates/mimux-client/src/desktop_bus.rs) the CLI and the MCP server share, behind the client library's `desktop-bus` feature. |
| Opening Ctrl+clicked links | [What a click names](../../crates/mimux-models/src/terminal/link_click.rs) and [the shared opener](../../crates/mimux-client/src/local_server/open_link.rs), which runs the platform's opener or the command `gui.open_link` names for [the window's link opener](../../crates/mimux-gui/src/link_opener.rs) and `mimux tmux open-link`; it lives beside the local configuration it reads, behind the client library's `local-server` feature, so both process roots share it. |
| Graphics startup | [The rendering environment](../../crates/mimux-gui/src/gdk_environment.rs) selects the driver before GTK starts and restores inherited driver settings for external programs. In [software mode](../gui/configuration.md#software-rendering), [the display lookup](../../crates/mimux-gui/src/gdk_egl.rs) skips GDK’s EGL display and the workshop’s GPU device lookup. Both contexts use Mesa without a window surface. |
| Custom shader programs and pictures | [The shader workshop](../../crates/mimux-gui/src/shader_workshop.rs), a `mimux-gui shader-workshop` process on a [headless GL context](../../crates/mimux-gui/src/headless_gl.rs), links programs the window loads as binaries and draws [shader pictures](../../crates/mimux-gui/src/shader_pictures.rs); a GL link holds driver locks every GL call of its process waits for, so it runs outside the window's process. |
| Rendering and font grid | [Renderer](../../crates/mimux-terminal-renderer/src/lib.rs) consumes configuration models rather than text; [its manifest](../../crates/mimux-terminal-renderer/Cargo.toml) records system font-library linking and vendored shader compilers. It stays toolkit-independent and draws through caller-supplied GL entry points. |
| Drawing a window's terminal | [The render thread](../../crates/mimux-gui/src/render_thread.rs) owns the font grid, cells, renderer, and its GL context off the GTK main thread; [the terminal surface](../../crates/mimux-gui/src/terminal_surface.rs) keeps layout, input, and the frame handoff on it, and [the canvas](../../crates/mimux-gui/src/terminal_canvas.rs) shows the frames. |
| VT implementation | [Engine](../../crates/mimux-terminal-engine/src/lib.rs) hides libghostty-vt types; [sys patch](../../vendor/libghostty-vt-sys/MIMUX-PATCH.md) and [safe-wrapper patch](../../vendor/libghostty-vt/MIMUX-PATCH.md) own pins, bindings, offline fetch, and upgrades. |
| Launcher files and development PTY | [Wire encoding](../../crates/mimux-wire/src/desktop_entry.rs) and [GUI PTY](../../crates/mimux-gui/src/tab_terminal/program.rs) avoid an infrastructure dependency. |

Read [Terminal client architecture](../terminal-client-architecture.md) when adding a native client or replacing the renderer.
Native lifecycle adapters register current-user services; CLI process/listener health stays separate from platform mechanics.
[Platform installation](../platform-installation.md) and [native verification](verification.md#native-platforms) cover setup and checks.

## Server monitors

[Remote hosts](../../crates/mimux-server/src/remote_hosts.rs) owns discovery, retries, and last-known listings; clients consume snapshots and request refreshes.
[Its wake module](../../crates/mimux-server/src/remote_hosts/wake.rs) keeps on those listings whether this box can wake each host, and sends the wake; the hidden `--local-networks-file` argument has it read this box's networks from [a listed file](../../crates/mimux-infra/src/local_networks.rs) instead of the kernel, as browser checks do to stand in for a home network.
[The home address file](../../crates/mimux-infra/src/remote_host_home_addresses.rs) keeps, in the server's state directory, the private address Tailscale last reached each host at directly, which [the Tailscale poller](../../crates/mimux-server/src/remote_hosts/tailnet.rs) probes after a restart.
[Host admission](../../crates/mimux-application/src/terminal/remote_host_admission.rs) decides, from those listings, whether work may start on a host, and [the server's answers](../../crates/mimux-server/src/grpc/unavailable_hosts.rs) for work refused there or that `ssh` did not carry record the failure and request an attempt.
[App items](../../crates/mimux-server/src/app_items.rs) owns feed retries, icons, and project matching under [the apps contract](apps.md#items-feeds).
[Resource monitors](../../crates/mimux-server/src/resource_monitors.rs) own the recording tasks under [the resource monitor contract](backend.md#resource-monitors).
[Backend stores](backend.md#application-database-stores) describes shared database capabilities and cache coordination.
