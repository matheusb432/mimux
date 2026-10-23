# Terminal client architecture

The server exposes terminal choices and session operations independently of Ghostty, the browser, and the settings picker.
The planned [mimux-gui terminal](planning/specs/MUX-0268-mimux-gui.md) replaces the native renderer and picker while reusing these contracts.
The checkout still uses the patched Ghostty bundle described in [Ghostty desktop](ghostty.md).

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

[The architecture guide](agents/architecture.md) owns crate dependency rules.
`mimux-client` supplies native gRPC and optional native streaming; a renderer does not need the browser crate or its DOM contract.
[The desktop ports](../crates/mimux-application/src/ghostty/ports.rs) distinguish remote capabilities from native renderer commands and local appearance settings.
The existing companion implements those boundaries through [RPC forwarding](../crates/mimux-cli/src/rpc/desktop_client.rs), [D-Bus renderer control](../crates/mimux-infra/src/ghostty/renderer.rs), and [settings files](../crates/mimux-infra/src/ghostty/settings.rs).
mimux-gui implements them in-process with [its own adapters](../crates/mimux-gui/src/desktop) and a channel to [the window shell](../crates/mimux-gui/src/window_shell.rs).

## Server contracts

| Client intent | Contract and owner |
| -- | -- |
| Show sessions and creation choices for a profile | `GetTerminalCatalog` in [TerminalSessionService](../crates/mimux-wire/proto/mimux/v1/terminal_session_service.proto), backed by [the catalog operation](../crates/mimux-application/src/terminal/get_terminal_catalog.rs) and [pure projection](../crates/mimux-models/src/terminal_catalog.rs). |
| Start or reopen a project session | `EnsureTerminalSession`, backed by [the ensure operation](../crates/mimux-application/src/terminal/ensure_terminal_session.rs). The server resolves active project ownership and the working directory. An existing session, including a concurrent creation, satisfies the request. |
| Start an ad-hoc session outside every project | `StartScratchTerminalSession`, backed by [the start operation](../crates/mimux-application/src/terminal/start_scratch_terminal_session.rs). The server names it after the client's [base](../crates/mimux-models/src/terminal/scratch_session.rs), skipping running sessions and active projects' names, and starts it in the home directory, on another host through that host's own Mimux. |
| Save or close shared tab intent | [ProfileTerminalTabService](../crates/mimux-wire/proto/mimux/v1/profile_terminal_tab_service.proto). Saving a tab and starting a process are separate intents; closing a tab preserves its process. |
| Terminate a session | `DeleteTerminalSession` ends the local or remote session and removes saved tab intent across profiles before replying. |
| Observe remote availability | [Remote host snapshots](../crates/mimux-wire/proto/mimux/v1/remote_hosts_stream.proto) on the shared streaming connection. [The server monitor](../crates/mimux-server/src/remote_hosts.rs) owns SSH discovery, backoff, and requested-refresh spacing. |
| Request another remote observation | `RefreshRemoteHosts` acknowledges scheduling; repeated requests coalesce and observations arrive on the remote-host stream. It does not claim the hosts have already answered. |
| Attach, send bytes, resize, and report visibility | [Terminal stream](../crates/mimux-wire/proto/mimux/v1/terminal_stream.proto), opened through [StreamOpen](../crates/mimux-wire/proto/mimux/v1/stream_open.proto). |
| Follow tab intent, program titles, and shared settings | Profile-tab, terminal-activity, and system-settings streams selected through the same `StreamOpen` contract. |

Catalog reads sample persistence and process observations independently; they do not reserve a session name or authorize a later mutation.
Mutations recheck ownership at their application boundary.
The catalog preserves configured-host order and last-known remote rows during an outage; its `live` field reflects the last successful listing, while the host's listing state distinguishes current reachability.
Only a successful listing proves a remote session has ended.
The server serializes each host's listing, saved-tab cleanup, and snapshot publication with session mutations, so a listing taken before creation cannot later erase that creation.
The ensure operation returns an error when it cannot confirm or create a remote session, and publishes its confirmed remote observation on success.
Direct-shell sessions follow their existing stream lifecycle; `EnsureTerminalSession` requires a multiplexer for local named sessions.

Use the [shared wire codecs](../crates/mimux-wire/src/grpc.rs) to construct domain values from responses.
The [server transport](../crates/mimux-server/src/grpc.rs) and [shared client](../crates/mimux-client/src/lib.rs) own authentication, message limits, deadlines, service registration, and status details.
The terminal byte stream keeps its existing ordering, backpressure, visibility, and resume contracts in the [terminal guide](agents/terminal.md#stream-and-resume-contracts).

## Renderer replacement boundary

[Desktop reconciliation](../crates/mimux-application/src/ghostty/reconcile_desktop_tabs.rs) turns saved tab intent and a native tab inventory into one update batch.
Native identities survive profile changes for retained sessions; generation checks reject callbacks from obsolete tabs.
Local focus, the selected profile, stopped surfaces, window lifetime, picker drafts, font metrics, and GPU resources belong to the native client.
Moving those into the server would couple independent clients' presentation state.

The [GTK control facade](../crates/mimux-infra/src/ghostty/setup/control.zig) isolates the current patch from protocol decoding, tab operations, worker retirement, and platform activation.
[The control guide](ghostty-control.md#renderer-boundary) maps these modules and their verification.
A renderer replacement must preserve bounded batch validation before mutation and worker lifetime ownership; closing a native page cannot free a surface while workers still reference it.
The D-Bus transport, shell-hosted picker, generated Ghostty configuration, and patched upstream widgets are replaceable adapters.
Appearance value validation remains in [pure models](../crates/mimux-models/src/ghostty.rs); configuration import, shader-file checks, reloads, and saved preview recovery remain explicit local effects.

The current [native attachment](../crates/mimux-cli/src/terminal/attach.rs) forwards local terminal bytes through the server.
Its [remote attachment helper](../crates/mimux-cli/src/ghostty/remote_attach.rs) still runs interactive SSH, preserving its terminal-mode restoration, connection-loss retry, and detach behavior.
The server supports remote `HostSession` targets through [open_remote_terminal](../crates/mimux-application/src/terminal/open_remote_terminal.rs), and the [`mimux-gui` tab terminal](../crates/mimux-gui/src/tab_terminal.rs) attaches local and remote sessions through it without an SSH helper.
A child exit and a transport disconnect keep their distinct effects: the server ends a lost host's stream without `Ended`, so the tab reattaches with bounded backoff, while a detach or session end finishes the tab with a reason the window shell maps to saved-tab effects.
The tab terminal accepts an authenticated `mimux-client` from the composition root, which owns credential discovery.

## Capabilities for later parity

| Later terminal feature | Reusable capability and remaining client boundary |
| -- | -- |
| Quick-read | [Pure VT parsing and bounded batching](../crates/mimux-wire/src/terminal/quick_read.rs) feed [server filesystem checks and session history](../crates/mimux-application/src/terminal/quick_read.rs), which publish `TerminalRecentFiles`. The client renders a native file-opening surface; the current native byte forwarder ignores this frame. |
| Quick-upload | [FileService](../crates/mimux-wire/proto/mimux/v1/file_service.proto) owns constraints and project uploads; [streamed upload](../crates/mimux-client/src/streamed_upload.rs) supplies the client transport. Native file selection and insertion into the terminal remain client effects. |
| Session management | Catalog, ensure, deletion, persisted-tab RPCs, and snapshot streams are independent of the picker UI. |
| Shared actions and attention | [VT input encoding](../crates/mimux-wire/src/terminal/input.rs) and [attention notices](../crates/mimux-models/src/terminal_activity/notices.rs) are pure and reusable. Physical keyboard handling and terminal modes remain renderer responsibilities: mimux-gui translates [GTK input](../crates/mimux-gui/src/terminal_input.rs) into [terminal input](../crates/mimux-gui/src/tab_terminal/user_input.rs) that the engine encodes under the program's modes. |
| File and directory actions | The file service and [quick-read policy](../crates/mimux-application/src/terminal/quick_read/get_terminal_quick_read_policy.rs) own host filesystem facts and allowed paths. Native hit testing, action presentation, and scratchpad routing need explicit behavior before implementation. |
| Icons and agent integrations | Existing project metadata and activity frames provide inputs. Native icon rendering, agent hook ingestion, and tmux scratchpad operations require their own contracts; the renderer should consume their results through application capabilities. |

The [client-boundary audit](reports/MUX-0268-terminal-client-boundaries.md) explains why browser layout, touch input, picker search, and workspace tab projection remain local to the browser; the Ghostty picker and the mimux-gui palette share [session search](../crates/mimux-models/src/terminal_catalog/search.rs).
Adopting catalog rows in the browser requires resolving its documented presentation differences; sharing the session grammar does not require identical tab layouts.

## Verification boundaries

Run the required [repository gates](../AGENTS.md#verification).
[Catalog tests](../crates/mimux-server/tests/terminal_endpoints/catalog.rs), [terminal endpoint tests](../crates/mimux-server/tests/terminal_endpoints.rs), and [remote-host tests](../crates/mimux-server/tests/remote_hosts.rs) exercise real server listeners with isolated state and executable fixtures.
Pure projection and encoding tests live beside their model and wire owners.
Renderer verification uses the pinned Zig compiler, a packaged setup launched outside the checkout, and the [native control tests](../crates/mimux-infra/tests/ghostty_control.rs) on private displays and buses under the [resource isolation requirements](agents/verification.md#native-platforms).
These checks establish the current adapters' contracts; they do not validate a future fork or a physical phone.
