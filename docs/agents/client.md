# Client work

[Browser instructions](../../crates/mimux-browser/AGENTS.md) own source layout, modules, stylesheets, and framework guidance.
This guide owns navigation and shared product UI contracts.

## Connections and shared state

[Computer selection](../../crates/mimux-browser/src/views/connections/computers.rs) chooses the computer the client calls before the application mounts, through [the launch gate](../../crates/mimux-browser/src/views/connections/computer_launch.rs); [the reachability monitor](../../crates/mimux-browser/src/views/connections/computer_monitor.rs) reloads on another computer after an outage.
Keep failover decisions in [the pure policy](../../crates/mimux-browser/src/views/connections/computer_failover.rs); [When a computer is off](../connections.md#when-a-computer-is-off) describes the user-facing contract.
Switching computers reloads the page, because the client, query caches, and stream session belong to one computer.
The authentication check reloads a page whose own computer reports another wire contract, at most once per contract in a tab, as [the pure decision](../../crates/mimux-browser/src/views/connections/contract_reload.rs) describes; a page calling another paired computer only shows the version notice.
Streams that receive a frame they cannot decode request that check through [the shared context](../../crates/mimux-browser/src/shared/wire_contract.rs) before reconnecting.
Every RPC takes its deadline from [the shared client's request helpers](../../crates/mimux-client/src/lib.rs), which size it for the slowest legitimate case: a request that names another host waits for that host's Mimux, and a file read for what it can return over a slow link; [the browser transport](../../crates/mimux-client/src/deadline.rs) aborts a fetch at its deadline, as tonic's channel ends native requests.
The launch check's answer for the chosen computer is [the authentication gate's](../../crates/mimux-browser/src/views/connections/authentication_gate.rs) first check, and the gate's first answer carries the upload limit to [the upload constraints](../../crates/mimux-browser/src/views/files/upload_file/constraints.rs), which request it on their own only from a computer that did not report it.

[Terminal availability](../../crates/mimux-browser/src/views/terminal/available_terminal_sessions.rs) follows remote snapshots while visible and refreshes listings on foreground.
Keep local RPC and remote snapshot generations separate so late reads cannot undo observations or session mutations.
[SSH host inspection](../../crates/mimux-browser/src/views/connections/remote_ssh_hosts.rs) reuses this owner.

[The service worker](../../crates/mimux-browser/pwa/sw.js) falls back to the newest shell the server returned, so a failed or slow launch cannot start an older deployment.
A window started from that fallback reloads once the server returns a different shell.
Service-worker activation finishes after cache cleanup; it must not await page navigation, whose fetches wait for activation.

## Workspace navigation

[Workspace routes](../../crates/mimux-browser/src/app/workspace_route.rs) own project, context-slot, section, and query values.
Share their constants across declarations, parsing, and URL construction.
Keep fixed section parsing in `const fn`; slot numbers, project validation, app IDs, and URL decoding run at runtime.
A configured app's section is `apps/<id>`, with a `link` query naming where its frame is; only app sections carry it, and an unusable link opens the app's root rather than failing the route.
Project settings keep the `settings` route segment, but no drawer mode selects them: the gear at the end of the tab rail, which [the terminal tabs](../../crates/mimux-browser/src/views/terminal/ui/terminal_tabs.rs) show while the active context belongs to a project, pushes the context's settings route.

[Project workspace](../../crates/mimux-browser/src/app/project_workspace.rs) retains each context's selected section and Files state while project settings and referenced layouts remain shared.
It remembers, for this page only, the route each context showed before the gear opened its settings: the settings app bar's back, and the gear tapped again, go back in history while the gear's entry is the one shown, so the browser's back lands in the same place, and otherwise navigate to the remembered route, or to Terminal after a reload.
Section changes retain terminal runtimes, file locations, and app frames; selecting an app's section returns to the link its frame in that context last reported.
[Workspace resume](../../crates/mimux-browser/src/app/workspace_resume.rs) restores the previous project's section, an app's at its link, unless the user returned Home.
[Apps](apps.md#places-and-frames) describes the app frames, their mount lifetime, and the standalone `/apps/<id>` screen.

[Session navigation](../../crates/mimux-browser/src/views/terminal/terminal_navigation.rs) owns horizontal destinations; [rail gestures](../../crates/mimux-browser/src/views/terminal/terminal_rail_gesture.rs) and [scrub feedback](../../crates/mimux-browser/src/shared/ui/tab_rail/scrub.rs) own gesture lifecycle and feedback.
Content swipes and navigation controls select the adjacent running session within open projects in rail order without wrapping, including closed session tabs, crossing project boundaries after the last or before the first running session of an open project; until the session listing arrives they step through open sessions.
Content stays stationary until release; feedback previews the destination in the rail without mounting its view.
Content swipes and rail drags skip closed projects; tapping a closed project tab reopens it.
With swipe preview disabled, content swipes still select one adjacent running session, while rail gestures only scroll.
Holding a gesture must not navigate or recenter.
Activation centers the tab once; later manual scrolling stays under user control until another activation.
Pending indicators keep fixed geometry and map progress linearly to opacity, with one active underline or session segment.
Home remains fixed beside the scrolling rail.
The rail lists profile projects, then other active projects with open contexts, then standalone sessions.
Opening a project outside the profile keeps its workspace controls and browser-local selected context without changing profile membership; its extra rail entry leaves when the last context closes.

[The drawer](../../crates/mimux-browser/src/views/terminal/ui/terminal_tabs/drawer.rs) overlays content without reducing terminal height and exposes context selection, the Terminal and Files sections, and one section per configured app, with its mark and name, through its chevron handle.
A context's tab wears the mark of the app it shows, in the rail and among the drawer's contexts.
Holding a context opens its action menu; deletion requires choosing Delete, and tapping another context dismisses the menu.
Standalone sessions expose terminal controls only.
[Server-scoped settings](../../crates/mimux-browser/src/views/settings/system_settings.rs) follow the server's settings stream while the page is visible, so changes from another client apply without a reload.
The settings owner applies stream snapshots and generation-checked fallback reads; save handlers request reconciliation without replacing the shared snapshot with their responses.
[Catalog changes](../../crates/mimux-browser/src/app/catalog_changes.rs) follow the server's catalog stream while the page is visible and invalidate the cached profile, project, and terminal configuration queries each update names, so another client's changes apply without a reload.
Each opening sends the catalog revisions of the latest update, or before the first one the page's age, so [the server](../../crates/mimux-server/src/catalog_revisions.rs) names only the catalogs changed while the page was hidden, disconnected, or loading; while the stream stays down, they reload on a timer instead.
Feeds reopen their streams through [the shared session](../../crates/mimux-browser/src/shared/streaming.rs), whose [retry policy](../../crates/mimux-browser/src/shared/streaming/reconnect_backoff.rs) holds every feed while the session cannot open; a feed's own reconnect delay resets only after its stream stayed open.
[Push registration](../../crates/mimux-browser/src/views/settings/push_device.rs) bounds its service-worker readiness wait and resolves unavailable readiness through the existing browser fallback.

## Profile and project management

[The picker](../../crates/mimux-browser/src/views/terminal/terminal_picker_view.rs) owns Home's profile switching, profile creation, Manage profile, Projects, Browse files, and Other sessions entries.
[Home's project activity](../../crates/mimux-browser/src/views/terminal/home_projects.rs) lists the active profile's unpaused projects and files activity outside them under Other.
Projects and Other with activity come first, ordered by their first row as mimux-gui's Agents sidebar would list it, and idle projects follow in profile order; the tab rail keeps profile order.
Project headings open their selected workspace context; agent and app rows stay expanded beneath them, including review actions.
A project without activity keeps a plain list row's height, and one with activity becomes a card around its heading and rows.
The retired `/details` and `/agents` routes redirect to Home.
[Apps](apps.md#home-activity) owns the feed sources and matching.
[The agents feed](../../crates/mimux-browser/src/views/agents/agents_feed.rs) follows the agents' summary, which holds their counts and session marks, and [the app items feed](../../crates/mimux-browser/src/views/details/app_items_feed.rs) each app's counts; each follows its details while Home calls `show_details`, on the shared streaming session.
Home joins live agents with thread history through [the shared lifecycle zones](../../crates/mimux-models/src/agents/thread_zones.rs) and renders [thread rows](../../crates/mimux-browser/src/views/agents/agent_thread_row.rs); [the grouping](../../crates/mimux-browser/src/views/details/details_groups.rs) files agents and items under projects and builds their summaries.
The rows, projects, and app buttons stay presentational so the gallery's Home stories render them without feeds.
Each project orders needs you, with failed turns after what waits, to review, working, then settled app items. Review rows stay at full opacity. Close also appears on failed rows with no running subagents; it records a review without killing the session, and new activity revives the thread.
[The Closed list](../../crates/mimux-browser/src/views/details/details_lifecycle.rs) sits below the projects, labels each row's project, and lists the newest closed threads within [the shared bound](../../crates/mimux-models/src/agents/thread_history.rs). It starts collapsed and remembers expansion in this browser. Reopen returns a thread to its active zone.
[Resume](../../crates/mimux-browser/src/views/agents/agent_resume_dialog.rs) checks an ended thread's session on opening its custom confirmation, shows the host, directory, and command, and offers Open session if it still runs. A successful resume inserts the confirmed session into the browser's available sessions and opens it through normal tab persistence without waiting for a remote catalog refresh. The gallery's [lifecycle story](../../crates/mimux-browser/dev/stories/details/thread_lifecycle.rs) renders the production rows, disclosure, and dialog with invented data.
An agent's row has no Open button: a click anywhere on it outside another button opens its session, unless it ends a drag that selected text, and its head stays the focusable button keyboards and screen readers open it with; an agent that needs its owner shows its request and answers in place.
Manage profile combines layout selection and project membership; appearance and details expand in place.
Projects opens the catalog for creation, editing, and deletion.
The Profiles overview route redirects to Home.

## Headers and controls

Use [PageTitle](../../crates/mimux-browser/src/shared/ui/page_title.rs), including through [AppBar](../../crates/mimux-browser/src/shared/ui/app_bar.rs), for headings.
Generic titles lead with text; leading icons identify a project or profile.
Use `PageTitleHelp` for concise guidance with the unframed help icon and a full touch target.

Keep selection and favorite indicators mounted so updates do not move adjacent content.
Use [ColorInput](../../crates/mimux-browser/src/shared/ui/color_input.rs) for custom colors.
It owns the spectrum dialog, keyboard sliders, hex entry, and per-frame update batching.
Keep appearance previews mounted and update their color styles without rebuilding icons.
Use [StarIndicator](../../crates/mimux-browser/src/shared/ui/star_indicator.rs) for favorites.
Display saved setup titles verbatim; field labels identify keybars and menus without title suffixes.
The keybar uses swipe scrolling and full-height keys.
Command-palette actions use round icon controls, with Close or Back in the center.

## Zoom

[The HTML shell](../../crates/mimux-browser/index.html) and [its document styles](../../crates/mimux-browser/index.scss) disable browser page zoom, which would break the fixed-height layout and keyboard tracking.
Content that benefits from magnification zooms inside its own scroller through [shared zoom gestures](../../crates/mimux-browser/src/shared/zoom.rs), so closing it cannot leave the app zoomed.

## Dialogs

Use [DialogModal, DialogSheet, or ConfirmationDialogContent](../../crates/mimux-browser/src/shared/ui/dialog.rs) for the shared native dialog surface.
They provide the header, scrolling body, fixed actions, motion, and focus handling.
Supply the header X's localized `close_label`; `on_close` performs cleanup after the closing animation, including programmatic closes.
`close_disabled` blocks X, Escape, and backdrop dismissal while work is pending.
The app-level `DialogNotificationProvider` keeps toasts inside the active modal.

Place actions in a direct `<DialogActions slot:actions>` child as [IconButton](../../crates/mimux-browser/src/shared/ui/icon_button.rs) controls.
Confirmation and save actions are icon-only, with localized accessible labels and fixed geometry across idle, pending, and saved states.
Use `LuSave` for saving, `aria_busy` during submission, and `IconButtonTone::Danger` for destructive actions.
Dismiss through X, Escape, or the backdrop; do not add a second Cancel footer action.
Use `form_id` to associate a fixed submit action with a body form.

Dialog content stays mounted between openings.
Initialize drafts on opening when cancellation must discard edits.
Long pickers and forms use the expanded surface with loading, empty, and error states for asynchronous content.
[BottomShelf](../../crates/mimux-browser/src/shared/ui/bottom_shelf.rs) shares the modal layer for file previews and retains its drag gesture and header selector.

## Guided tours

[GuidedTour](../../crates/mimux-browser/src/shared/ui/guided_tour.rs) owns the overlay; views own their tour and anchor constants.
Start one short tour from the screen title's help icon and fold title help into its first step.
Pass it through `guide` on `AppBar` or `PageTitle`, leaving trailing slots for daily actions.
Routed settings use `RoutedAppBarConfig::with_guide`; the project drawer uses the active section's guide.
Tabbed screens pass a memo of the selected tab's tour.

Set targets' `data-tour` attributes from `GuidedTourAnchor` values.
The first rendered match receives the spotlight; missing targets center the card, so copy must work without a spotlight.
Anchor scrolling tab-rail containers to avoid moving the rail when revealing a target.
Read seen tours once when the control mounts and localize steps on starting.
Mount the dialog, listeners, effects, and timers only while the tour runs.

## Verification

Use [Verification](verification.md#client-and-browser-changes) for stories and served-browser checks.
