# Terminal client architecture

The server exposes terminal choices and session operations independently of the browser and [mimux-gui](../gui.md), the native Linux terminal.

## Ownership

```mermaid
flowchart LR
    Native[Native client] --> Client[mimux-client]
    Browser[Browser] --> Client
    Client --> RPC[gRPC operations]
    Client --> Streams[WebTransport streams]
    RPC --> Application[mimux-application]
    Streams --> Application
    Application --> Models[Pure models and policies]
    Application --> Ports[Filesystem, database, terminal and host capabilities]
    Ports --> Infra[mimux-infra]
    Native --> Renderer[Native widgets, rendering and input]
```

See the [architecture guide](architecture.md) for crate dependencies.
Native renderers can use gRPC and optional streaming through `mimux-client` without depending on the browser crate or the DOM.
[The desktop ports](../../crates/mimux-application/src/ghostty/ports.rs) distinguish remote capabilities from native renderer commands and local appearance settings.
mimux-gui implements them in-process with [its own adapters](../../crates/mimux-gui/src/desktop) and a channel to [the window shell](../../crates/mimux-gui/src/window_shell.rs).

## Server contracts

| Client intent | Contract and owner |
| -- | -- |
| Show sessions and creation choices for a profile | `GetTerminalCatalog` in [TerminalSessionService](../../crates/mimux-wire/proto/mimux/v1/terminal_session_service.proto), backed by [the catalog operation](../../crates/mimux-application/src/terminal/get_terminal_catalog.rs) and [pure projection](../../crates/mimux-models/src/terminal_catalog.rs). |
| Start or reopen a project session | `EnsureTerminalSession`, backed by [the ensure operation](../../crates/mimux-application/src/terminal/ensure_terminal_session.rs). The server resolves active project ownership and the working directory. An existing session, including a concurrent creation, satisfies the request. |
| Start a session outside a project | [`StartScratchTerminalSession`](../../crates/mimux-application/src/terminal/start_scratch_terminal_session.rs) uses the client's [base name](../../crates/mimux-models/src/terminal/scratch_session.rs) and skips names taken by running sessions or active projects. It starts in the requested directory or the user's home directory. For a remote session, Mimux on that host starts the process. |
| Save or close a shared tab | [ProfileTerminalTabService](../../crates/mimux-wire/proto/mimux/v1/profile_terminal_tab_service.proto) saves tabs independently of starting a process. Closing a tab leaves the process running. |
| Terminate a session | `DeleteTerminalSession` ends the local or remote session and removes its saved tabs from all profiles before replying. |
| Observe remote availability | [Remote host snapshots](../../crates/mimux-wire/proto/mimux/v1/remote_hosts_stream.proto) on the shared streaming connection. [The server monitor](../../crates/mimux-server/src/remote_hosts.rs) owns SSH discovery, backoff, and requested-refresh spacing. |
| Refresh remote hosts | `RefreshRemoteHosts` confirms that the server scheduled a check. The server combines repeated requests and sends results on the remote-host stream as they arrive. |
| Attach, send bytes, resize, and report visibility | [Terminal stream](../../crates/mimux-wire/proto/mimux/v1/terminal_stream.proto), opened through [StreamOpen](../../crates/mimux-wire/proto/mimux/v1/stream_open.proto). |
| Follow tab intent, program titles, and shared settings | Profile-tab, terminal-activity, and system-settings streams selected through the same `StreamOpen` contract. |

The catalog reads saved state and checks running processes separately. Reading it doesn't reserve a session name or grant permission to change a session.
Each operation rechecks ownership before making changes.

Hosts appear in configuration order. During an outage the catalog keeps the last known sessions. The `live` field reflects the last successful listing. Check the host's listing state for current reachability.
A failed listing cannot tell you whether a session ended.
For each host, the server serializes listings and snapshot publication with session changes so an old listing cannot erase a newly created session.
`EnsureTerminalSession` publishes the remote session it confirmed or created. If it can do neither, it returns an error.
`EnsureTerminalSession` requires a multiplexer for local named sessions. For direct shells, see [stream and resume behavior](terminal/streams.md#stream-and-resume-contracts).

Use the [shared wire codecs](../../crates/mimux-wire/src/grpc.rs) to construct domain values from responses.
The [server transport](../../crates/mimux-server/src/grpc.rs) and [shared client](../../crates/mimux-client/src/lib.rs) own authentication, message limits, deadlines, service registration, and status details.
The terminal byte stream keeps its existing ordering, backpressure, visibility, and resume contracts in the [terminal guide](terminal/streams.md#stream-and-resume-contracts).

## Renderer replacement boundary

[Desktop reconciliation](../../crates/mimux-application/src/ghostty/reconcile_desktop_tabs.rs) turns saved tab intent and a native tab inventory into one update batch.
Native identities survive profile changes for retained sessions; generation checks reject callbacks from obsolete tabs.
Local focus, the selected profile, stopped surfaces, window lifetime, picker drafts, font metrics, and GPU resources belong to the native client.
Moving those into the server would couple independent clients' presentation state.

When replacing the renderer, check the batch size and validate the batch before applying changes. Keep the surface alive until its workers release it, even if the user has closed the page.
You can replace mimux-gui's window shell, tab terminals and generated appearance configuration independently.
[Pure models](../../crates/mimux-models/src/ghostty.rs) validate appearance values. The client checks shader files, reloads settings and restores saved previews.

[`mimux terminal attach`](../../crates/mimux-cli/src/terminal/attach.rs) forwards a local session's bytes through the server to an existing terminal.
The server supports remote `HostSession` targets through [open_remote_terminal](../../crates/mimux-application/src/terminal/open_remote_terminal.rs), and the [`mimux-gui` tab terminal](../../crates/mimux-gui/src/tab_terminal.rs) attaches local and remote sessions through it.
If the host disconnects, the server closes the stream without sending `Ended`. The tab retries with bounded backoff.
A detach or session exit ends the attachment. The window shell uses the reason to decide whether to keep the tab. When the session exits, the tab shows that it stopped and offers to reopen it.
The tab terminal accepts an authenticated `mimux-client` from the composition root, which owns credential discovery.

## Shared file and input capabilities

See [Files](files.md) for previews, uploads and forwarding to another host.
Browser quick-read uses recent-file snapshots; mimux-gui resolves the token under Ctrl+hover through [path resolution](../../crates/mimux-application/src/terminal/resolve_terminal_path.rs), then opens its [file viewer](../../crates/mimux-gui/src/file_viewer.rs) or folder tree.
The native [upload workflow](../../crates/mimux-gui/src/desktop/uploads.rs) sends dropped or selected files to the session's machine and inserts shell-escaped stored paths into its terminal.
Keep file selection, hit testing, viewer presentation, and input insertion in the client.

[VT input encoding](../../crates/mimux-wire/src/terminal/input.rs) and [attention notices](../../crates/mimux-models/src/terminal_activity/notices.rs) are reusable pure capabilities.
mimux-gui translates [GTK input](../../crates/mimux-gui/src/terminal_input.rs) into [terminal input](../../crates/mimux-gui/src/tab_terminal/user_input.rs), which the engine encodes under the program's modes.
Browser layout, touch input, picker search, and workspace projection remain local; native palette search uses [session ranking](../../crates/mimux-models/src/terminal_catalog/search.rs).
The browser builds [its own list of project sessions](../../crates/mimux-browser/src/views/terminal/terminal_model/project_sessions.rs). It differs from the catalog in how it orders remote hosts, assigns saved remote tabs to projects, handles paused projects and retains sessions on unreachable hosts. Unifying the lists would change what users see.
Both use [session indexes](../../crates/mimux-models/src/project/session_index.rs) to choose session names and find free indexes.

## Verification boundaries

Run the required [repository gates](../../AGENTS.md#verification).
[Catalog tests](../../crates/mimux-server/tests/terminal_endpoints/catalog.rs), [terminal endpoint tests](../../crates/mimux-server/tests/terminal_endpoints.rs), and [remote-host tests](../../crates/mimux-server/tests/remote_hosts.rs) exercise real server listeners with isolated state and executable fixtures.
Pure projection and encoding tests live beside their model and wire owners.
[GUI integration tests](../../crates/mimux-gui-tests/tests) drive mimux-gui's desktop task and window shell against a real server, and its launch, input, and oracle checks run on private displays and buses under the [resource isolation requirements](verification.md#native-platforms).
Testing on a physical phone is a separate step.
