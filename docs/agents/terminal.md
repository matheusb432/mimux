# Terminal feature

The browser opens a terminal stream on the shared WebTransport connection.
The server calls the application open operation to resolve a logical session under the selected tmux, zellij, or shell lifecycle.
Infrastructure supplies terminal I/O; the server owns its bridge and the browser owns mounted runtimes.

## Source owners

| Change | Source |
| -- | -- |
| Session availability and target resolution | [List sessions](../../crates/mimux-application/src/terminal/list_terminal_sessions.rs) and [open terminal](../../crates/mimux-application/src/terminal/open_terminal.rs) |
| Profile terminal choices and creation | [Catalog query](../../crates/mimux-application/src/terminal/get_terminal_catalog.rs), [pure projection](../../crates/mimux-models/src/terminal_catalog.rs), and [ensure session](../../crates/mimux-application/src/terminal/ensure_terminal_session.rs) |
| Saved tab order | [Open](../../crates/mimux-application/src/profile_terminal_tabs/open_profile_terminal_tab.rs), [reorder](../../crates/mimux-application/src/profile_terminal_tabs/reorder_project_terminal_tabs.rs), and [stored order](../../crates/mimux-application/src/profile_terminal_tabs/persistence.rs) operations, [the tab RPCs](../../crates/mimux-wire/proto/mimux/v1/profile_terminal_tab_service.proto), and [the native desktop's moves](../../crates/mimux-application/src/ghostty/move_desktop_tabs.rs) |
| Picker, persisted tabs, and mounted sessions | [Picker](../../crates/mimux-browser/src/views/terminal/terminal_picker_view.rs), [tab reconciliation](../../crates/mimux-browser/src/views/terminal/profile_terminal_tabs.rs), and [session state](../../crates/mimux-browser/src/views/terminal/terminal_state.rs) |
| Input encoding | [VT input and action encoding](../../crates/mimux-wire/src/terminal/input.rs) |
| Browser controls, selection, touch, and renderer integration | [Terminal model](../../crates/mimux-browser/src/views/terminal/terminal_model.rs), [runtime](../../crates/mimux-browser/src/views/terminal/terminal_runtime.rs), [renderer host](../../crates/mimux-browser/src/views/terminal/terminal_session_renderer_host.rs), [selection overlay](../../crates/mimux-browser/src/views/terminal/ui/terminal_selection_overlay.rs), [path selection](../../crates/mimux-browser/src/views/terminal/ui/terminal_path_selection.rs), and [path viewer](../../crates/mimux-browser/src/views/terminal/ui/terminal_path_viewer.rs) |
| Handshake, frames, and reconnect | [WebTransport adapter](../../crates/mimux-server/src/webtransport/terminal.rs), [wire](../../crates/mimux-wire/src/terminal.rs), and [transport client](../../crates/mimux-transport/src/client.rs) |
| Shared browser connection and foreground events | [Streaming](../../crates/mimux-browser/src/shared/streaming.rs), [session cache](../../crates/mimux-browser/src/shared/streaming/session_cache.rs), and [foreground notifications](../../crates/mimux-browser/src/shared/foreground.rs) |
| PTY I/O, backpressure, and shutdown | [Server bridge](../../crates/mimux-server/src/stream.rs) and [PTY adapter](../../crates/mimux-infra/src/pty.rs) |
| Multiplexer and shell effects | [Shared adapter](../../crates/mimux-infra/src/multiplexer/adapter.rs), [tmux](../../crates/mimux-infra/src/tmux.rs), [zellij](../../crates/mimux-infra/src/zellij.rs), and [shell](../../crates/mimux-infra/src/shell.rs) |
| Sessions on other hosts | [Host listings](../../crates/mimux-server/src/remote_hosts.rs), [shared observation stream](../../crates/mimux-server/src/webtransport/remote_hosts.rs), [remote open](../../crates/mimux-application/src/terminal/open_remote_terminal.rs), [remote creation](../../crates/mimux-application/src/projects/create_remote_project_terminal_sessions.rs), [remote deletion](../../crates/mimux-application/src/terminal/delete_remote_terminal_session.rs), and [SSH adapter](../../crates/mimux-infra/src/ssh.rs) |
| Claude Code and Codex agents: hook decoding, state, answers, and other hosts' agents | [Agent models](../../crates/mimux-models/src/agents.rs) with their [registry](../../crates/mimux-models/src/agents/registry.rs), [answers](../../crates/mimux-models/src/agents/answer.rs), and [maker marks](../../crates/mimux-models/src/agents/harness_mark.rs), [Claude Code](../../crates/mimux-wire/src/agents/claude_hook.rs) and [Codex](../../crates/mimux-wire/src/agents/codex_hook.rs) hook decoding, the [server monitor](../../crates/mimux-server/src/agents.rs) and its [host observers](../../crates/mimux-server/src/agents/remote_hosts.rs), [thread replication](../../crates/mimux-server/src/agents/thread_sync.rs), and [thread view](../../crates/mimux-server/src/agents/threads.rs), [CLI commands](../../crates/mimux-cli/src/agents.rs) and their [thread verbs](../../crates/mimux-cli/src/agents/threads.rs), and the [tmux](../../crates/mimux-infra/src/tmux/agent_input.rs), [SSH](../../crates/mimux-infra/src/ssh/agents.rs), [pwf](../../crates/mimux-infra/src/pwf.rs), and [process record](../../crates/mimux-infra/src/agent_processes.rs) adapters |
| CLI terminal attachment and native desktop tabs | [Attachment](../../crates/mimux-cli/src/terminal/attach.rs), [desktop interactors](../../crates/mimux-application/src/ghostty.rs), and the [mimux-gui guide](../gui.md) |
| `mimux-gui` tab streams, reattachment, and engine thread | [Tab terminal](../../crates/mimux-gui/src/tab_terminal.rs) and its [reattachment policy](../../crates/mimux-gui/src/tab_terminal/reattachment.rs) |
| Native launch, configuration, rendering, panels, and controls | [GUI guide](../gui.md), [client architecture](../terminal-client-architecture.md), and [crate ownership](architecture.md) |
| Session search and marks | [Search ranking](../../crates/mimux-models/src/terminal_catalog/search.rs) and [shared session mark](../../crates/mimux-models/src/agents/session_mark.rs) |
| Sessions outside projects | [Start operation](../../crates/mimux-application/src/terminal/start_scratch_terminal_session.rs) and [scratch names](../../crates/mimux-models/src/terminal/scratch_session.rs) |
| pwf tasks and the choices of `pwf session`, for clients that start agents on tasks, and the tasks they add from shorthand | [Task models](../../crates/mimux-models/src/task_tracker.rs) and [session options](../../crates/mimux-models/src/task_session/options.rs), the [list](../../crates/mimux-application/src/task_tracker/list_tracked_tasks.rs), [options](../../crates/mimux-application/src/task_tracker/get_task_session_options.rs), [add](../../crates/mimux-application/src/task_tracker/add_tracked_task.rs), and [draft](../../crates/mimux-application/src/task_tracker/draft_tracked_task.rs) operations, [the service](../../crates/mimux-wire/proto/mimux/v1/task_tracker_service.proto) and its [endpoints](../../crates/mimux-server/src/grpc/task_tracker.rs), and the [pwf adapter](../../crates/mimux-infra/src/pwf.rs), whose contract [Backend](backend.md#pwf-tasks) describes |
| Listing, reading, typing into, and running commands in tmux panes | [Pane models](../../crates/mimux-models/src/terminal/pane.rs) and [input](../../crates/mimux-models/src/terminal/pane_input.rs), the [list](../../crates/mimux-application/src/terminal/list_terminal_panes.rs), [capture](../../crates/mimux-application/src/terminal/capture_terminal_session.rs), [send](../../crates/mimux-application/src/terminal/send_terminal_input.rs), and [run](../../crates/mimux-application/src/terminal/run_terminal_command.rs) operations, the [tmux adapter](../../crates/mimux-infra/src/tmux/panes.rs), [endpoints](../../crates/mimux-server/src/grpc/terminal_sessions/panes.rs), and [CLI commands](../../crates/mimux-cli/src/terminal/panes.rs) |

## Tab intent and navigation

Persisted project tabs express which sessions the user wants open across profiles containing the project.
A saved tab names its session's host; [Sessions on other hosts](../connections.md#sessions-on-other-hosts) describes tabs on other hosts, and this machine's deletion, push delivery, and quick-read ignore them; [activity](#activity-and-quick-read) follows them.
A saved tab stays until a user closes it or deletes its session, whether or not the session runs, so tabs outlive reboots and multiplexer or host restarts; opening the tab again starts its session under the same name.
A project's saved tabs keep one stored order, which every profile showing the project shares; the saved-tabs stream lists a profile's tabs by its project order, then each project's stored order.
The browser's session chips, drawer, and session steps list a project's sessions with saved tabs in that order, then its other sessions in [index order](../../crates/mimux-browser/src/views/terminal/terminal_model/project_sessions.rs), this machine's before other hosts'; the drawer places the session it can start next by index among this machine's sessions without saved tabs.
Opening a tab puts it after its project's other tabs, or right after the tab the request names to insert after while that tab is still one of the project's; opening a saved tab keeps its place.
`ReorderProjectTerminalTabs` replaces a project's whole order, given every saved tab of the project and the order the client observed from the stream; when the stored tabs or their order differ, it fails with a tab order conflict and changes nothing.
Opening, closing, and reordering re-send the saved-tabs stream of every profile.
The native desktop saves a dropped tab with `ReorderProjectTerminalTabs`, observing the project's tabs as the stream last delivered them, tabs on hosts it does not list included, which keep their places; a dropped run saves its project's new place beside its neighbor through `UpdateProfile`, observing the profile's projects as the catalog last listed them, so projects without tabs keep their relative order.
It shows the moved order until the stream confirms it, and on a failed save, a conflict included, it returns to the stream's last order and the window says why.
A new session from a tab's menu opens right after that tab, in the window at once and on the server through the open's anchor.
Remote host discovery and availability belong to the server.
An unreachable host retains its last successful listing; a successful current listing proves a session missing and enables creation offers.
Keep saved and open remote tabs through outages; [remote host connections](../../crates/mimux-models/src/terminal/remote_host.rs) own last-seen times and notice policy.
Clients consume [remote snapshots](../../crates/mimux-wire/proto/mimux/v1/remote_hosts_stream.proto) and [session RPCs](../../crates/mimux-wire/proto/mimux/v1/terminal_session_service.proto) rather than another SSH discovery loop.
[Browser refresh](../../crates/mimux-browser/src/views/terminal/api/refresh_terminal_sessions.rs) requests fresh observations before reading the session snapshot.
It follows snapshots while visible and refreshes on foreground; [Sessions on other hosts](../connections.md#sessions-on-other-hosts) owns outage presentation.
Closing a browser tab, including Home's Close all terminal tabs action, does not delete multiplexer sessions.
A project tab's close button and a drawer session's Close tab close only that session's tab, through [the shared close](../../crates/mimux-browser/src/views/terminal/close_session_tab.rs); the project's other sessions keep theirs.
[Deleting a session](../../crates/mimux-application/src/terminal/delete_terminal_session.rs) terminates it and removes its saved project tab across profiles before replying.
An already-ended session with a saved tab can still be deleted; absence of both returns not found.
The drawer stays open while the deleted session's tab shows progress; the browser applies confirmed deletion locally and refreshes availability in the background.
Creating a session from its empty tab marks it available locally, then opens it once the tab's confirmation has shown, unless the drawer closed or the project changed meanwhile.
The active project's tab cycles through its sessions; Other sessions counts unviewed activity and failed sessions outside projects.
Project tab titles use the saved appearance setting and name the project's selected session; standalone tabs use their actual session names.
The global [tab title mode](../../crates/mimux-models/src/system_settings.rs) shapes that name with the session's program title in tab labels and Other sessions; [accessible names](../../crates/mimux-browser/src/views/terminal/terminal_model/terminal_tabs.rs) keep the session identity before any shown title.
The browser draws the program titles it shows with [text presentation](../../crates/mimux-browser/src/shared/text_presentation.rs), so a glyph such as Claude Code's `✳` stays a text glyph on iOS, as in mimux-gui.
Read [Client workspace navigation](client.md#workspace-navigation) for context, swipe, drawer, and resume behavior.

Tmux and zellij attach existing sessions by exact name and create project sessions in the project directory.
[Project session indexes](../../crates/mimux-models/src/project/session_index.rs) own the session grammar `<base>(-<index>)?` and resolve collisions in favor of another project's canonical name.
Projects have no session cap.
Session chips and the native session palette list the indexed sessions that run or have a saved tab, push targets list them from the live multiplexer, shell targets resolve any requested index, and creation offers the lowest index that neither runs nor has a saved tab.
[SessionName](../../crates/mimux-models/src/terminal/session_name.rs) rejects noncanonical identities; use its explicit consuming normalization only to create a new name.
[Activity identities](../../crates/mimux-models/src/terminal_activity.rs) own the activity protocol's narrower name limit.
[Project selections](../../crates/mimux-models/src/project/session_selection.rs) require distinct identities before checking current project ownership.
Mimux sets the attached tmux window's `window-size` to `smallest` so phone and desktop input cannot alternate dimensions.
This affects that window's configuration: the program fits its smallest visible client, the desktop regains space once the phone stops showing it, and focus does not change geometry.
A browser stream reports whether the page shows its session: the page is visible, the terminal section is open, and the session is the active tab.
A hidden attachment carries tmux's `ignore-size` client flag from its hello or a later visibility frame, so other clients size the shared window; showing it clears the flag on the same stream.
[The stream bridge](../../crates/mimux-server/src/stream.rs) applies visibility frames off its loop, the latest replacing one not yet applied, so a slow change holds back neither input nor output.
An attachment on another host flags its tmux client there: [its readiness marker](../../crates/mimux-infra/src/ssh/attachment.rs) names the terminal the client attaches on, and [the client's visibility](../../crates/mimux-infra/src/ssh/client_visibility.rs) runs a bounded `tmux refresh-client` through `ssh` on a connection the user's SSH configuration shares.
Zellij and shell lifecycles ignore visibility.
The attachment declares tmux's `sync` client feature, so tmux brackets its redraws with synchronized output.
[Server startup](../../crates/mimux-infra/src/multiplexer/server_start.rs) uses a systemd user scope in `agents.slice` on Linux so multiplexer servers outlive the Mimux service, remain running when a child process is OOM-killed, and yield CPU and memory to the desktop under the slice's limits.
Zellij lists running sessions only, preserves the user's configuration and keybindings, and deletes saved state when deleting a session.

## Reading and typing into panes

`ListTerminalPanes`, `CaptureTerminalSession`, `SendTerminalInput`, and `RunTerminalCommand` in [the session RPCs](../../crates/mimux-wire/proto/mimux/v1/terminal_session_service.proto) let agents and scripts work in sessions through `mimux terminal panes|capture|send|run`.
They need the tmux lifecycle and fail as a precondition under the others.
Listings give each pane's window, foreground command, directory, process, and program title, and each session's attached clients.
[The pane model](../../crates/mimux-models/src/terminal/pane.rs) decides that a pane runs a shell when its foreground process is a [known shell](../../crates/mimux-models/src/terminal_activity.rs) or the program its session's tmux `default-shell` names, and no other process group leads its terminal; [the listing](../../crates/mimux-infra/src/tmux/panes.rs) reads that group from `/proc` on Linux, and elsewhere the name alone decides.
Captures read plain text without escape sequences, with wrapped rows joined, from the visible screen or from the last lines of history and screen.
[The capture operation](../../crates/mimux-application/src/terminal/capture_terminal_session.rs) trims line ends and trailing blank lines and keeps the last lines within its byte bound, reporting what it dropped.
Input types literal text, then named keys by their tmux names, then Enter, each part in its own `send-keys`, so a program that reads a burst of input as one paste still reads the keys as keys; it types whatever the pane runs.
[Input values](../../crates/mimux-models/src/terminal/pane_input.rs) own the key names and bound the text, keys, and command lines, and [the pane model](../../crates/mimux-models/src/terminal/pane.rs) bounds capture lines.
`RunTerminalCommand` types one command line and Enter into a shell: a new session of an active project under its first free session name, in the project's directory or an existing one the caller names; a new session outside every project, named as `StartScratchTerminalSession` names them, in the home directory or the named one; or the pane a running session shows, which it refuses unless that pane runs a shell or the caller allows a busy session.
A busy session's refusal carries its own reason and names the session, so a client tells it from the other refusals.
It types into a new session once its screen shows a line, so startup files finish first, or after the bounded wait [the operation](../../crates/mimux-application/src/terminal/run_terminal_command.rs) sets.
A request may require [a POSIX-family shell](../../crates/mimux-models/src/terminal_activity.rs), the one the pane waits at or else its session's default shell, for a command line quoted for `sh`; the operation refuses others and ends a new session it refused.
A new session it started but could not type into fails with that session's name, so callers read it rather than retry.
New sessions get no saved tab.
Project and scratch creation share free-name selection, in the [project session index](../../crates/mimux-models/src/project/session_index.rs) and [scratch names](../../crates/mimux-models/src/terminal/scratch_session.rs), and [the creation retries](../../crates/mimux-application/src/terminal.rs) with scratch starts and [thread resumes](#agent-status).
Requests that name a configured host run on its own Mimux through [the relay](files.md#browsing-and-uploads); a host whose Mimux predates them answers with a failed precondition.
mimux-gui's [Ask window](../gui.md#ask-window) starts each Claude Code conversation through `RunTerminalCommand` in a scratch session on this machine named after `ask`, or `ask-<project session>` for a project's, so its agent reports and shows like any other; [the Ask task](../../crates/mimux-gui/src/ask.rs) keeps which session holds each conversation, since scratch sessions belong to no project.

## Stream and resume contracts

Use [server instructions](../../crates/mimux-server/AGENTS.md) for cancellation, bounded work, and teardown.
[Stream limits](../../crates/mimux-server/src/stream/limits.rs), [transport limits](../../crates/mimux-transport/src/limits.rs), and wire types own capacities and timings.

A slow peer backpressures the PTY instead of ending the stream; resume acknowledgements take priority over queued output.
Detached direct shells keep draining their PTY.
An attachment that falls behind its bounded queue ends without `Ended`, and reconnect replays detached output.
A session on another host ends without `Ended` when [its SSH attachment](../../crates/mimux-infra/src/ssh/attachment.rs) loses the host, so clients reattach; detaching or the session ending announces `Ended`.
Remote attachments confirm their remote shell is connected before a fresh handshake; failed connections leave the existing terminal contents visible and close without a handshake or `Ended` so clients retry.
Unknown hosts and confirmed missing sessions still receive a terminal rejection.
Terminal and subscription frames use reliable streams; terminal bytes require ordered delivery, and a resume probe must test their stream.
Terminal streams compress server frames with one history per stream; clients keep a separate decoder for each stream.
QUIC keep-alive and idle timeout detect vanished peers; a lost connection ends its streams without application heartbeats.

A [`mimux-gui` tab terminal](../../crates/mimux-gui/src/tab_terminal.rs) starts its engine with the configuration's [terminal defaults](../../crates/mimux-gui/src/terminal_cells.rs), applies new defaults and input settings when the configuration reloads, reattaches after any loss without `Ended`, resets its engine to those defaults for a fresh stream, and discards input typed while disconnected.
A tab on another host detaches once hidden past [the pause policy's](../../crates/mimux-transport/src/pause.rs) tab grace period, and [its reattachment gate](../../crates/mimux-gui/src/tab_terminal/reattachment.rs) holds any reattachment until the tab is shown and the remote host stream, which [the server link](../../crates/mimux-gui/src/server_link.rs) shares with every tab, no longer reports the host unreachable; this machine's tabs keep their streams while hidden.
[Each window role](../../crates/mimux-gui/src/window_role.rs) picks whether its hidden tabs on other hosts detach through the connector it gives its tabs: the quake's stay attached, and reattach while hidden after a loss, so summoning it shows them at once.
Keybindings resolve on the GTK thread; a `performable:` binding whose only remaining actions run on the terminal thread, such as a copy that needs a selection, hands that thread its keys to send when no action performs.
`Ended`, a rejection, or closing the tab ends it with a typed reason; its engine thread drops the engine only after the stream task stops.
It sends visibility from the tab's real visibility and resizes only from a shown surface's layout.
The hidden `mimux-gui dev-terminal` window, which the [oracle benchmarks](verification.md#benchmarks) launch, feeds the same engine thread and GL area from a program leading its own session on a local pseudo-terminal; the window closes when the program exits, and closing it hangs the session up and kills what outlives a grace period.
The Settings tab runs the settings picker through the same program source as a window-local tab outside the desktop's tab inventory, since the desktop closes picker-keyed tabs whenever a session opens; a program's last output reaches its terminal before the tab reports how it exited.
[The GUI guide](../gui.md#appearance-panel) owns appearance-panel behavior.
[Port-scoped transactions](../../crates/mimux-gui/src/desktop/appearance/shared.rs) serialize appearance edits without holding a filesystem lock across RPCs and recover previews whose owner or applying process ended.
Profile saves preserve current appearance; appearance saves preserve the remembered profile.

[The window shell](../../crates/mimux-gui/src/window_shell.rs) validates a whole tab batch, including retiring surfaces, before mutation.
Closing a tab stops its terminal immediately but retains its surface until both workers stop; retired-tab notices are ignored.
The session window applies desktop commands and terminal notices in [bounded batches](../../crates/mimux-gui/src/session_window/batches.rs), one redraw each, and yields to the main loop between batches, since tokio's cooperative budget does not bound a receive that glib's executor polls; each tab keeps at most one bell waiting in the notice queue, so bells cannot crowd out clipboard requests.
A user close removes saved intent, a detach or session end leaves a stopped tab, and desktop/window teardown reports no user closes.
The [session palette](../../crates/mimux-gui/src/window_shell/palette.rs) operates on the desktop's catalog and the window's inventory, sending one request at a time; replies follow the catalog updates they cause.
While the palette shows, the previous terminal remains visible to the server.

[One GL area](../../crates/mimux-gui/src/terminal_surface.rs) owns GPU objects for a window, creating and freeing them with its context current.
Its font grid and cell builder stay on the GTK thread; tabs retain CPU cells until their workers stop.
Render the shown tab once per drawn frame and accumulate hidden-tab damage until activation.
libghostty-vt reports cell dirtiness independently of cursor movement, so [the engine](../../crates/mimux-terminal-engine/src/engine.rs) also publishes cursor-only frames.
[Surface layout](../../crates/mimux-gui/src/surface_layout.rs) applies the Agents column inset consistently to drawing, pointer coordinates, input methods, and path hover; resize the terminal after sidebar motion or dragging settles.
Keep row widgets across updates, zone changes, and row modes so hover, tooltips, and open panels survive.
Open menus, lists, and details as panels on the window's [overlay layer](../../crates/mimux-gui/src/overlay_layer.rs), and choices as a [choice button](../../crates/mimux-gui/src/choice_button.rs), rather than with GTK widgets that draw popup surfaces of their own, which grab the pointer and keyboard; [the popup-surface rule](../../rules/no-gtk-popup-surface.yml) rejects those widgets in `just check`, and [the GUI guide](../gui.md#panels) owns the panels' behavior.
Build a card over the stage, as the session palette, the task picker, and the quake's session list are, from [the stage card parts](../../crates/mimux-gui/src/stage_card.rs): the scrim and its glass, dismissal on a press outside the card, the notice, the rows with their selection, fields the card writes without hearing it as typing, and the key-hint footer, which wraps rather than cut or widen the card; each card keeps its own row builders.
Hold rows that come and go in [row columns](../../crates/mimux-gui/src/agents_panel/row_column.rs) rather than boxes, since GTK can keep measuring a box that was empty while hidden as constant-size and give the rows that arrive in it their one-line height.
Play a row's CSS animation again through [a row mark](../../crates/mimux-gui/src/agents_panel/row_mark.rs), which keeps the class off until a later frame, since GTK keeps a running animation whose class it finds again when it next restyles the row.
Key agent rows by thread and owning host.
[Shared lifecycle zones](../../crates/mimux-models/src/agents/thread_zones.rs) reconcile live agents with lagging history.
The [GUI review state](../../crates/mimux-gui/src/window_shell/agents.rs) moves a row when Close or Reopen is requested, keeps its review controls disabled until the reply, and restores the confirmed state with an error notice if saving fails.
Pending reviews survive trailing history updates; accepted reviews remain until history confirms them or new activity supersedes them.

Foreground recovery applies to the active terminal generation; inactive sessions defer it until activation.
After a stream or transport loss only the session in view reconnects; the others pause and reattach when shown.
A terminal out of view when it starts, such as every tab but the one in view when the page loads, starts paused, so a page start attaches only the session in view and nothing while the page is hidden.
[The pause policy](../../crates/mimux-transport/src/pause.rs) owns the grace periods after which a session out of view, or every session of a hidden page, detaches its stream; the browser measures them on the wall clock, because Apple's monotonic clock stops while the device sleeps.
Streams without automatic reconnect, such as a picker's, never pause, since their program would end.
Showing a paused session opens a fresh stream, so its xterm scrollback and the quick-read paths of output produced while paused are lost; tmux keeps the history, and tab marks keep coming from the activity stream.
Detaching is the only way to stop a hidden session's traffic: the server keeps reading an attached PTY, since buffering stalls and dropping bytes desynchronizes the multiplexer.
A terminal resume probe's nonce acknowledgement retains the stream and renderer; a deadline from [measured probe round trips](../../crates/mimux-transport/src/round_trip.rs) opens a replacement when no reply arrives.
The foreground deadline includes the probe, HTTP bootstrap, WebTransport readiness, and terminal handshake; subsequent attempts use the ordinary retry budget.
An unanswered opening retires the shared transport only if no stream has received a response since that attempt started.
Retiring a generation cancels its bootstrap and closes its transport; obsolete callbacks cannot clear its replacement.
Activity streams reopen on resume through their `ResumeStrategy`, and saved-tab subscriptions restart with a bounded initial response.
The application coordinates visibility, persisted page return, and online events; background terminal retry timers and saved-tab retries pause until the page returns.
Foreground return restarts exhausted transient retries while preserving server rejections and direct-shell reconnect policy.
The browser retains bounded input during the probe, or while a paused session reattaches, and releases it after acknowledgement or the new stream's handshake.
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
Activity frames carry these titles. After its first snapshot, a client whose subscription accepts changes receives only the sessions that changed, which [`decode_following`](../../crates/mimux-wire/src/terminal_activity.rs) applies; [each subscriber's frames](../../crates/mimux-server/src/webtransport/activity/subscriber_frames.rs) hold back title-only changes of sessions it does not show for a few seconds, unless another change carries them sooner.
An observed pane that sets its title triggers a rescan at the next publish instead of waiting for the periodic scan.
Shell and zellij lifecycles do not supply activity monitoring or push.
[Terminal notifications](../terminal-notifications.md) describes sender configuration.

Clients name sessions on configured hosts in [the activity stream's](../../crates/mimux-wire/proto/mimux/v1/terminal_activity_stream.proto) remote fields, so peers that predate them exchange only this machine's sessions.
[The host monitor](../../crates/mimux-server/src/remote_hosts.rs) scans each host in its own task with one `tmux list-panes -a`, whose panes give both the host's session listing and its sessions' activity. It scans periodically only while a client follows the listings or [remote activity](../../crates/mimux-server/src/terminal_activity/remote_hosts.rs) follows a subscribed session on the host, and once per explicit refresh otherwise; it backs off while scans fail and rescans a host soon after an observed title change. Remote activity uses the scans of subscribed hosts whose latest listing succeeded.
Snapshots report the subscribed sessions that their host's latest successful scan lists, with titles and attention like this machine's, while this machine's scan succeeds.
[Each host's stream](../../crates/mimux-server/src/terminal_activity/host_feed.rs) follows its subscribed sessions through [one `ssh <host> mimux terminal activity watch`](../../crates/mimux-infra/src/ssh/activity_watch.rs), which [relays](../../crates/mimux-cli/src/terminal/activity.rs) that host's own activity frames for those sessions alone, asked for through `subscribed_sessions_only` and the session this machine shows, compressed with one stream-wide DEFLATE history.
Their workers take each new host revision as attention without counting long commands or agents themselves, and the sessions' titles come from the stream rather than rescans.
While the stream cannot start, because the host's Mimux predates it or its server is not running, the workers observe the sessions with the same control client through [their own `ssh` connections](../../crates/mimux-infra/src/ssh/tmux_activity.rs), retrying with backoff after failing, and return to the stream once it runs; scans share a connection the user's SSH configuration keeps.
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
A relative token naming nothing in that directory, such as a file an agent names without its folder, resolves to the file beneath it whose path ends with the token, when the token's last name has [an extension with a letter](../../crates/mimux-models/src/terminal/path_token.rs).
[The file-name index](../../crates/mimux-models/src/files/file_name_index.rs) ranks the files that still exist: one changed in the Git work tree or untracked beside tracked files, then one Git tracks, then one a walk found, then the one fewer folders down; files tied for first resolve nothing.
[The listing](../../crates/mimux-infra/src/fs/file_listing.rs) asks Git for the tracked and untracked files, so untracked build output cannot crowd tracked files out, and walks the folders Git reports wholly untracked, or the whole directory outside a work tree, breadth-first and without hidden entries.
[The kept indexes](../../crates/mimux-infra/src/fs/file_name_indexes.rs) hold the last directories' listings, and [the operation](../../crates/mimux-application/src/terminal/resolve_terminal_path.rs) owns the listing bounds and when a name lists its directory again.
A configured host's own Mimux resolves its sessions' paths through [the relay](files.md#browsing-and-uploads).
mimux-gui ignores recent-file snapshots and offers paths through resolution instead: [its path hover](../../crates/mimux-gui/src/path_hover.rs) reads the pointer's row from the shown frame, asks once per token while Ctrl is held, and opens only a confirmed token still under the pointer, which [the main window's hover](../../crates/mimux-gui/src/terminal_path_hover.rs) marks and keeps from the terminal; the quake and Ask windows have none.
The phone resolves the token under a hold that starts a [touch selection](#touch-selection) and opens a confirmed path on the session's machine: files in the [shared viewer](files.md#text-previews), folders as a tree whose subfolders list when expanded and whose files open in the viewer over it.
[mimux-gui's file viewer](../../crates/mimux-gui/src/file_viewer.rs) owns what [the card](../../crates/mimux-gui/src/file_viewer_card.rs) shows, a file or [a folder's tree](../../crates/mimux-gui/src/folder_tree.rs), and retires reads and listings once another path, file, or tab replaces theirs or the card closes; [session files](../../crates/mimux-gui/src/session_files.rs) resolve, read, and list on the session's machine, and copy another host's file here for Open in app.

## Agent status

Claude Code's hooks and status line run `mimux agents report`; [hook decoding](../../crates/mimux-wire/src/agents/claude_hook.rs) maps their input to events for the agent in its tmux pane.
`mimux agents install` registers the hooks in a Claude home.
Codex's hooks run `mimux agents report --codex`, which reports the event and then the context use and title Codex records for the conversation; agentctl owns their wiring in `~/.codex/hooks.json`.
Codex documents a hook's input and working directory but not its process or environment, and runs hooks in its shared app-server daemon, whose environment is wherever the daemon first started; [the Codex client match](../../crates/mimux-cli/src/agents/codex_client.rs) therefore takes the pane and pwf tasks from the Codex terminal client process that shows the conversation and never from the hook's own environment, and reports nothing for a `codex exec` run, a turn an app-server client such as `agentctl codex run` drives, or clients it cannot tell apart.
Reports outside tmux or from another tmux server change nothing, and the command still exits successfully so hooks never fail the agent.
An agent report the server does not take, because it is down or does not answer in time, goes to [the report spool](../../crates/mimux-wire/src/agents/report_spool.rs) beside the server's database, which [the server replays](../../crates/mimux-server/src/agents/report_spool.rs) before it serves, once it listens, and whenever its periodic check finds one, keeping a spool it set aside but cannot read for the next replay; a full spool drops the report with a message on stderr.
A status line run also reports its account's plan usage, in tmux or not, as [Claude and Codex usage](backend.md#claude-and-codex-usage) describes.
The [registry](../../crates/mimux-models/src/agents/registry.rs) folds reports in report order, keys agents by [thread](../../crates/mimux-models/src/agents/thread.rs), its harness and conversation, keeps one agent per pane, and owns the bounds; the server keeps it in memory.
A Claude Code session started from another one's command in the same pane, such as a `claude -p` an agent runs, would take over that pane, so [its report](../../crates/mimux-cli/src/agents/claude_session.rs) sends nothing; it tells such a run from the `CLAUDE_PID` and the inherited `CLAUDE_CODE_SESSION_ID` and `TMUX_PANE` that Claude Code documents.
A subagent's tool hook counts that subagent as running for its parent, and registers an unknown parent as working.
A subagent's stop outweighs its hooks observed until then, which arrive late; Claude Code resumes a subagent under the same `agent_id`, so its hook or a turn's list of running subagents observed after the stop counts it again. A thread stored or replicated by a host that predates stop times counts its stops from its last report.
A subagent's hooks that name its `agent_type` give it that type, which its thread keeps across restarts and replication and clients receive for the live subagents; a host that predates types sends their count alone.
`SessionEnd`, a closed pane, or a pane returned to a shell ends a thread: it leaves the agents clients see, and the registry holds it with the end's reason until a drain takes it.
[Reconciliation](../../crates/mimux-server/src/agents/reconciliation.rs) checks threads against what the harnesses record of their processes, which [the process record adapter](../../crates/mimux-infra/src/agent_processes.rs) reads tolerantly from Claude Code's session files, in the default, `usage.accounts`, and threads' Claude homes, and from Codex's thread writer locks, in the default or `CODEX_HOME` and the accounts' Codex homes; [its rules](../../crates/mimux-models/src/agents/registry/reconciliation.rs) never override what a known thread's hooks reported.
Each pane scan ends a live thread whose Claude Code process exited or whose writer lock no Codex process holds, as `process_gone`; a thread its harness keeps no record of ends only through its hooks or its pane.
At startup, after the store load and the spool replay and before serving, each running Claude Code session on this tmux server whose thread neither the registry nor the store holds registers in its pane, working when busy and done when idle.
Both read Linux's `/proc`, so elsewhere they find nothing.
[The write-behind store](../../crates/mimux-server/src/agents/persistence.rs) drains each changed thread into the application database off the registry's lock, closes a thread whose end [closes it](../../crates/mimux-models/src/agents/thread.rs), `/clear` or an exit the agent reported after a finished turn, with this host's review, and restores this host's threads that had not ended when the server starts; a report whose event can register a thread the registry does not hold takes it up from its last drained state or its stored row, without waiting on a commit.
Pane inspections name each agent's session; agents appear to clients once named.
Answers name the thread and the activity revision they answer and type the dialog's keys into the agent's pane; an answer to another host's agent runs `mimux agents answer` there. Answers type Claude Code's keys, so a Codex agent refuses them and clients offer only its session.
Entering waiting or failure, or a turn ending answered with no subagent left running, advances the session's attention through its activity worker, so pushes keep the [one-push gate](#activity-and-quick-read); an aborted turn advances nothing.
Another host raises its agents' attention on its own sessions; while a tab's session falls back to tmux observers, this machine's server advances its attention when an observed agent's activity revision moves into the same states, and the host's activity stream carries it otherwise.
Each client marks a session's tabs by [the shared rule](../../crates/mimux-models/src/agents/session_mark.rs): an agent that needs the owner, then a failed turn, then a finished one with pending attention, and the plain attention dot only for sessions without agents.
Each server keeps one `ssh <host> mimux agents watch` open to every configured host but its own name, which streams that host's own agents and thread rows as length-prefixed `WatchAgentsResponse` frames until its input closes; [the watch environment](../../crates/mimux-wire/src/agents/watch_environment.rs) names what it asks for, and an older Mimux ignores what it does not know.
[The host observers](../../crates/mimux-server/src/agents/remote_hosts.rs) ask for rows alone while no stream here follows every agent, rather than only this machine's, and for the host's agents too while one does; a change of that demand, a while after the last such stream closes, reconnects and returns the hosts' agents to pending, so their attention stops reaching this machine's tabs until a client follows agents again.
An unreachable host's agents are unknown rather than last known, and a host whose Mimux sends no announcement predates replication: its agents are watched while a client follows them, and every connection asks for its rows again, retrying with the backoff, so it is pulled once it is upgraded.
A watch for rows first announces the host's `[remote] name`, store incarnation and last sync revision, and the observer refuses a host that announces a name other than the one it dialed.
[The watcher](../../crates/mimux-server/src/webtransport/agents/sync.rs) then sends the threads the host owns and the reviews it wrote after the observer's cursor, from the start for another incarnation, a page at a time within the stream's frame bound, then each batch as it commits; the observer [merges](../../crates/mimux-application/src/agents/merge_agent_sync_rows.rs) each frame and moves its cursor in one transaction.
A thread whose row another host's claim took leaves this machine's registry, so a later report here claims it back from its row; `SyncAgentHosts` and `mimux agents sync` reconnect every observer now.
[The agents stream](../../crates/mimux-wire/proto/mimux/v1/agents_stream.proto) sends a first snapshot, then, for clients that ask, only [the agents that changed](../../crates/mimux-models/src/agents/changes.rs), which [`follow_agents`](../../crates/mimux-wire/src/grpc/agents.rs) applies; the observing server asks the host's `mimux agents watch` for changes through `MIMUX_AGENTS_WATCH_CHANGES`, which an older Mimux ignores, so it follows either form.
Clients that ask for threads, as the browser's Home screen and mimux-gui's session window do and its quake and Ask windows do not, also receive [the thread history](../../crates/mimux-models/src/agents/thread_history.rs) whenever it changes, every host's threads this machine holds: those open or awaiting review, the newest closed, and for each host whether it holds older closed threads, which costs an index lookup per host only once more closed threads exist than the history lists, and its replication; another host's threads are stale while this machine is not connected to it.
[The thread view](../../crates/mimux-server/src/agents/threads.rs) rereads it after each commit or merge, when a host's replication changes, and when the next thread settles; `ListClosedAgentThreads` pages older closed threads, and `CloseAgentThread` and `ReopenAgentThread` write this host's review of any host's thread at the version it holds.
[`ResumeAgentThread`](../../crates/mimux-application/src/agents/resume_agent_thread.rs) takes up a thread whose agent no longer runs on the host that owns it, which another host's server asks through [its relay](files.md#browsing-and-uploads): it picks the session by the rule its source owns, creates it in the thread's directory, and types [the resume command](../../crates/mimux-models/src/agents/thread_resume.rs) into its shell, the same text `mimux agents threads` prints, so the agent's `SessionStart` revives the thread under its key at a later epoch, past any review that closed it; it refuses a thread whose agent runs, and for a while after a resume, until that agent can report, [the agent monitor](../../crates/mimux-server/src/agents.rs) refuses another.
[Deleting a session](../../crates/mimux-application/src/terminal/delete_terminal_session.rs) of this machine closes, with this host's review, its live threads that nothing runs for, at the versions they held before the kill, so the pane's end leaves them closed; threads still working and threads that ended earlier stay for review, and another host's session closes its own threads through that host's `mimux terminal delete`.
Clients that only count agents and mark sessions ask for [the summary](../../crates/mimux-models/src/agents/summary.rs) instead, which the server sends only when it changes; the phone does outside Home. Its lifecycle counts include ended threads and exclude closed ones, recomputing when history changes; its live session marks remain independent of review state.
Linked tasks come from `PWF_SESSION`; the agent's server resolves their title and status with `pwf`. Agent rows show a task's ID and title as context only, with no control that opens the task.

`mimux agents wait` follows this machine's agents in the sessions it names, which must run on this machine, until one waits on its owner, is done with no subagent working for it, or failed, or a thread it saw ends, and prints each session's agents with their state and a token naming the conversation, activity revision, and state.
An agent whose token a `--seen` names counts again once its revision or state changes or another conversation takes its pane, since a done agent's subagents finish without a new revision; so an operator that handled one agent, answered one that still waits at the same revision until its next hook, or left one waiting on purpose waits on the others rather than returning at once.
Its timeout bounds the whole wait, connecting included, and [the command's help](../../crates/mimux-cli/src/agents.rs) lists its exit statuses, a server that restarts during the wait included.

## Touch selection

Holding a cell begins a selection with haptic feedback, and dragging before release extends it.
While selecting, every touch grabs the visible endpoint nearest its start and keeps the finger's offset from it, so taps and small corrections never dismiss the selection or focus the keyboard.
The selection overlay marks both endpoints and places its actions beside the selection inside the terminal viewport, so the keybar and software keyboard cannot cover them.
Only Cancel, the keybar's Escape, and a completed copy end selection mode; Escape is not sent to the program while selecting.
Holding a path selects it once the session's machine confirms it, as [terminal path resolution](#activity-and-quick-read) describes.
Show Open while the selection stays within that path; files open in the preview shelf and folders in its tree.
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
[Terminal endpoints](../../crates/mimux-server/tests/terminal_endpoints.rs), [activity](../../crates/mimux-server/tests/terminal_activity.rs), [agents](../../crates/mimux-server/tests/agents.rs), [the task tracker](../../crates/mimux-server/tests/task_tracker.rs), and [tab persistence](../../crates/mimux-server/tests/profile_terminal_tabs_persistence.rs) verify server contracts.
[Pane endpoint tests](../../crates/mimux-server/tests/terminal_endpoints/panes.rs) drive a real tmux whose socket lives under the test's `TMUX_TMPDIR`, and [the adapter's tests](../../crates/mimux-infra/src/tmux/panes.rs) one on a private socket; both skip when tmux is not installed.
[Tab terminal tests](../../crates/mimux-gui-tests/tests/tab_terminal.rs) drive `mimux-gui` attachments against a real server with stub tmux and SSH, including restarts, lost hosts, a close while the stream has stopped taking input, a hidden remote tab's flagged client, and, on a paused clock, a hidden remote tab outlasting the grace period where its connector keeps it; the harness package builds the server binary because Cargo exposes only a package's own binaries to its tests.
[Desktop tests](../../crates/mimux-gui-tests/tests/desktop.rs) drive the desktop task and a headless window shell through restore, user closes, kills, profile switches, session ends, window teardown, and server restarts; [palette tests](../../crates/mimux-gui-tests/tests/palette.rs) drive the palette's starts, switches, closes, kills, outside-profile opening, membership saves, and offline host offers through [the shared fixture](../../crates/mimux-gui-tests/tests/support/desktop.rs); [quake tests](../../crates/mimux-gui-tests/tests/quake.rs) drive the quake task's startup projects, in order and skipping paused, unknown, and ambiguous entries, which its log names, its scratch fallback, scratch sessions, tab titles, stopped and ended sessions, list attaches and kills, project shells and their hosts, session rows' host switches on project and scratch rows, a hidden quake's remote tabs staying attached without counting as viewed, new tabs and where they go, picker, and relaunch through the same fixture, leaving saved tabs alone; [Ask tests](../../crates/mimux-gui-tests/tests/ask.rs) drive the Ask task's conversation starts, reuse across summons and relaunches, ended conversations, failed starts and summons, an invalid model, context pointers, home, and a server restart through it, with [the summon context's tests](../../crates/mimux-gui/src/summon_context.rs) for what the session and quake windows publish for a summon; [tab menu tests](../../crates/mimux-gui/src/window_shell/tab_menu/tests.rs) run each item's command on a headless window shell; [tab order tests](../../crates/mimux-gui-tests/tests/tab_order.rs) drive dropped runs and tabs, a move another client beat, and new sessions opening after their tab; [appearance tests](../../crates/mimux-gui-tests/tests/appearance.rs) drive the in-process appearance editor's previews, save, revert, and release, and the quake's editor through a failed read and a tab title change, through it.
Follow [Verification](verification.md) for browser interaction and rendering checks.
