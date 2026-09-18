# Terminal feature

Read this overview when changing session selection, terminal I/O, tabs, activity, or quick-read.
Follow the source links for the affected behavior, then read [Backend work](backend.md) for stream ownership or [Client work](client.md) for browser ownership.

## Feature flow

The terminal picker and profile tabs select a logical session name.
The browser runtime opens `/ws`, sends a typed handshake with the target and dimensions, and connects terminal frames to the renderer and input controls.
The server invokes the application open operation to resolve that name under the configured lifecycle: an existing tmux session or a project shell target.
Infrastructure supplies the terminal session; the server owns the long-lived bridge between its I/O and the WebSocket.

Persisted profile tabs express which sessions the user wants open.
Missing tmux sessions keep their open tabs until the user closes them.
The active project tab cycles through its sessions and uses one underline segment per session; the Terminal navigation badge counts unviewed activity and failed sessions.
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
| Handshake, protocol, or reconnect | [WebSocket adapter](../../crates/mimux-server/src/http/ws.rs), [wire contract](../../crates/mimux-wire/src/terminal.rs), and [transport client state](../../crates/mimux-transport/src/client.rs) |
| PTY I/O, backpressure, or shutdown | [Server bridge](../../crates/mimux-server/src/stream.rs), [bridge decisions](../../crates/mimux-server/src/stream/core.rs), and [PTY adapter](../../crates/mimux-infra/src/pty.rs) |
| tmux or shell process behavior | [tmux adapter](../../crates/mimux-infra/src/tmux.rs) and [shell adapter](../../crates/mimux-infra/src/shell.rs) |

## Terminal actions

`terminal_action` owns shared identity, kind, label, icon, and color. Its text, key combination, and built-in definitions live in `terminal_action_text`, `terminal_action_key_combination`, and `terminal_action_built_in`. Deferred foreign keys require exactly one matching definition at commit. Keybar placements and command palette entries reference `terminal_action_id`; `cmd_palette_menu` still owns the palette's menu graph.

All action kinds use the [shared editor](../../crates/mimux-browser/src/views/terminal/ui/action_form.rs) and [update operation](../../crates/mimux-application/src/terminal_actions/update_terminal_action.rs). Built-in behavior is fixed, while appearance and placement are editable. Updates from the editor include the observed configuration to reject stale edits. Appearance applies across profiles and devices. An absent appearance uses defaults; an explicit appearance with an empty label displays only the icon, retaining the built-in's localized accessible name. Reset restores defaults through the same update operation.

[Shared action presentation](../../crates/mimux-browser/src/views/terminal/terminal_actions.rs) applies the saved configuration to the palette, keybar, catalog, and pickers.

## Activity and quick-read

Attention notices use a separate `/ws/activity` connection and shared server monitoring of tmux sessions.
The [server monitor](../../crates/mimux-server/src/terminal_activity.rs) owns workers and subscriptions; the [attention tracker](../../crates/mimux-server/src/terminal_activity/attention.rs) decides when a session's attention version advances.
A version advances when a bell arrives, when the number of panes running a non-shell command drops, or when output stays quiet long enough to settle; output alone never advances it.
The per-pane foreground process comes from the periodic `list-panes` scan, and the [tmux adapter](../../crates/mimux-infra/src/tmux/activity.rs) reports it without hooks or shell integration.
[Browser activity state](../../crates/mimux-browser/src/views/terminal/terminal_activity.rs) determines which session is being viewed.
The [notice model](../../crates/mimux-browser/src/views/terminal/terminal_model/terminal_activity_notices.rs) compares attention versions, treating initial observations and changed generations as a baseline rather than a new notice.
Shell lifecycle does not provide tmux activity monitoring.

Web push extends the same attention signal to devices away from the app.
A project's `push_notifications` setting is tri-state: it follows the device by default, so every project pushes once a device subscribes, and a project can be disabled explicitly. [List push targets](../../crates/mimux-application/src/push_notifications/list_push_targets.rs) is empty until a device registers a subscription, and subscription changes reload it; the monitor watches the sessions of every target even when no client is connected, so the tmux scan runs whenever a subscriber or a target needs it. Project updates select fields through `ProjectChanges`, whose `SetField` and `PatchField` values replace, clear, or leave each field alone.
The [push gate](../../crates/mimux-server/src/terminal_activity/push_gate.rs) admits one push per session per unviewed stretch: a client reports its viewed session in the activity subscribe frame, and a session viewed by any client neither pushes nor stays outstanding.
Delivery goes through [send attention push](../../crates/mimux-application/src/push_notifications/send_attention_push.rs) and the [web push adapter](../../crates/mimux-infra/src/web_push.rs), which signs with the server VAPID key and encodes a declarative Web Push payload; dead subscriptions are forgotten on a 404 or 410.
Devices subscribe from the system settings screen through [push device](../../crates/mimux-browser/src/views/settings/push_device.rs), and the [service worker](../../crates/mimux-browser/pwa/sw.js) shows the payload and opens the session on browsers without declarative support.

Quick-read detects file candidates in terminal output, resolves them through the session's working directory and filesystem, and retains recent files per logical session.
Detection consumes the same byte stream for tmux and direct shells. Only relative-path resolution needs a live working directory: the tmux adapter inspects its active pane, while a direct shell inspects its process directory. The server coalesces output candidates for one second into a bounded batch of the newest distinct tokens and performs at most one directory lookup per batch, with no lookup while idle or for absolute and home-relative paths alone.
Start at [application quick-read](../../crates/mimux-application/src/terminal/quick_read.rs) for detection and recording, or [the server bridge](../../crates/mimux-server/src/recent_files.rs) for worker lifetime and delivery.
The [terminal quick-read UI](../../crates/mimux-browser/src/views/terminal/ui/terminal_quick_read.rs) consumes the shared file-read entity described in [Files feature](files.md).

## Preserve stream ownership

Keep terminal target decisions in application operations and byte/event pumps in the server.
Give each bridge one cancellation owner, join spawned work, and keep blocking I/O and process teardown off asynchronous workers.
Keep queues, admission, waits, and shutdown bounded; use [stream limits](../../crates/mimux-server/src/stream/limits.rs) and the wire types as the authority for current values.
In the browser, retain session generation checks so an obsolete runtime cannot update a replacement session.

## Verify the affected behavior

Use `just test -p mimux-application terminal::` for application feedback.
Exercise stream contracts through [terminal endpoint tests](../../crates/mimux-server/tests/terminal_endpoints.rs), activity and push delivery through [activity tests](../../crates/mimux-server/tests/terminal_activity.rs), and persisted tab intent through [tab persistence tests](../../crates/mimux-server/tests/profile_terminal_tabs_persistence.rs).
Follow [Verification](verification.md) for browser interaction checks and the required finishing commands.

## Terminal layouts

The workspace at `/settings/terminal/layout` selects a layout and edits its Keybar, Menu, and Controls in place. Mobile layout choices share one horizontal row. The star beside Save changes the default immediately; it is separate from the layout being edited. Each layout choice reserves its star position.

The named setup chooser changes only that layout's keybar, menu, or control-arrangement reference. Its options use the stored titles without suffixes. Visited setup editors retain their arrangement drafts and scroll positions while switching tabs or layouts. Save applies to the visible setup. Shared-action dialogs save the definition everywhere it is used without saving the surrounding arrangement. Leaving the workspace checks all retained drafts.

The management dialog links to layout, keybar, menu, and shared-action catalogs for creation, renaming, appearance, placement management, and deletion. These routes remain directly addressable.

`terminal_layout` composes one root command palette menu, one `terminal_keybar`, and one `terminal_controls` arrangement, with a title, icon, and color. Titles are unique; setup combinations and appearance are reusable. Menus and keybars belong to the user and have independent editors under `/settings/terminal/layout/menus` and `/settings/terminal/layout/keybars`. The layout catalog and Details/Appearance forms live under `/settings/terminal/layout/layouts` and reuse the project form components.

`system_settings.default_terminal_layout_id` is required. `ProjectTerminalLayout` represents a project's nullable selection: NULL inherits the current default, while an explicit selection remains selected even if it was the default when saved. Runtime resolution uses the active terminal's project; standalone terminals inherit the default. Deleting a nondefault layout clears project selections and invalidates the project catalog. Referenced menus, keybars, controls, and the default layout cannot be deleted.

Migration 27 retains the existing profile setups as independent menus, keybars, and layouts. The `fun` setup becomes `personal`, and `personal` becomes the default. Existing projects inherit it. Profile creation and deletion no longer create or remove terminal setups.

## Floating controls

The Controls tab owns all floating input widgets and shared-action shortcuts. There is no separate directional-control preference in terminal settings. Its chooser creates and deletes reusable arrangements; the editor renames and arranges the selected one. Hidden- and shown-keyboard variants keep independent membership and coordinates, with one atomic Save and optimistic revision checks. Restore positions changes only the active draft variant and preserves its actions.

[The controls model](../../crates/mimux-models/src/terminal_controls.rs) owns the 12-control limit, validated reference dimensions, fixed footprints, snapping, collision rejection, and viewport projection. Runtime and editor use the same projection. Overflow stays reachable independently of the command-menu widget. Runtime resize never changes saved coordinates. Projection scales the available travel after subtracting each control footprint and edge spacing, so bottom and right placements stay at those edges. [The client binding](../../crates/mimux-browser/src/views/terminal/terminal_controls.rs) dispatches shared actions through the existing terminal-action handlers and selects the keyboard variant from application viewport tracking.

The editor measures the device terminal area using the shared safe-area, tab, and keybar tokens, independently of its own tool panels. Full-size and fitted previews share those logical coordinates. Keyboard calibration reads the settled application VisualViewport inset and stores the corresponding hidden/shown reference frames on Save; it needs no separate keyboard-height preference.

Migration 28 attaches existing layouts to a safe Default arrangement. SQLite retains each variant's terminal viewport and screen dimensions plus its placements; `terminal_layout_controls` binds arrangements to layouts. Shared action and arrangement references restrict deletion. The command-menu and quick-read surfaces remain mounted independently of their movable triggers so keyboard transitions do not dismiss active content.
