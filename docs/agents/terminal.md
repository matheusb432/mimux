# Terminal feature

Read this overview when changing session selection, terminal I/O, tabs, activity, or quick-read.
Follow the source links for the affected behavior, then read [Backend work](backend.md) for stream ownership or [Client work](client.md) for browser ownership.

## Feature flow

Home shows the active profile's projects, a profile picker with profile creation, a guide button for its tour, Manage profile, and secondary Projects, Browse files, and Other sessions entries.
Manage profile combines layout selection and profile project management.
Projects opens the catalog for creating, editing, and removing projects.
Workspace initialization selects an existing profile or creates Default, including existing active projects up to the profile capacity.
Creating a project from the catalog registers it and adds it to the active profile atomically.
The project overview and profile tabs select a logical session name.
The browser runtime opens a terminal stream on the shared WebTransport connection with the target and dimensions in its opening request, and connects terminal frames to the renderer and input controls.
The server invokes the application open operation to resolve that name under the configured lifecycle: an existing tmux or zellij session, or a project shell target.
Infrastructure supplies the terminal session; the server owns the long-lived bridge between its I/O and the WebTransport.

Persisted project tabs express which sessions the user wants open across profiles that contain the project.
Missing multiplexer sessions keep their open tabs until the user closes them.
Home's Close all terminal tabs action closes the saved tabs for every project in the active profile, without deleting multiplexer sessions.
The active project tab cycles through its sessions and uses one underline segment per session; the Home "Other sessions" row counts unviewed activity and failed sessions outside every project.
The terminal rail centers the active project in three equal-width slots, or two slots on phones narrower than 360 px, with Home fixed beside the scrolling track.
Horizontal drags move the rail and preview a candidate with one underline; the current underline yields instead of duplicating the preview, and selection happens on release without a debounce or navigation while held.
Content gestures use the same rail feedback for the adjacent existing context, then the adjacent project.
They do not move or preview full content panels.
The drawer opens through its compact chevron handle or a vertical swipe and exposes Terminal, Files, Project, three context slots, and a guide button for the active section's tour.
Each context retains its view and Files state.
Holding an existing context slot opens its compact action menu; deletion starts only after choosing its Delete action.
The active open project or standalone tab exposes an X that closes the browser tab without deleting its tmux session.
Content swipes and rail drags skip closed project tabs and stop at the first or last open tab. Tapping a closed tab reopens it; navigating between existing contexts within an open project is unchanged.
The rail remains available across the project's sections.
Files starts in the project directory and Project opens its details, with terminal layout and appearance available in the same editor.
Section changes retain terminal runtimes and file location.
The drawer overlays content without reducing terminal height.
Standalone sessions expose terminal controls only.
Launching Home resumes the previous project's Terminal or Files section unless the user last returned Home.
Each project's Appearance settings select its grouped terminal tab title: icon and base session name (the default), icon and project name, either name alone, or icon alone. The editor previews drafts and applies them on save. Standalone session tabs keep their terminal icon and actual session name; pickers and session menus keep their existing labels.
Browser session state owns mounted runtimes and connection generations, while transport state owns connection and reconnect decisions.
Keep these lifetimes distinct when changing navigation or reconnect behavior.
Read [Project architecture](architecture.md) for the cross-crate boundaries.

## Choose the owner

| Change | Start here |
| -- | -- |
| Session availability or target resolution | [Terminal application slice](../../crates/mimux-application/src/terminal.rs), [list sessions](../../crates/mimux-application/src/terminal/list_terminal_sessions.rs), and [open terminal](../../crates/mimux-application/src/terminal/open_terminal.rs) |
| Picker, profile tabs, or mounted sessions | [Picker view](../../crates/mimux-browser/src/views/terminal/terminal_picker_view.rs), [profile tab reconciliation](../../crates/mimux-browser/src/views/terminal/profile_terminal_tabs.rs), and [session state](../../crates/mimux-browser/src/views/terminal/terminal_state.rs) |
| Keyboard, selection, touch, or renderer integration | [Pure terminal model](../../crates/mimux-browser/src/views/terminal/terminal_model.rs), [browser runtime](../../crates/mimux-browser/src/views/terminal/terminal_runtime.rs), and [renderer host](../../crates/mimux-browser/src/views/terminal/terminal_session_renderer_host.rs) |
| Handshake, protocol, or reconnect | [WebTransport adapter](../../crates/mimux-server/src/webtransport/terminal.rs), [wire contract](../../crates/mimux-wire/src/terminal.rs), and [transport client state](../../crates/mimux-transport/src/client.rs) |
| PTY I/O, backpressure, or shutdown | [Server bridge](../../crates/mimux-server/src/stream.rs) and [PTY adapter](../../crates/mimux-infra/src/pty.rs) |
| tmux, zellij, or shell process behavior | [Shared multiplexer adapter](../../crates/mimux-infra/src/multiplexer/adapter.rs), the [tmux](../../crates/mimux-infra/src/tmux.rs) and [zellij](../../crates/mimux-infra/src/zellij.rs) drivers, and the [shell adapter](../../crates/mimux-infra/src/shell.rs) |

## Multiplexer lifecycles

The tmux and zellij lifecycles share application behavior: they attach existing sessions by exact name, report missing ones for explicit creation, and create project sessions in the project directory through a systemd user scope so the multiplexer server outlives the Mimux service. The zellij adapter lists running sessions only, and deleting a zellij session also deletes its saved state. Zellij sessions keep the user's zellij configuration and keybindings.

## Terminal actions

`terminal_action` owns shared identity, kind, label, icon, and color. Its text, key combination, and built-in definitions live in `terminal_action_text`, `terminal_action_key_combination`, and `terminal_action_built_in`. Deferred foreign keys require exactly one matching definition at commit. Keybar placements and command palette entries reference `terminal_action_id`; `cmd_palette_menu` still owns the palette's menu graph.

All action kinds use the [shared editor](../../crates/mimux-browser/src/views/terminal/ui/action_form.rs) and [update operation](../../crates/mimux-application/src/terminal_actions/update_terminal_action.rs). Built-in behavior is fixed, while appearance and placement are editable. Updates from the editor include the observed configuration to reject stale edits. Appearance applies across profiles and devices. An absent appearance uses defaults; an explicit appearance with an empty label displays only the icon, retaining the built-in's localized accessible name. Reset restores defaults through the same update operation.

[Shared action presentation](../../crates/mimux-browser/src/views/terminal/terminal_actions.rs) applies the saved configuration to the palette, keybar, catalog, and pickers.

## Activity and quick-read

Attention notices use a separate activity stream on the shared WebTransport connection and shared server monitoring of tmux sessions.
The [server monitor](../../crates/mimux-server/src/terminal_activity.rs) owns workers and subscriptions and advances a session's attention version only for these program-agnostic signals:

- A bell outside every escape string. The BEL that terminates a title update does not count.
- An OSC 9 or OSC 777 `notify` request, bare or inside tmux passthrough. Numeric OSC 9 subcommands, such as progress, are not requests.
- A long command finishing: the [long-command tracker](../../crates/mimux-server/src/terminal_activity/attention.rs) reports a pane whose non-shell foreground command ran for its minimum duration before the pane returned to the shell or closed.

Other output never advances a version.
The [tmux output observer](../../crates/mimux-infra/src/tmux/output.rs) decodes control-mode output and scans each pane's bytes for bells and requests, so plain output never wakes the monitor.
The per-pane foreground process comes from the periodic `list-panes` scan, and the [tmux adapter](../../crates/mimux-infra/src/tmux/activity.rs) reports it without hooks or shell integration.
Tmux exits 1 for every client failure, so the adapter never reads its diagnostics: a failed listing means no sessions only when [no server answers](../../crates/mimux-infra/src/tmux/server_socket.rs) on tmux's default socket, and any other failure leaves activity unavailable.
Mimux ships no agent integration; [terminal notifications](../terminal-notifications.md) documents the sequences and the Claude Code and Codex settings that send them.
[Browser activity state](../../crates/mimux-browser/src/views/terminal/terminal_activity.rs) determines which session is being viewed.
The [notice model](../../crates/mimux-browser/src/views/terminal/terminal_model/terminal_activity_notices.rs) compares attention versions, treating initial observations and changed generations as a baseline rather than a new notice.
The shell and zellij lifecycles provide neither activity monitoring nor push notifications.

Web push extends the same attention signal to devices away from the app.
A project's `push_notifications` setting is tri-state: it follows the device by default, so every project pushes once a device subscribes, and a project can be disabled explicitly. [List push targets](../../crates/mimux-application/src/push_notifications/list_push_targets.rs) is empty until a device registers a subscription and excludes paused projects. The server's [committed changes](../../crates/mimux-server/src/state.rs) reload it after every project mutation and subscription change; the monitor watches the sessions of every target even when no client is connected, so the tmux scan runs whenever a subscriber or a target needs it. Project updates select fields through `ProjectChanges`, whose `SetField` and `PatchField` values replace, clear, or leave each field alone.
The [push gate](../../crates/mimux-server/src/terminal_activity/push_gate.rs) admits one push per session per unviewed stretch: a client reports its viewed session in the activity subscribe frame, and a session viewed by any client neither pushes nor stays outstanding.
Delivery goes through [send attention push](../../crates/mimux-application/src/push_notifications/send_attention_push.rs) and the [web push adapter](../../crates/mimux-infra/src/web_push.rs), which signs with the server VAPID key and encodes a declarative Web Push payload; dead subscriptions are forgotten on a 404 or 410.
The push title names the project, adding the session outside the project's canonical session; the body carries the requested text, `Bell`, or the finished command and its duration.
The browser receives only attention versions, so in-app notices never show that text.
Devices subscribe from the system settings screen through [push device](../../crates/mimux-browser/src/views/settings/push_device.rs), and the [service worker](../../crates/mimux-browser/pwa/sw.js) shows the payload and opens the session on browsers without declarative support.

Quick-read detects file candidates in terminal output, resolves them through the session's working directory and filesystem, and retains recent files per logical session.
Detection consumes the same byte stream for multiplexer sessions and direct shells. Only relative-path resolution needs a live working directory: the tmux adapter inspects its active pane, the zellij adapter inspects the focused terminal pane of the active tab, and a direct shell inspects its process directory. The server coalesces output candidates for one second into a bounded batch of the newest distinct tokens and performs at most one directory lookup per batch, with no lookup while idle or for absolute and home-relative paths alone.
Start at [application quick-read](../../crates/mimux-application/src/terminal/quick_read.rs) for detection and recording, or [the server bridge](../../crates/mimux-server/src/recent_files.rs) for worker lifetime and delivery.
The [terminal quick-read UI](../../crates/mimux-browser/src/views/terminal/ui/terminal_quick_read.rs) consumes the shared file-read entity described in [Files feature](files.md).

## Preserve stream ownership

Keep terminal target decisions in application operations and byte/event pumps in the server.
Give each bridge one cancellation owner, join spawned work, and keep blocking I/O and process teardown off asynchronous workers.
Keep queues, admission, waits, and shutdown bounded; use [stream limits](../../crates/mimux-server/src/stream/limits.rs) and the wire types as the authority for current values.
A peer that reads slowly backpressures the PTY instead of ending the stream; control frames such as resume-probe acknowledgements go ahead of queued output.
Direct shells keep draining their PTY while detached, so an attachment that falls behind its bounded queue ends without `Ended`, and the reconnect replays the detached output.
In the browser, retain session generation checks so an obsolete runtime cannot update a replacement session.

Keep current terminal and subscription frames on reliable streams.
Terminal bytes require ordered delivery, and resume probes must test the stream that carries those bytes.
Activity snapshots are the only datagram candidate identified by MUX-0197: intermediate snapshots can be skipped, but the latest state must arrive.
Any future activity datagram path must sequence whole snapshots, repair lost final updates through a reliable stream, and send oversized snapshots through that stream.
The existing attention versions do not order whole snapshots, and the server does not periodically resend unchanged state.

Foreground recovery remains scoped to the active terminal generation.
Terminal streams resume with a probe: a nonce acknowledgement keeps the existing stream and renderer; a missing reply reaches the bounded deadline in [transport limits](../../crates/mimux-transport/src/limits.rs) and opens a replacement.
Activity streams reopen on every resume. Each stream kind selects its `ResumeStrategy` when its connection starts.
Closed or stalled opening sockets reconnect immediately on resume.
The browser holds input during the probe and releases it after acknowledgement or a successful replacement handshake, with one terminal-message limit on retained input.
A fresh multiplexer stream still replaces the renderer so obsolete pending writes cannot reach it.

## Verify the affected behavior

Use `just test -p mimux-application terminal::` for application feedback.
Exercise stream contracts through [terminal endpoint tests](../../crates/mimux-server/tests/terminal_endpoints.rs), activity and push delivery through [activity tests](../../crates/mimux-server/tests/terminal_activity.rs), and persisted tab intent through [tab persistence tests](../../crates/mimux-server/tests/profile_terminal_tabs_persistence.rs).
Follow [Verification](verification.md) for browser interaction checks and the required finishing commands.

## Terminal layouts

Profile and project settings select a terminal layout and open its Keybar, Menu, and Controls editor in a contextual dialog. New layout creates and selects a layout without leaving the parent draft. Saving that draft assigns the selection. Setup choosers also create shared keybars, menus, and control arrangements in this context. The legacy workspace at `/settings/terminal/layout` remains directly addressable for library management and the application fallback; its star changes the application fallback immediately.

The named setup chooser changes only that layout's keybar, menu, or control-arrangement reference. Its options use the stored titles without suffixes. Visited setup editors retain their arrangement drafts and scroll positions while switching tabs or layouts. Save applies to the visible setup. Shared-action dialogs save the definition everywhere it is used without saving the surrounding arrangement. Leaving the workspace checks all retained drafts.

The management dialog links to layout, keybar, menu, and shared-action catalogs for creation, renaming, appearance, placement management, and deletion. These routes remain directly addressable.

`terminal_layout` composes one root command palette menu, one `terminal_keybar`, and one `terminal_controls` arrangement, with a title, icon, and color. Titles are unique; setup combinations and appearance are reusable. Menus and keybars belong to the user and have independent editors under `/settings/terminal/layout/menus` and `/settings/terminal/layout/keybars`. The layout catalog and Details/Appearance forms live under `/settings/terminal/layout/layouts` and reuse the project form components.

`system_settings.default_terminal_layout_id` is required. Runtime resolution uses the project's nullable override, then the active profile's nullable default, then the application fallback. A project's override applies in every profile. Standalone terminals inherit the active profile's default. Deleting a nondefault layout clears project and profile selections and invalidates both catalogs. Referenced menus, keybars, controls, and the application fallback cannot be deleted. Editing a shared keybar, menu, or controls arrangement still changes every layout referencing it.

The initial schema seeds `personal` as the default layout. Projects inherit it unless they select another layout. Profile creation and deletion do not create or remove terminal setups.

## Floating controls

The Controls tab owns all floating input widgets and shared-action shortcuts. There is no separate directional-control preference in terminal settings. Its chooser creates and deletes reusable arrangements; the editor renames and arranges the selected one. Hidden- and shown-keyboard variants keep independent membership and coordinates, with one atomic Save and optimistic revision checks. Restore positions changes only the active draft variant and preserves its actions.

[The controls model](../../crates/mimux-models/src/terminal_controls.rs) owns the 12-control limit, validated reference dimensions, fixed footprints, snapping, collision rejection, and viewport projection. Runtime and editor use the same projection. Overflow stays reachable independently of the command-menu widget. Runtime resize never changes saved coordinates. Projection scales the available travel after subtracting each control footprint and edge spacing, so bottom and right placements stay at those edges. [The client binding](../../crates/mimux-browser/src/views/terminal/terminal_controls.rs) dispatches shared actions through the existing terminal-action handlers and selects the keyboard variant from application viewport tracking.

The editor measures the device terminal area using the shared safe-area, tab, and keybar tokens, independently of its own tool panels. Full-size and fitted previews share those logical coordinates. Keyboard calibration reads the settled application VisualViewport inset and stores the corresponding hidden/shown reference frames on Save; it needs no separate keyboard-height preference.

The initial schema attaches `personal` to a safe Default arrangement. SQLite retains each variant's terminal viewport and screen dimensions plus its placements; `terminal_layout_controls` binds arrangements to layouts. Shared action and arrangement references restrict deletion. The command-menu and quick-read surfaces remain mounted independently of their movable triggers so keyboard transitions do not dismiss active content.
