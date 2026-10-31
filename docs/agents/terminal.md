# Terminal feature

The browser opens a terminal stream on the shared WebTransport connection.
The server calls the application open operation to resolve a logical session under the selected tmux, zellij, or shell lifecycle.
Infrastructure supplies terminal I/O; the server owns its bridge and the browser owns mounted runtimes.

## Source owners

| Change | Source |
| -- | -- |
| Session availability and target resolution | [List sessions](../../crates/mimux-application/src/terminal/list_terminal_sessions.rs) and [open terminal](../../crates/mimux-application/src/terminal/open_terminal.rs) |
| Profile terminal choices and creation | [Catalog query](../../crates/mimux-application/src/terminal/get_terminal_catalog.rs), [pure projection](../../crates/mimux-models/src/terminal_catalog.rs), and [ensure session](../../crates/mimux-application/src/terminal/ensure_terminal_session.rs) |
| Picker, persisted tabs, and mounted sessions | [Picker](../../crates/mimux-browser/src/views/terminal/terminal_picker_view.rs), [tab reconciliation](../../crates/mimux-browser/src/views/terminal/profile_terminal_tabs.rs), and [session state](../../crates/mimux-browser/src/views/terminal/terminal_state.rs) |
| Input encoding | [VT input and action encoding](../../crates/mimux-wire/src/terminal/input.rs) |
| Browser controls, selection, touch, and renderer integration | [Terminal model](../../crates/mimux-browser/src/views/terminal/terminal_model.rs), [runtime](../../crates/mimux-browser/src/views/terminal/terminal_runtime.rs), [renderer host](../../crates/mimux-browser/src/views/terminal/terminal_session_renderer_host.rs), and [selection overlay](../../crates/mimux-browser/src/views/terminal/ui/terminal_selection_overlay.rs) |
| Handshake, frames, and reconnect | [WebTransport adapter](../../crates/mimux-server/src/webtransport/terminal.rs), [wire](../../crates/mimux-wire/src/terminal.rs), and [transport client](../../crates/mimux-transport/src/client.rs) |
| Shared browser connection and foreground events | [Streaming](../../crates/mimux-browser/src/shared/streaming.rs), [session cache](../../crates/mimux-browser/src/shared/streaming/session_cache.rs), and [foreground notifications](../../crates/mimux-browser/src/shared/foreground.rs) |
| PTY I/O, backpressure, and shutdown | [Server bridge](../../crates/mimux-server/src/stream.rs) and [PTY adapter](../../crates/mimux-infra/src/pty.rs) |
| Multiplexer and shell effects | [Shared adapter](../../crates/mimux-infra/src/multiplexer/adapter.rs), [tmux](../../crates/mimux-infra/src/tmux.rs), [zellij](../../crates/mimux-infra/src/zellij.rs), and [shell](../../crates/mimux-infra/src/shell.rs) |
| Sessions on other hosts | [Host listings](../../crates/mimux-server/src/remote_hosts.rs), [shared observation stream](../../crates/mimux-server/src/webtransport/remote_hosts.rs), [remote open](../../crates/mimux-application/src/terminal/open_remote_terminal.rs), [remote creation](../../crates/mimux-application/src/projects/create_remote_project_terminal_sessions.rs), [remote deletion](../../crates/mimux-application/src/terminal/delete_remote_terminal_session.rs), and [SSH adapter](../../crates/mimux-infra/src/ssh.rs) |
| Claude Code and Codex agents: hook decoding, state, answers, and other hosts' agents | [Agent models](../../crates/mimux-models/src/agents.rs) with their [registry](../../crates/mimux-models/src/agents/registry.rs), [answers](../../crates/mimux-models/src/agents/answer.rs), and [maker marks](../../crates/mimux-models/src/agents/harness_mark.rs), [Claude Code](../../crates/mimux-wire/src/agents/claude_hook.rs) and [Codex](../../crates/mimux-wire/src/agents/codex_hook.rs) hook decoding, the [server monitor](../../crates/mimux-server/src/agents.rs) and its [host observers](../../crates/mimux-server/src/agents/remote_hosts.rs), [CLI commands](../../crates/mimux-cli/src/agents.rs), and the [tmux](../../crates/mimux-infra/src/tmux/agent_input.rs), [SSH](../../crates/mimux-infra/src/ssh/agents.rs), and [pwf](../../crates/mimux-infra/src/pwf.rs) adapters |
| CLI terminal attachment and native desktop tabs | [Attachment](../../crates/mimux-cli/src/terminal/attach.rs), [desktop interactors](../../crates/mimux-application/src/ghostty.rs), and the [mimux-gui guide](../gui.md) |
| `mimux-gui` tab streams, reattachment, and engine thread | [Tab terminal](../../crates/mimux-gui/src/tab_terminal.rs) and its [reattachment policy](../../crates/mimux-gui/src/tab_terminal/reattachment.rs) |
| `mimux-gui` commands, one window per port, and what a launch forwards to the running window | [Invocation](../../crates/mimux-gui/src/invocation.rs), its [dispatch](../../crates/mimux-gui/src/main.rs), the [application and its actions](../../crates/mimux-gui/src/application.rs), and the [instance commands](../../crates/mimux-gui/src/instance.rs) |
| `mimux-gui` development window on a local pseudo-terminal | [Development terminal](../../crates/mimux-gui/src/dev_terminal.rs) and its [program source](../../crates/mimux-gui/src/tab_terminal/program.rs) |
| `mimux-gui` Settings tab and the settings bus | [Settings program](../../crates/mimux-gui/src/window_shell/settings_program.rs), [window tabs](../../crates/mimux-gui/src/window_shell/tabs.rs), [settings bus](../../crates/mimux-gui/src/desktop_bus.rs), its [request bounds](../../crates/mimux-gui/src/desktop/requests.rs) and [contract](../../crates/mimux-wire/src/ghostty/desktop_bus.rs), and the [CLI picker](cli.md) |
| `mimux-gui` side panels, the Agents sidebar at the window's start and the shared slot at its end, and the native Appearance panel | [Panel slot](../../crates/mimux-gui/src/window_shell/side_panel.rs), [slot view](../../crates/mimux-gui/src/side_panel_view.rs), [appearance model](../../crates/mimux-gui/src/appearance_panel.rs), [widget](../../crates/mimux-gui/src/appearance_panel_widget.rs), and [shared transactions](../../crates/mimux-gui/src/desktop/appearance/shared.rs) |
| `mimux-gui` cards that open while the pointer rests on a widget, such as a waiting agent's answers | [Hover card](../../crates/mimux-gui/src/hover_card.rs), a widget in a layer of the window rather than a popup surface, which the [session window](../../crates/mimux-gui/src/session_window.rs) lays over the Agents sidebar and the terminal; it places itself beside its anchor, never over it, and opens or closes by what the layer picks under the pointer when a delay ends, not by the order of crossing events |
| `mimux-gui` open and close motion of overlays, cards, popovers, side panels, and tabs | [Motion](../../crates/mimux-gui/src/motion.rs), its timings and stylesheet, which each surface's widget applies, the [slot view](../../crates/mimux-gui/src/side_panel_view.rs) for when the slot's width changes, and the tab row's [tab motion](../../crates/mimux-gui/src/tab_row/tab_motion.rs), [strip layout](../../crates/mimux-gui/src/tab_row/strip_layout.rs), and [strip](../../crates/mimux-gui/src/tab_row/tab_strip.rs) |
| `mimux-gui` in-process appearance editing, its choice lists, and shader preview cursor motion | [Appearance editor](../../crates/mimux-gui/src/desktop/appearance.rs), [choice lists](../../crates/mimux-gui/src/appearance_choices.rs) with [theme swatches](../../crates/mimux-wire/src/ghostty/config.rs) and the renderer's [monospace families](../../crates/mimux-terminal-renderer/src/font/discovery.rs), the [shader catalog](../../crates/mimux-models/src/ghostty/shader_catalog.rs) and [its reader](../../crates/mimux-client/src/local_server/shader_catalog.rs), and [cursor motion](../../crates/mimux-terminal-renderer/src/shadertoy/cursor_motion.rs) with the [GL area's toggle](../../crates/mimux-gui/src/terminal_surface.rs) |
| `mimux-gui` terminal drawing, render scheduling, and cursor blink | [GL area](../../crates/mimux-gui/src/terminal_surface.rs), [frame adapter](../../crates/mimux-gui/src/terminal_cells.rs), [cell building](../../crates/mimux-terminal-renderer/src/cells/mod.rs), and [OpenGL passes](../../crates/mimux-terminal-renderer/src/opengl/mod.rs) |
| `mimux-gui` kitty graphics: accepted media, placements, pixel copies, animation, and GPU textures | [Engine images](../../crates/mimux-terminal-engine/src/image.rs) and their [engine setup](../../crates/mimux-terminal-engine/src/engine.rs), the [frame adapter](../../crates/mimux-gui/src/terminal_cells.rs), the [terminal thread's animation wakeups](../../crates/mimux-gui/src/tab_terminal/terminal_thread.rs), and the renderer's [image pass](../../crates/mimux-terminal-renderer/src/opengl/images.rs) |
| `mimux-gui` saved-tab following, tab batches, close reasons, and surface retirement | [Desktop task](../../crates/mimux-gui/src/desktop.rs), [window shell](../../crates/mimux-gui/src/window_shell.rs), and its [tab inventory](../../crates/mimux-gui/src/window_shell/tabs.rs) |
| Session search for the native palette | [Search ranking](../../crates/mimux-models/src/terminal_catalog/search.rs) and [profile membership choices](../../crates/mimux-models/src/profiles/projects_draft.rs) |
| `mimux-gui` Agents sidebar, its usage line, its context rings and maker marks, its pins, its requests, and its remembered state | [Panel model](../../crates/mimux-gui/src/window_shell/agents.rs) with its [usage view](../../crates/mimux-gui/src/window_shell/agents/usage.rs), [desktop requests](../../crates/mimux-gui/src/desktop/agents.rs), the [GTK panel](../../crates/mimux-gui/src/agents_panel.rs) with its [rings](../../crates/mimux-gui/src/agent_gauge.rs) and [marks](../../crates/mimux-gui/src/harness_icon.rs), and the [window's remembered state](../../crates/mimux-gui/src/session_window_state.rs) |
| Session marks on tabs, quake rows, and phone rail tabs | [Shared rule](../../crates/mimux-models/src/agents/session_mark.rs), the GUI's [tab row entry](../../crates/mimux-gui/src/window_shell.rs) and [GTK mark](../../crates/mimux-gui/src/session_mark.rs), and the phone's [tab status](../../crates/mimux-browser/src/views/terminal/ui/terminal_tab_status.rs) |
| `mimux-gui` session palette | [Palette model](../../crates/mimux-gui/src/window_shell/palette.rs), its [session rows](../../crates/mimux-gui/src/window_shell/palette/session_rows.rs) and [profile pages](../../crates/mimux-gui/src/window_shell/palette/profile_pages.rs), [outside-profile opening](../../crates/mimux-application/src/ghostty/open_available_desktop_session.rs), the [GTK palette](../../crates/mimux-gui/src/session_palette.rs), and its [keys](../../crates/mimux-gui/src/palette_keys.rs) |
| `mimux-gui` quake window: its own sessions, bottom tab row, and session list | [Quake task](../../crates/mimux-gui/src/quake.rs), its [sessions](../../crates/mimux-gui/src/quake/sessions.rs) and [saved state](../../crates/mimux-gui/src/quake/settings.rs), the [list model](../../crates/mimux-gui/src/quake/list.rs), the [GTK list](../../crates/mimux-gui/src/quake_overlay.rs) and its [keys](../../crates/mimux-gui/src/quake_keys.rs), the shared [tab row](../../crates/mimux-gui/src/tab_row.rs), and the [window roles](../../crates/mimux-gui/src/window_role.rs) |
| Sessions outside every project, such as the quake's scratch sessions | [Start operation](../../crates/mimux-application/src/terminal/start_scratch_terminal_session.rs) and [scratch names](../../crates/mimux-models/src/terminal/scratch_session.rs) |
| `mimux-gui` status cards over stopped or disconnected tabs and the Enter key that runs their action | [Card model](../../crates/mimux-gui/src/window_shell/status_card.rs), the [window shell](../../crates/mimux-gui/src/window_shell.rs), the [GTK card](../../crates/mimux-gui/src/surface_status.rs), and the [session window's keys](../../crates/mimux-gui/src/session_window.rs) |
| `mimux-gui` Ghostty keybindings, their window actions, and configuration reload | [Keybindings](../../crates/mimux-gui/src/keybindings.rs), [terminal input](../../crates/mimux-gui/src/terminal_input.rs), the [session window's actions](../../crates/mimux-gui/src/session_window/keybindings.rs), and [configuration reload](../../crates/mimux-gui/src/config_reload.rs) |
| `mimux-gui` Ghostty configuration, content scale, font cell, and surface layout | [Terminal configuration](../../crates/mimux-gui/src/terminal_config.rs), its [user sources](../../crates/mimux-gui/src/ghostty_sources.rs), [window font](../../crates/mimux-gui/src/terminal_font.rs), [surface layout](../../crates/mimux-gui/src/surface_layout.rs), the renderer's [font grid mapping](../../crates/mimux-terminal-renderer/src/font/ghostty_config.rs), and its [content scale](../../crates/mimux-terminal-renderer/src/font/scale.rs) |

## Tab intent and navigation

Persisted project tabs express which sessions the user wants open across profiles containing the project.
A saved tab names its session's host; [Sessions on other hosts](../connections.md#sessions-on-other-hosts) describes tabs on other hosts, and this machine's deletion, push delivery, and quick-read ignore them; [activity](#activity-and-quick-read) follows them.
A saved tab stays until a user closes it or deletes its session, whether or not the session runs, so tabs outlive reboots and multiplexer or host restarts; opening the tab again starts its session under the same name.
Remote host discovery and availability belong to the server. An unreachable host retains its
last successful listing for display; only a successful current listing proves a session missing.
Clients use the [remote host snapshots](../../crates/mimux-wire/proto/mimux/v1/remote_hosts_stream.proto)
and [terminal session RPCs](../../crates/mimux-wire/proto/mimux/v1/terminal_session_service.proto)
instead of maintaining another SSH discovery loop.
The browser's [availability refresh](../../crates/mimux-browser/src/views/terminal/api/refresh_terminal_sessions.rs)
explicitly requests fresh remote observations before reading the current session snapshot.
Closing a browser tab, including Home's Close all terminal tabs action, does not delete multiplexer sessions.
A project tab's close button and a drawer session's Close tab close only that session's tab, through [the shared close](../../crates/mimux-browser/src/views/terminal/close_session_tab.rs); the project's other sessions keep theirs.
[Deleting a session](../../crates/mimux-application/src/terminal/delete_terminal_session.rs) terminates it and removes its saved project tab across profiles before replying.
An already-ended session with a saved tab can still be deleted; absence of both returns not found.
The drawer stays open while the deleted session's tab shows progress; the browser applies confirmed deletion locally and refreshes availability in the background.
Creating a session from its empty tab marks it available locally, then opens it once the tab's confirmation has shown, unless the drawer closed or the project changed meanwhile.
The active project's tab cycles through its sessions; Other sessions counts unviewed activity and failed sessions outside projects.
Project tab titles use the saved appearance setting and name the project's selected session; standalone tabs use their actual session names.
The global [tab title mode](../../crates/mimux-models/src/system_settings.rs) shapes that name with the session's program title in tab labels and Other sessions; [accessible names](../../crates/mimux-browser/src/views/terminal/terminal_model/terminal_tabs.rs) keep the session identity before any shown title.
Read [Client workspace navigation](client.md#workspace-navigation) for context, swipe, drawer, and resume behavior.

Tmux and zellij attach existing sessions by exact name and create project sessions in the project directory.
[Project session indexes](../../crates/mimux-models/src/project/session_index.rs) own the session grammar `<base>(-<index>)?` and resolve collisions in favor of another project's canonical name.
Projects have no session cap.
Session chips and the native session palette list the indexed sessions that run or have a saved tab, push targets list them from the live multiplexer, shell targets resolve any requested index, and creation offers the lowest index that neither runs nor has a saved tab.
[SessionName](../../crates/mimux-models/src/terminal/session_name.rs) rejects noncanonical identities; use its explicit consuming normalization only to create a new name.
[Activity identities](../../crates/mimux-models/src/terminal_activity.rs) own the activity protocol's narrower name limit.
[Project selections](../../crates/mimux-models/src/project/session_selection.rs) require distinct identities before checking current project ownership.
Mimux sets the attached tmux window's `window-size` to `smallest` so simultaneous
phone and desktop input cannot alternate its dimensions. This affects that
window, not the global tmux configuration: its program fits the smallest client
showing the session, the desktop regains space once the phone stops showing it,
and input focus does not change the shared geometry.
A browser stream reports whether the page shows its session: the page is visible, the terminal section is open, and the session is the active tab.
A hidden attachment carries tmux's `ignore-size` client flag from its hello or a later visibility frame, so other clients size the shared window; showing it clears the flag on the same stream.
Zellij and shell lifecycles ignore visibility.
The attachment declares tmux's `sync` client feature, so tmux brackets its redraws with synchronized output.
[Server startup](../../crates/mimux-infra/src/multiplexer/server_start.rs) uses a systemd user scope in `agents.slice` on Linux so multiplexer servers outlive the Mimux service, remain running when a child process is OOM-killed, and yield CPU and memory to the desktop under the slice's limits.
Zellij lists running sessions only, preserves the user's configuration and keybindings, and deletes saved state when deleting a session.

## Stream and resume contracts

Use [Server process](backend.md#server-process) for cancellation, bounded work, and teardown.
[Stream limits](../../crates/mimux-server/src/stream/limits.rs), [transport limits](../../crates/mimux-transport/src/limits.rs), and wire types own capacities and timings.

A slow peer backpressures the PTY instead of ending the stream; resume acknowledgements take priority over queued output.
Detached direct shells keep draining their PTY.
An attachment that falls behind its bounded queue ends without `Ended`, and reconnect replays detached output.
A session on another host ends without `Ended` when [its `ssh`](../../crates/mimux-infra/src/ssh.rs) loses the host, so clients reattach; detaching or the session ending announces `Ended`.
Terminal and subscription frames use reliable streams; terminal bytes require ordered delivery, and a resume probe must test their stream.
QUIC keep-alive and idle timeout detect vanished peers; a lost connection ends its streams without application heartbeats.

A [`mimux-gui` tab terminal](../../crates/mimux-gui/src/tab_terminal.rs) starts its engine with the configuration's [terminal defaults](../../crates/mimux-gui/src/terminal_cells.rs), applies new defaults and input settings when the configuration reloads, reattaches after any loss without `Ended`, resets its engine to those defaults for a fresh stream, and discards input typed while disconnected.
Keybindings resolve on the GTK thread; a `performable:` binding whose only remaining actions run on the terminal thread, such as a copy that needs a selection, hands that thread its keys to send when no action performs.
`Ended`, a rejection, or closing the tab ends it with a typed reason; its engine thread drops the engine only after the stream task stops.
It sends visibility from the tab's real visibility and resizes only from a shown surface's layout.
The hidden `mimux-gui dev-terminal` window, which the [oracle benchmarks](verification.md#benchmarks) launch, feeds the same engine thread and GL area from a program leading its own session on a local pseudo-terminal; the window closes when the program exits, and closing it hangs the session up and kills what outlives a grace period.
The Settings tab runs the settings picker through the same program source as a window-local tab outside the desktop's tab inventory, since the desktop closes picker-keyed tabs whenever a session opens; a program's last output reaches its terminal before the tab reports how it exited.
The Appearance panel opens in the terminal's right-side slot; closing it reverts its draft.
The quake offers Appearance alone, and its `open_config` toggles it, since it has no Settings tab. [The panel model](../../crates/mimux-gui/src/appearance_panel.rs) owns drafts, request ordering, unsaved marks, and shader selection; [the widget](../../crates/mimux-gui/src/appearance_panel_widget.rs) owns GTK focus and debounce scheduling. [Port-scoped transactions](../../crates/mimux-gui/src/desktop/appearance/shared.rs) serialize both processes and the settings bus without holding the filesystem lock across RPCs; a picker's preview lease expires unless the picker renews it, and an editor's is held until it saves or reverts.
Profile saves preserve current appearance, and appearance saves preserve the remembered profile.
The [`mimux-gui` window shell](../../crates/mimux-gui/src/window_shell.rs) validates a whole tab batch, counting surfaces still retiring, before changing any tab.
Closing a tab closes its terminal at once and keeps its surface until both workers stop; notices from retired tabs are ignored.
The desktop's picker tab is the [session palette](../../crates/mimux-gui/src/window_shell/palette.rs): while it is selected, the window keeps showing the tab selected before it, dimmed and still visible to the server, and selecting a session tab closes the picker.
The palette reads the catalog the desktop task publishes and the window's own tabs; it switches and closes tabs in the shell and sends the desktop one request at a time, whose reply arrives after the catalog it changed.
A window draws every tab through [one GL area](../../crates/mimux-gui/src/terminal_surface.rs) and owns the GPU objects, which the area creates when it realizes and frees when it unrealizes, with its context current, as [the OpenGL passes](../../crates/mimux-terminal-renderer/src/opengl/mod.rs) require.
The window also owns one [font grid and cell builder](../../crates/mimux-gui/src/terminal_font.rs) on the GTK thread, resized when the surface's content scale changes the font's resolution.
Each tab keeps only CPU-side cells, rebuilt from its frame's damaged rows before the area draws it and released once the shell stops listing the tab, after its workers stopped.
libghostty-vt's render dirtiness covers cells only, so [the engine](../../crates/mimux-terminal-engine/src/engine.rs) publishes a cursor that moved over unchanged cells as a frame without damaged rows, which redraws only the cursor.
The area renders the shown tab at most once per drawn frame however fast its terminal publishes, and never rebuilds hidden tabs, whose frames accumulate damage until shown.
Lists and lines that update while the pointer can rest on them, such as the session palette's rows and the Agents sidebar's rows and usage line, keep their widgets and update them in place, since a rebuilt widget drops its hover, tooltip, and popovers.
A user close removes the saved tab, a detach or session end keeps it stopped, a desktop close reports nothing, and window teardown reports no closes.

Foreground recovery applies to the active terminal generation; inactive sessions defer it until activation but keep retrying closed streams while the page is visible.
A terminal resume probe's nonce acknowledgement retains the stream and renderer; its bounded deadline opens a replacement when no reply arrives.
The foreground deadline includes the probe, HTTP bootstrap, WebTransport readiness, and terminal handshake; subsequent attempts use the ordinary retry budget.
An unanswered opening retires the shared transport only if no stream has received a response since that attempt started.
Retiring a generation cancels its bootstrap and closes its transport; obsolete callbacks cannot clear its replacement.
Activity streams reopen on resume through their `ResumeStrategy`, and saved-tab subscriptions restart with a bounded initial response.
The application coordinates visibility, persisted page return, and online events; background terminal retry timers and saved-tab retries pause until the page returns.
Foreground return restarts exhausted transient retries while preserving server rejections and direct-shell reconnect policy.
The browser retains bounded input during the probe and releases it after acknowledgement or a replacement handshake.
A fresh multiplexer stream resets the renderer through its write queue, so output queued from the previous stream cannot reach the replacement; keep generation checks so obsolete runtimes cannot update it.

## Renderer sizing and repaint

Browser terminals use xterm's built-in DOM renderer.
Every session shares the terminal viewport, so [the visible renderer](../../crates/mimux-browser/src/views/terminal/terminal_runtime/terminal_session_runtime.rs) publishes its fitted grid per font size.
A hidden session attaches at that grid, so switching tabs does not resize the program.
[The browser remembers the grid](../../crates/mimux-browser/src/views/terminal/terminal_grid.rs) across launches, so sessions restored behind Home connect without waiting for a terminal to be shown; with no grid for the font size, a hidden session attaches at the renderer default.
A hidden session keeps its size until activation, which fits it and sends any change.
[The xterm adapter](../../crates/mimux-browser/src/views/terminal/terminal_runtime/terminal_renderer/xterm_renderer.rs) opens xterm at its first fit with layout, because a hidden host measures glyphs as zero-width.
While the software keyboard is shown, fits keep the row count and refit only columns as long as [the cursor block](../../crates/mimux-browser/src/views/terminal/terminal_model/terminal_cursor_block.rs) fits above the keyboard, so keyboard toggles do not resize agents or shells.
[The renderer host stylesheet](../../crates/mimux-browser/src/views/terminal/terminal_session_renderer_host.scss) shifts a grid taller than its host so that block ends at the host's bottom edge; closing the keyboard reveals the covered rows.
A session whose block outgrows the covered host fills it until the keyboard hides, so full-screen programs such as editors lay out for the visible rows.
The server receives renderer dimensions only after a resize burst settles.
After a handshake or a sent resize, the renderer holds its repaint with synchronized output until output goes quiet, its deadline passes, or the user types.

## Activity and quick-read

[The activity monitor](../../crates/mimux-server/src/terminal_activity.rs) owns subscriptions and tmux monitoring.
Attention versions advance only for a bell outside escape strings, an OSC 9 or OSC 777 `notify` request, or a sufficiently long non-shell command returning to its shell or closing.
Title terminators, numeric OSC progress commands, and ordinary output do not request attention.
[Output observation](../../crates/mimux-infra/src/tmux/output.rs) handles control-mode bytes and tmux passthrough; [foreground tracking](../../crates/mimux-server/src/terminal_activity/attention.rs) uses periodic pane scans.
A failed tmux listing means no sessions only when [the default server socket](../../crates/mimux-infra/src/tmux/server_socket.rs) has no server; other failures leave activity unavailable.
Operational status and the session picker propagate inspection failures instead of reporting an empty session list.
Each scan also reports the title of the pane each session displays, ignoring tmux's host-name default; [activity inspection](../../crates/mimux-application/src/terminal/inspect_terminal_activity.rs) names an untitled pane after its foreground process.
Activity frames carry these titles, so a title change resends the snapshot.
An observed pane that sets its title triggers a rescan at the next publish instead of waiting for the periodic scan.
Shell and zellij lifecycles do not supply activity monitoring or push.
[Terminal notifications](../terminal-notifications.md) describes sender configuration.

Clients name sessions on configured hosts in [the activity stream's](../../crates/mimux-wire/proto/mimux/v1/terminal_activity_stream.proto) remote fields, so peers that predate them exchange only this machine's sessions.
[Remote activity](../../crates/mimux-server/src/terminal_activity/remote_hosts.rs) scans each subscribed host whose latest listing succeeded in its own task, backing off while scans fail, and rescans a host soon after an observed title change.
Snapshots report the subscribed sessions that their host's latest successful scan lists, with titles and attention like this machine's, while this machine's scan succeeds.
Their observers run the same control client through [their own `ssh` connections](../../crates/mimux-infra/src/ssh/tmux_activity.rs) and retry with backoff after failing; scans share a connection the user's SSH configuration keeps.
Push delivery covers this machine's sessions.

[Browser activity](../../crates/mimux-browser/src/views/terminal/terminal_activity.rs) tracks viewed sessions.
[Shared notice decisions](../../crates/mimux-models/src/terminal_activity/notices.rs) baseline initial observations and generation changes rather than treating them as new attention.

[Push targets](../../crates/mimux-application/src/push_notifications/list_push_targets.rs) require a registered device subscription and exclude paused projects.
Project settings can follow the device, enable, or disable delivery; the monitor reloads targets after committed project and subscription changes, including with no connected client.
[The push gate](../../crates/mimux-server/src/terminal_activity/push_gate.rs) admits one push per session per unviewed stretch; viewing from any client clears outstanding attention and suppresses delivery.
[Delivery](../../crates/mimux-application/src/push_notifications/send_attention_push.rs) and [the adapter](../../crates/mimux-infra/src/web_push.rs) use the server's VAPID key and forget dead subscriptions on 404 or 410.
Push payloads carry project/session identity and attention text; browser activity frames carry versions only.
[Device registration](../../crates/mimux-browser/src/views/settings/push_device.rs) and [the service worker](../../crates/mimux-browser/pwa/sw.js) own subscription and nondeclarative browser delivery.

[Quick-read decoding](../../crates/mimux-wire/src/terminal/quick_read.rs) owns incremental VT parsing and bounded candidate batches without I/O or runtime dependencies.
[Quick-read operations](../../crates/mimux-application/src/terminal/quick_read.rs) resolve and retain file candidates per logical session; [the worker](../../crates/mimux-server/src/recent_files.rs) owns scheduling and delivery.
Detection uses terminal bytes for every lifecycle.
Relative paths need the current pane or shell directory; absolute and home-relative paths need no directory lookup.
Coalesce a bounded batch of distinct candidates and perform at most one directory lookup per batch, with none while idle.

[ProjectQuickReadPolicy](../../crates/mimux-models/src/project/quick_read.rs) owns modes, extension matching, and defaults independently of profiles and Files filters.
Resolve it from committed project state on terminal open and catalog changes.
Keep database reads off PTY ingestion, filter before directory/filesystem lookups, and prune disallowed history when policy changes.
Recording rechecks the shared policy so in-flight work cannot restore excluded paths.
[Quick-read UI](../../crates/mimux-browser/src/views/terminal/ui/terminal_quick_read.rs) uses [shared Files reads](files.md).
[Terminal path resolution](../../crates/mimux-application/src/terminal/resolve_terminal_path.rs) takes a row's cells and a cell, picks the [token under it](../../crates/mimux-models/src/terminal/path_token.rs) with quick-read's delimiters, and resolves it on the session's machine, relative paths from the directory of the tmux pane drawn at that cell; files must pass the session's policy and folders resolve unless the project disables quick-read.
A configured host's own Mimux resolves its sessions' paths through [the relay](files.md#browsing-and-uploads).
mimux-gui ignores recent-file snapshots and offers paths through resolution instead: [its path hover](../../crates/mimux-gui/src/path_hover.rs) reads the pointer's row from the shown frame, asks once per token while Ctrl is held, and opens only a confirmed token still under the pointer, which [the main window's hover](../../crates/mimux-gui/src/terminal_path_hover.rs) marks and keeps from the terminal; the quake has none.
[Its file viewer](../../crates/mimux-gui/src/file_viewer.rs) owns what [the card](../../crates/mimux-gui/src/file_viewer_card.rs) shows, a file or [a folder's tree](../../crates/mimux-gui/src/folder_tree.rs), and retires reads and listings once another path, file, or tab replaces theirs or the card closes; [session files](../../crates/mimux-gui/src/session_files.rs) resolve, read, and list on the session's machine.

## Agent status

Claude Code's hooks and status line run `mimux agents report`, which decodes their input and reports one event for the agent in its tmux pane; the [MUX-0290 spec](../planning/specs/MUX-0290-agent-status.md) maps hook events to states, and `mimux agents install` registers the hooks in a Claude home.
Codex's hooks run `mimux agents report --codex`, which reports the event and then the context use and title Codex records for the conversation; agentctl owns their wiring in `~/.codex/hooks.json`.
Codex runs hooks inside its shared app-server daemon, whose environment is wherever the daemon started, so [the Codex client match](../../crates/mimux-cli/src/agents/codex_client.rs) takes the pane and pwf tasks from the Codex client process that shows the conversation, and reports nothing for a `codex exec` run or a client it cannot tell apart.
Reports outside tmux, from another tmux server, or while the server is down change nothing, and the command still exits successfully so hooks never fail the agent.
A status line run also reports its account's plan usage, in tmux or not, as [Claude and Codex usage](backend.md#claude-and-codex-usage) describes.
The [registry](../../crates/mimux-models/src/agents/registry.rs) folds reports in report order, keeps one agent per pane, and owns the bounds; the server keeps it in memory and forgets an agent on `SessionEnd`, when its pane closes, or when the pane returns to a shell.
Pane inspections name each agent's session; agents appear to clients once named.
Answers name the activity revision they answer and type the dialog's keys into the agent's pane; an answer to another host's agent runs `mimux agents answer` there. Answers type Claude Code's keys, so a Codex agent refuses them and clients offer only its session.
Entering waiting or failure, or a turn ending answered with no subagent left running, advances the session's attention through its activity worker, so pushes keep the [one-push gate](#activity-and-quick-read); an aborted turn advances nothing.
Another host raises its agents' attention on its own sessions; this machine's server advances the attention of its tabs of those sessions when an observed agent's activity revision moves into the same states.
Each client marks a session's tabs by [the shared rule](../../crates/mimux-models/src/agents/session_mark.rs): an agent that needs the owner, then a failed turn, then a finished one with pending attention, and the plain attention dot only for sessions without agents.
Each server observes every configured host's agents through one `ssh <host> mimux agents watch`, which streams that host's own agents as length-prefixed `WatchAgentsResponse` frames until its input closes; an unreachable host's agents are unknown rather than last known.
Linked tasks come from `PWF_SESSION`; the agent's server resolves their title and status with `pwf`, and `GetAgentTask` reads a task's body and file from this machine's `pwf`.

## Touch selection

Holding a cell begins a selection with haptic feedback, and dragging before release extends it.
While selecting, every touch grabs the visible endpoint nearest its start and keeps the finger's offset from it, so taps and small corrections never dismiss the selection or focus the keyboard.
The selection overlay marks both endpoints and places its actions beside the selection inside the terminal viewport, so the keybar and software keyboard cannot cover them.
Only Cancel, the keybar's Escape, and a completed copy end selection mode; Escape is not sent to the program while selecting.
When xterm drops its selection, such as on input or a row-count resize, [the selection interaction](../../crates/mimux-browser/src/views/terminal/ui/terminal_selection_interaction.rs) selects xterm's last range again.

## Shared terminal actions

[Action editing](../../crates/mimux-browser/src/views/terminal/ui/action_form.rs), [updating](../../crates/mimux-application/src/terminal_actions/update_terminal_action.rs), and [presentation](../../crates/mimux-browser/src/views/terminal/terminal_actions.rs) are shared by palettes, keybars, catalogs, and pickers.
Built-in behavior is fixed; appearance and placement are editable across profiles and devices.
Updates include the observed configuration to reject stale edits.
Absent appearance uses defaults; an explicit empty label displays only the icon while preserving an accessible name.
Reset restores defaults through the same update operation.
[Key combination keys](../../crates/mimux-models/src/terminal_action.rs) own which modifiers each key accepts; [the shared input encoder](../../crates/mimux-wire/src/terminal/input.rs) sends a modified sequence for exactly those, and [the picker](../../crates/mimux-browser/src/shared/ui/key_combination_picker.rs) offers only them.
The input encoder has no renderer or gRPC dependency; browser control timing and direction mapping stay in [browser input controls](../../crates/mimux-browser/src/views/terminal/terminal_model/terminal_input.rs).
[Workspace navigation](../../crates/mimux-browser/src/views/terminal/terminal_navigation.rs) shares project and session stepping across built-in actions and floating joysticks.
Project actions select adjacent open tabs; session actions stay within the current project, and both stop at their ends.

[The schema](../../crates/mimux-infra/schema.sql) owns action definitions, placements, menu graphs, and foreign keys.
Deferred constraints require exactly one definition matching each action kind at commit.
Placements reference shared action IDs; editing a definition affects every use.

## Layouts and floating controls

[Layout state](../../crates/mimux-browser/src/views/terminal/terminal_layouts.rs) and [the workspace](../../crates/mimux-browser/src/views/terminal/terminal_layouts/layout_workspace.rs) own contextual editing.
Profile and project dialogs select or create a layout without leaving the parent draft; saving the parent assigns it.
The named setup chooser changes only the selected layout's keybar, menu, or controls reference.
Visited setup editors retain drafts and scroll positions; Save applies to the visible setup, and leaving checks every retained draft.
Shared-action dialogs save their definition independently of the surrounding arrangement.
The directly addressable layout workspace manages the library and application fallback; its star changes that fallback immediately.

Runtime layout resolution uses the project override, then active profile default, then required application fallback.
A project override applies in every profile; standalone terminals inherit the active profile default.
[Layout deletion](../../crates/mimux-application/src/terminal_layouts/delete_terminal_layout.rs) clears nondefault project/profile references and invalidates both catalogs.
Referenced menus, keybars, controls, and the fallback cannot be deleted.
Editing a shared setup affects every referencing layout; profile creation/deletion does not create/remove setups.

[The controls model](../../crates/mimux-models/src/terminal_controls.rs) owns membership limits, reference frames, footprints, snapping, collision rejection, and viewport projection.
[The client](../../crates/mimux-browser/src/views/terminal/terminal_controls.rs) dispatches shared actions and selects the keyboard variant from viewport tracking.
Runtime and editor use the same projection, keeping edge placements at their edges and overflow reachable independently of the command-menu widget.
Runtime resize must not alter saved coordinates.
Project and session navigation widgets use the [shared joystick](../../crates/mimux-browser/src/shared/ui/joystick.rs) on its horizontal axis; keyboard arrows retain both axes.
Each joystick gesture owns its animation loop; a rapid restart must retire the previous loop before it can emit again.

[The editor](../../crates/mimux-browser/src/views/terminal/terminal_layouts/controls.rs) keeps separate hidden/shown keyboard membership and coordinates, saved atomically with revision checks.
Restore positions changes only the active draft variant and preserves actions.
Measure the terminal area with shared safe-area, tab, and keybar [tokens](../../crates/mimux-browser/src/app/styles/tokens.scss) independently of editor panels.
Full-size and fitted previews share logical coordinates; keyboard calibration uses settled VisualViewport insets and stores reference frames on Save.
Keep command-menu and quick-read surfaces mounted independently of movable triggers so keyboard changes do not dismiss content.

## Verification

Use `just test -p mimux-application terminal::` for application feedback.
[Terminal endpoints](../../crates/mimux-server/tests/terminal_endpoints.rs), [activity](../../crates/mimux-server/tests/terminal_activity.rs), [agents](../../crates/mimux-server/tests/agents.rs), and [tab persistence](../../crates/mimux-server/tests/profile_terminal_tabs_persistence.rs) verify server contracts.
[Tab terminal tests](../../crates/mimux-gui-tests/tests/tab_terminal.rs) drive `mimux-gui` attachments against a real server with stub tmux and SSH, including restarts and lost hosts; the harness package builds the server binary because Cargo exposes only a package's own binaries to its tests.
[Desktop tests](../../crates/mimux-gui-tests/tests/desktop.rs) drive the desktop task and a headless window shell through restore, user closes, profile switches, session ends, window teardown, and server restarts; [palette tests](../../crates/mimux-gui-tests/tests/palette.rs) drive the palette's starts, switches, closes, kills, outside-profile opening, membership saves, and offline host offers through [the shared fixture](../../crates/mimux-gui-tests/tests/support/desktop.rs); [quake tests](../../crates/mimux-gui-tests/tests/quake.rs) drive the quake task's scratch sessions, list, picker, and relaunch through the same fixture, leaving saved tabs alone; [appearance tests](../../crates/mimux-gui-tests/tests/appearance.rs) drive the in-process appearance editor's previews, save, revert, and release through it.
Follow [Verification](verification.md) for browser interaction and rendering checks.
