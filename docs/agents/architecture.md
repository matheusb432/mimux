# Project architecture

[Cargo.toml](../../Cargo.toml) owns workspace membership.
The [architecture gate](../../xtask/src/verbs/check_structure.rs) owns crate classification and allowed dependency edges and runs through `just check`.
Use its `PACKAGE_ROLES` and `allowed` definitions when adding a crate or changing dependencies.
File placement, operation boundaries, and purity require review.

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
| CLI and server binary packaging | [Distribution manifest](../../crates/mimux/Cargo.toml) |
| Reusable gRPC client for the CLI, native client, and browser | [Client library](../../crates/mimux-client/src/lib.rs) |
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

## Application operations

Keep an operation's request, result, error, decisions, database workflow, external calls, and private support in one request-named module with a public `execute` entrypoint.
Feature store contracts, errors, and projections belong beside their operations.
Keep gathering inputs, deciding, and applying effects visible in the operation.
Extract a pure policy when its complexity or a second production caller warrants it; keep simple decisions inline.
Ports describe application-facing external capabilities; infrastructure implements them.
[Backend work](backend.md) owns database, adapter, and server implementation contracts; [CLI work](cli.md) and [Client work](client.md) own their implementation boundaries.

## Cross-boundary contracts

Models own domain invariants; wire types own serialization.
Value constructors accept concrete primitives and consume retained buffers; normalization keeps the supplied allocation.
Carry validated values through application APIs and extract primitives at serialization or native library boundaries.
[Model constructors](../../crates/mimux-models/src/lib.rs) own stable value checks; operations still check current filesystem, database, and process facts.
Keep server and browser framework types out of model and application APIs.
Backend implementation crates and frontend implementation crates remain independent;
the shared client owns gRPC and optional native WebTransport support.
The native client composes models, wire, application interactors, transport, the shared client, the terminal engine, the terminal renderer, and the native service, which its lost-server panel starts as `mimux up` does, never infrastructure or the server.
The terminal renderer stays free of GTK and links only the system fontconfig and FreeType shared libraries, so no bundled font library exports symbols into the GTK process; it draws through `glow` with the entry points its caller supplies.
For custom shaders it also links glslang and SPIRV-Cross statically, built from their crates' vendored sources with the system C++ compiler, as [its manifest](../../crates/mimux-terminal-renderer/Cargo.toml) records.
The CLI composes no application interactors or infrastructure; it reaches the server through the shared client and the sibling server executable, and mimux-gui's session window through the settings bus.
[Server terminal operations](../../crates/mimux-application/src/terminal.rs) own catalog retrieval, session ownership, creation, and target resolution.
[The catalog model](../../crates/mimux-models/src/terminal_catalog.rs) projects session choices without runtime or transport dependencies, and [its search](../../crates/mimux-models/src/terminal_catalog/search.rs) ranks them for mimux-gui's session palette and the CLI's settings picker through one trait that both the model and the wire session entries implement.
[Desktop interactors](../../crates/mimux-application/src/ghostty.rs) own local profile selection, native tab reconciliation, and appearance preview, save, and revert; [the native controller](../../crates/mimux-gui/src/desktop/appearance/shared.rs) ends a preview whose owner process stopped.
The desktop retains typed tab records across profile subscriptions and projects them into the wire state its native client reads.
mimux-gui implements [the desktop's capability ports](../../crates/mimux-application/src/ghostty/ports.rs)
in-process: [its desktop task](../../crates/mimux-gui/src/desktop.rs) forwards RPCs, keeps its
own settings file, and answers renderer requests through
[the window shell](../../crates/mimux-gui/src/window_shell.rs) on the GTK main thread.
Its session palette runs the desktop interactors through the desktop task and reads and saves profile membership with the same profile RPCs as other clients.
[Its appearance editor](../../crates/mimux-gui/src/desktop/appearance.rs) runs the appearance interactors through [port-scoped transactions](../../crates/mimux-gui/src/desktop/appearance/shared.rs) shared by the main and quake processes, and [its choice lists](../../crates/mimux-gui/src/appearance_choices.rs) read themes, fonts, and shaders as the window's configuration finds them.
[The quake task](../../crates/mimux-gui/src/quake.rs) drives a window shell that keeps its own sessions through the same renderer requests, RPC client, and server streams, without saved tabs; its sessions stay client state in its own settings file.
Remote host discovery, retry scheduling, and last-known listings belong to the [server monitor](../../crates/mimux-server/src/remote_hosts.rs); clients consume its snapshots and explicitly request refreshes.
Local apps' items feeds, their retries, icons and project matches belong to [the app items monitor](../../crates/mimux-server/src/app_items.rs) beside it; [Apps](apps.md#items-feeds) owns its contract.
Use [Terminal client architecture](../terminal-client-architecture.md) when adding a native client or replacing the renderer.
The [terminal engine](../../crates/mimux-terminal-engine/src/lib.rs) keeps libghostty-vt types out of its API so upstream changes stay in that crate.
[Its build patch](../../vendor/libghostty-vt-sys/MIMUX-PATCH.md) owns the Ghostty pin, the offline source fetch that `just setup` runs, the bindings, and the upgrade steps; [the wrapper patch](../../vendor/libghostty-vt/MIMUX-PATCH.md) owns the vendored safe binding.
[Desktop appearance models](../../crates/mimux-models/src/ghostty.rs) own value constraints; [JSON decoding](../../crates/mimux-wire/src/ghostty/appearance.rs) constructs them from owned primitives and writes the Ghostty configuration text mimux-gui loads.
[The settings bus contract](../../crates/mimux-wire/src/ghostty/desktop_bus.rs) names the endpoint and bounds that [mimux-gui serves](../../crates/mimux-gui/src/desktop_bus.rs) with gio and [the CLI's settings picker](../../crates/mimux-cli/src/ghostty/desktop.rs) calls with zbus.
[Ghostty configuration models](../../crates/mimux-models/src/ghostty/config.rs) own the native terminal's supported settings and keybinds; [the configuration decoder](../../crates/mimux-wire/src/ghostty/config.rs) resolves includes, themes, and diagnostics through a caller-supplied file reader, so the caller owns file access, resource directories, and watching.
The terminal renderer builds its [font grid](../../crates/mimux-terminal-renderer/src/font/ghostty_config.rs) and shaper features from those models and parses no configuration text.
[Launcher entry encoding](../../crates/mimux-wire/src/desktop_entry.rs) lives in wire because the native client, which writes its own entries, cannot depend on infrastructure.
For the same reason, mimux-gui's development window runs its program on [its own pseudo-terminal](../../crates/mimux-gui/src/tab_terminal/program.rs) rather than the infrastructure PTY adapter.
[Shader requirements](../../crates/mimux-application/src/ghostty/require_desktop_shader.rs) check the file's current existence and size through the settings port.
[The shader catalog model](../../crates/mimux-models/src/ghostty/shader_catalog.rs) owns shader roles and stack selection, and [the catalog reader](../../crates/mimux-client/src/local_server/shader_catalog.rs) finds the shader files and the configured catalog, so mimux-gui's Appearance panel and the CLI's settings picker offer the same shaders.
Automation must not depend on product or test crates, because invoking xtask would rebuild those crates before the task runs.

Application ports describe capabilities, not generic CRUD or entity-tracking frameworks.
[AppDb](../../crates/mimux-application/src/ports/app_db.rs) composes feature stores; [Backend work](backend.md#application-database-stores) describes their runtime cache and transaction contract.
The server owns connection lifecycles; application operations own terminal target and file-access decisions.

Browser `std::path` follows Unix rules even when the server runs on Windows.
Use [host_path](../../crates/mimux-models/src/host_path.rs) to encode server paths with `to_text` and validate cross-platform absolute paths with `is_absolute`.

Native lifecycle adapters register current-user services without an administrator requirement.
Keep platform mechanics in `mimux-native-service`; listener and process health belong to the CLI.
Use [Platform installation](../platform-installation.md) for platform setup and [Verification](verification.md#native-platforms) for native checks.
