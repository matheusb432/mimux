# Client work

[Browser instructions](../../crates/mimux-browser/AGENTS.md) own source layout, modules, stylesheets, and framework guidance.
This guide owns navigation and shared product UI contracts.

## Connections and shared state

Every box of the workspace serves the same workspace, so the client calls whichever answers through one route: [the gateway](../../crates/mimux-browser/src/views/connections/gateway.rs) owns the box in use, its machine name, the boxes the app knows, and [the client route](../../crates/mimux-client/src/gateway_route.rs) that every `MimuxClient` clone, uploads included, resolves as each call starts.
Do not create clients for the box in use elsewhere, and build media and frame URLs from the gateway when they load: app frames remount and HTML previews reopen after a move or a credential change, since grants belong to the box and pairing that issued them.
[The known boxes](../../crates/mimux-browser/src/views/connections/workspace_boxes.rs) start from the page's box, named as stored, and learn the others from each box's authentication answer, which lists its workspace peers with the HTTPS origins they announced to it.
[The gateway monitor](../../crates/mimux-browser/src/views/connections/gateway_monitor.rs) checks the box in use in the background, rarely while a stream session to it is open and not on a page return that finds one opened since the page was hidden, since the session's closing reports a loss, chooses another at launch or after a confirmed outage under [the pure policy](../../crates/mimux-browser/src/views/connections/gateway_choice.rs), or the one the user picks in Connections once it answers, and moves the route in place; each move, and learning the name of the box in use, closes the stream session, invalidates every query, and reopens every stream through the foreground context's `reconnect`, without reloading.
[Moving between computers](connections.md#moving-between-computers) describes the contract, and [When a computer is off](../several-computers.md#when-a-computer-is-off) what the user sees.
[The device credential](../../crates/mimux-browser/src/views/connections/device_credential.rs) owns the one bearer credential the client sends every box, its fallback to the credentials older apps kept per computer, and their upgrade; [Pairing and credentials](connections.md#pairing-and-credentials) describes the contract.

Server APIs name the serving box's sessions with no host, so the client names every session by its machine and converts at its RPC and stream boundary with [the gateway machine](../../crates/mimux-models/src/terminal/remote_host.rs): requests name sessions relative to the box the call goes to, answers are named absolutely with the box that answered, as the route or the stream session recorded it, and "this machine" checks and labels compare with the box in use.
Feeds whose models stay relative, such as the agents feed, record the box their data came from and name sessions absolutely where they leave the feed.
URLs, persisted contexts, and the snapshot name sessions absolutely; a route or key without a host, as older URLs and push links have, names the box in use.
The app keeps its profile by its shared ID through [the chosen profile](../../crates/mimux-browser/src/views/profiles/chosen_profile.rs), and [gateway moves](../../crates/mimux-browser/src/app/gateway_moves.rs) close settings pages that name records by a box's own numbers.

The authentication check reloads a page whose own box reports another wire contract and no older build than the app's, at most once per contract in a tab, as [the pure decision](../../crates/mimux-browser/src/views/connections/contract_reload.rs) describes.
While the contracts differ, [the version notice](../../crates/mimux-browser/src/views/connections/version_notice.rs) uses the same [build order](../../crates/mimux-models/src/connections/build_identity.rs) as the reload decision.
The client and server combine the workspace version with `MIMUX_BUILD_COMMIT` and `MIMUX_BUILD_COMMITTED_AT_UNIX_SECONDS` at compile time.
The [authentication response](../../crates/mimux-wire/proto/mimux/v1/connection_service.proto) can carry a legacy commit without a version. It omits the identity when the build lacks a recorded commit.
The [service worker](../../crates/mimux-browser/pwa/sw.js) makes the same comparison from shell headers before the Rust client starts. Keep its ordering and the model consistent with [the update rules](connections.md#client-versions).
Before that reload, [the page](../../crates/mimux-browser/src/shared/app_shell.rs) has the service worker cache the new shell and its build assets, so a reload whose navigation falls back to the cache still starts the new client and downloads its bundle once.
Update app does the same with the box in use, which need not be the page's: the worker downloads that box's client across origins, which [the asset handler's cross-origin layer](../../crates/mimux-server/src/connections.rs) permits for pages of the box's site, and rebuilds each response as the page's own before caching it.
[The shared check](../../crates/mimux-browser/src/shared/wire_contract.rs) requests that authentication check when a stream receives a frame it cannot decode, and when a stream session's bootstrap or a reachability check reports another contract, which is how a page resumed after a deploy learns of it.
Every RPC takes its deadline from [the shared client's request helpers](../../crates/mimux-client/src/lib.rs), which size it for the slowest legitimate case: a request that names another host waits for that host's Mimux, and a file read for what it can return over a slow link; [the browser transport](../../crates/mimux-client/src/deadline.rs) aborts a fetch at its deadline, as tonic's channel ends native requests.
[The authentication gate](../../crates/mimux-browser/src/views/connections/authentication_gate.rs) renders the application during its first check when the pairing marker, the device credential, or a snapshot shows an earlier pairing, and otherwise holds the layout with the shared skeleton screen.
It pairs with the page's box, whose codes the app's address names, and keeps the credential the pairing returns.
Its first answer carries the upload limit to [the upload constraints](../../crates/mimux-browser/src/views/files/upload_file/constraints.rs), which request it on their own only from a box that did not report it.
Pairing and reachability checks share the short check deadline of the gateway policy; other RPCs keep their own.

[The snapshot store](../../crates/mimux-browser/src/shared/snapshot_store.rs) keeps one snapshot of the workspace, the protobuf messages of what Home and the tab rail render with every session named by its machine, and documents why it uses local storage and how it is bounded, versioned, and migrated from the snapshots it kept per server origin.
Each owner of that data restores its entry when it starts and follows its value: query owners seed the query cache and read it synchronously until their resource resolves, so the first frame draws the snapshot, and feeds start from it.
Each entry keeps when its value was current, and the store holds a restored entry as shown from the saved copy until its owner reports a box's answer through `refreshed` or goes, so the connection status says how long ago the oldest such entry was saved and a write keeps that entry's time; `just e2e-saved-data` runs [the saved data check](../../benchmarks/browser/src/bin/saved_data_check.rs), which reads that age in a phone-size browser.
A failed refresh keeps a query's last answer through `latest_answer`, and feeds keep known data across stream reconnects; the connection status, not greyed content, says the data is stale.
Without a snapshot, Home draws placeholders from [the skeleton primitive](../../crates/mimux-browser/src/shared/ui/skeleton.rs) with the geometry of the content they stand for.

[The connection status](../../crates/mimux-browser/src/views/connections/connection_status.rs) classifies the pairing check, the other boxes' reachability, the box the app moved off, and the snapshot's staleness, and tracks a retry's outcome, in pure decisions.
[Its indicator](../../crates/mimux-browser/src/views/connections/connection_status_indicator.rs) wires them to the application: it provides the status every screen's [app bar](../../crates/mimux-browser/src/shared/ui/app_bar.rs) shows at its end, so it covers no content and leaves the title its room, the tone the tab rail's Home button marks, and the details it opens.
[Its presentation](../../crates/mimux-browser/src/views/connections/connection_status_mark.rs) draws [the shared status mark](../../crates/mimux-browser/src/shared/ui/status_mark.rs), a round icon button whose label carries the words; Connections lists the computers this app can call through [the boxes list](../../crates/mimux-browser/src/views/connections/workspace_boxes_list.rs).

[Terminal availability](../../crates/mimux-browser/src/views/terminal/available_terminal_sessions.rs) follows remote snapshots while visible and refreshes listings on foreground, unless [the activity stream](../../crates/mimux-browser/src/views/terminal/terminal_activity.rs) hears this machine's sessions, as on tmux; it then refreshes them when the sessions it hears move, including across a reconnect.
Keep local RPC and remote snapshot generations separate so late reads cannot undo observations or session mutations.
[SSH host inspection](../../crates/mimux-browser/src/views/connections/remote_ssh_hosts.rs) reuses this owner.
[The host wakes](../../crates/mimux-browser/src/views/connections/host_wake.rs) own the wakes the app asks for and follow that owner's listings, and the terminal and Computers share [the Wake button and progress display](../../crates/mimux-browser/src/views/connections/host_wake_action.rs) across workspace and relay requests.
The gateway keeps the wake relay the box in use names in its authentication answer through [the kept relay](../../crates/mimux-browser/src/views/home_phone/kept_relay.rs), which also learns the listener and certificates the relay reports and owns their storage and migration.
The status mark, [app frames](apps.md#frame-messages) and [Connections](../../crates/mimux-browser/src/views/connections/wake_relay.rs) open [Computers](../../crates/mimux-browser/src/views/home_phone/home_phone_view.rs) at `/home-phone`.
[Its session](../../crates/mimux-browser/src/views/home_phone/relay_session.rs) reaches the relay directly through [the protocol-free WebTransport layer](../../crates/mimux-browser/src/shared/web_transport.rs). The lock screen shows [the phone's computer cards](../../crates/mimux-browser/src/views/home_phone/computer_card.rs) from this session without reading the workspace. When unlocked, [the workspace view](../../crates/mimux-browser/src/views/home_phone/workspace.rs) combines the phone's checks with the serving box's answers by computer name and selects the Wake action. The status details follow the cards.
[The device lock](../../crates/mimux-browser/src/views/connections/device_lock.rs) wraps the gateway shell in `AppShell`, so nothing of the app, neither its saved snapshot nor its streams, runs while a device with a passcode is locked; it owns when the lock changes, [the marker](../../crates/mimux-browser/src/views/connections/device_lock/passcode_marker.rs) with the workspace keys it forgets and the workspace storage their owners write them through, which a device with the marker does not get, [the tab's unlock and when it no longer counts](../../crates/mimux-browser/src/views/connections/device_lock/kept_unlock.rs), and [which boxes an unlock tries](../../crates/mimux-browser/src/views/connections/device_lock/unlock.rs).
The route carries the unlock to every box and reports a refusal of a locked device from the box in use, which locks the app again; calls the app sends apart from the client, such as the preview mount, send `Gateway::unlock_header` and report through `Gateway::report_device_locked` with the box they called.
[The connection log](../../crates/mimux-browser/src/views/connections/connection_log.rs) at the end of Connections reads, once opened, the last day of this device's [client events](backend.md#diagnostics) from the box in use: its counts of connections opened, lost in use or away, failed, moves, errors, and crashes, and its latest events, with what waits to be sent.

[The service worker](../../crates/mimux-browser/pwa/sw.js) waits briefly for the server's shell, then falls back to the shell it holds, so a failed or slow launch starts at once and cannot start an older deployment; holding none, it waits for the server.
It holds the newest shell any box returned, ordered by the build [the server](../../crates/mimux-server/src/http/assets.rs) names on each shell, and starts it in place of a server shell of an older build.
It replaces the held shell only once its cache holds every file the new shell loads, one update at a time, so an update cut short leaves the held shell able to start offline; the page's request for a build file and an update that needs it share one download, and the worker bounds its own downloads, so a box that stops answering cannot stall the updates.
A window started from that fallback reloads once the server returns a different shell that is not older.
[Its tests](../../crates/mimux-browser/pwa/tests/sw_test.js) run it against an in-memory cache and network under `bun test`, which `just test` runs.
After changes to Update app or to how the worker caches shells, run `just e2e-app-update`. [The runner](../../benchmarks/browser/src/bin/app_update_check.rs) opens the app in headless Chromium at phone size, with a debug server built with a fixed build identity. It switches to a second box that exists only in the browser and serves that box’s client through Playwright’s experimental service worker routing. The runner uses Update app to install the second box’s higher release, whose commit is older. It verifies that the app at the debug server’s address starts the new client in place of the server’s older shell and uses the policy sent by the second box. On failure, it saves a screenshot and the server log under `.artifacts/app-update-check/`.
After changes to how the worker starts or replaces the shell it holds, run `just e2e-app-launch`: [the runner](../../benchmarks/browser/src/bin/app_launch_check.rs) evicts the worker's copy at phone size in headless Chromium and checks that a launch waits for a server slower than the worker's wait, then serves a deploy whose build files fail and checks that a launch with the server unreachable starts the previous client, and leaves a failure's screenshot and the server logs under `.artifacts/app-launch-check/`.
Service-worker activation finishes after cache cleanup; it must not await page navigation, whose fetches wait for activation.

## Workspace navigation

[Workspace routes](../../crates/mimux-browser/src/app/workspace_route.rs) own project, context-slot, section, and query values.
Share their constants across declarations, parsing, and URL construction.
Keep fixed section parsing in `const fn`; slot numbers, project validation, app IDs, and URL decoding run at runtime.
A slot that names a machine resolves once the box the app calls has named itself, since only then is it known whether that machine is this box.
Slots number a project's sessions from 1. For example, `…/projects/ink/2/terminal` opens the second session on the box the app calls, and `…/projects/ink/cedar:2/terminal` opens the second session on the host named `cedar`.
A session's [tool companions](terminal/browser-controls.md#tool-companions) show in its tab and have no slot of their own.
A configured app's section is `apps/<id>`, with a `link` query naming where its frame is; only app sections carry it, and an unusable link opens the app's root rather than failing the route.
Project settings keep the `settings` route segment, but no drawer mode selects them: the gear at the end of the tab rail, which [the terminal tabs](../../crates/mimux-browser/src/views/terminal/ui/terminal_tabs.rs) show while the active context belongs to a project, pushes the context's settings route.

[Project workspace](../../crates/mimux-browser/src/app/project_workspace.rs) retains each context's selected section and Files state while project settings and referenced layouts remain shared.
It remembers, for this page only, the route each context showed before the gear opened its settings: the settings app bar's back, and the gear tapped again, go back in history while the gear's entry is the one shown, so the browser's back lands in the same place, and otherwise navigate to the remembered route, or to Terminal after a reload.
Section changes retain terminal runtimes, file locations, and app frames; selecting an app's section returns to the link its frame in that context last reported.
[Workspace resume](../../crates/mimux-browser/src/app/workspace_resume.rs) restores the previous project's section, or an app's standalone screen, an app at its link, unless the user returned Home; where the workspace moved on its own off a tab on an away host, it keeps the location it moved from, so the next launch returns there once the host answers.
[Apps](apps.md#places-and-frames) describes the app frames, their mount lifetime, and the standalone `/apps/<id>` screen.

[Session navigation](../../crates/mimux-browser/src/views/terminal/terminal_navigation.rs) owns horizontal destinations; [rail gestures](../../crates/mimux-browser/src/views/terminal/terminal_rail_gesture.rs) and [scrub feedback](../../crates/mimux-browser/src/shared/ui/tab_rail/scrub.rs) own gesture lifecycle and feedback.
Content swipes and navigation controls select the adjacent running session within open projects in rail order without wrapping, including closed session tabs, crossing project boundaries after the last or before the first running session of an open project; until the session listing arrives they step through open sessions.
Content stays stationary until release; feedback previews the destination in the rail without mounting its view.
Content swipes and rail drags skip closed projects; tapping a closed project tab reopens it.
With swipe preview disabled, content swipes still select one adjacent running session, while rail gestures only scroll.
Holding a gesture must not navigate or recenter.
The rail opens with the active tab already centered. Selecting a visible tab keeps the rail still. A clipped tab scrolls just far enough into view. A completed content swipe or preview drag centers the destination on release. Manual scrolling stays under user control between activations.
Pending indicators keep fixed geometry and map progress linearly to opacity, with one active underline or session segment.
Home remains fixed beside the scrolling rail.
The rail lists profile projects, then other active projects with open contexts, then standalone sessions, and ends with the marks of away hosts, as [Host outages in clients](connections.md#host-outages-in-clients) describes.
Opening a project outside the profile keeps its workspace controls and browser-local selected context without changing profile membership; its extra rail entry leaves when the last context closes.

[View transitions](../../crates/mimux-browser/src/shared/view_transition.rs) animate switches as [their stylesheet](../../crates/mimux-browser/src/shared/view_transition.scss) draws them.
A deeper screen rises as its parent recedes. A history traversal back, an app bar's back, Home, and the gear's return lower the current screen and bring its parent forward. Computers follows this motion from both the workspace and the lock screen. Locking and unlocking discard any outgoing snapshot and pending switch.
Session switches slide the shown content toward the destination's side of the rail, as [the terminal view](../../crates/mimux-browser/src/views/terminal/terminal_view.rs) decides for the workspace's controls, while the rail, keybar, and floating controls crossfade in place. Section changes and opening folders within Files crossfade.
Navigations name their animation through `use_switching_navigate`. Launch restores, redirects, unchanged routes and switches under a reduced-motion preference apply at once. A second navigation applies a pending update before comparing destinations. A browser traversal takes precedence and keeps the browser's own animation when it supplies one.

[The drawer](../../crates/mimux-browser/src/views/terminal/ui/terminal_tabs/drawer.rs) overlays content without reducing terminal height and exposes context selection and, through its chevron handle, [the section row](../../crates/mimux-browser/src/views/terminal/ui/terminal_tabs/drawer_modes.rs): Terminal, Files, and one section per configured app, each as its icon or mark over its short name on one line, with the shown section's guide at the row's end.
[The terminal's top inset](../../crates/mimux-browser/src/views/terminal/terminal_session_renderer_host.scss) keeps its first line below the closed handle, which wears the guide's mark until the user opens the guide.
A context's tab wears the mark of the app it shows, in the rail and among the drawer's contexts.
Holding a context opens its action menu; deletion requires choosing Delete, and tapping another context dismisses the menu.
Standalone sessions expose terminal controls only.
[Server-scoped settings](../../crates/mimux-browser/src/views/settings/system_settings.rs) follow the server's settings stream while the page is visible, so changes from another client apply without a reload.
The settings owner applies stream snapshots and generation-checked fallback reads; save handlers request reconciliation without replacing the shared snapshot with their responses.
[Catalog changes](../../crates/mimux-browser/src/app/catalog_changes.rs) follow the server's catalog stream while the page is visible and invalidate the cached profile, project, and terminal configuration queries each update names, so another client's changes apply without a reload.
Each opening sends the catalog revisions of the latest update, or before the first one the page's age, so [the server](../../crates/mimux-server/src/catalog_revisions.rs) names only the catalogs changed while the page was hidden, disconnected, or loading; while the stream stays down, they reload on a timer instead.
Queries of those catalogs use [the catalog query options](../../crates/mimux-browser/src/app/catalog_changes.rs), which keep them fresh and cached until catalog changes name them, so a remount or a return to the page reads none of them again.
Feeds whose updates are whole snapshots (system settings, remote hosts, profile tabs, and the agents and app items summaries) reopen naming the fingerprint of the update they hold through [a held feed](../../crates/mimux-browser/src/shared/streaming/held_feed.rs), and [the server](../../crates/mimux-server/src/webtransport/held_updates.rs) answers `unchanged` instead of resending it; a feed forgets the update once anything else replaces its state.
Feeds reopen their streams through [the shared session](../../crates/mimux-browser/src/shared/streaming.rs), whose [retry policy](../../crates/mimux-browser/src/shared/streaming/reconnect_backoff.rs) holds every feed while the session cannot open; a feed's own reconnect delay resets only after its stream stayed open.
Feeds implement [a visible feed](../../crates/mimux-browser/src/shared/streaming/visible_feed.rs) for their requests and updates, and its `follow_while_visible` follows the stream while the page is visible, replaces it on each return, reconnect, or change of what the feed selects, stops it when its owner unmounts, reopens it with that backoff, and requests the shared check above when the stream fails with data loss or carries an update the feed cannot decode; a new feed implements it rather than its own effect and retry loop.
[The profile tabs](../../crates/mimux-browser/src/views/terminal/profile_terminal_tabs.rs) keep their own loop, since their stream waits for the active profile and opens faster after a return, and request the check through the same function.
Feed streams ask for [stream-wide compression](../../crates/mimux-wire/src/feed_frames.rs) when the session's bootstrap offers it, so a server that predates it keeps sending plain updates; native clients do not ask.
A held feed's fingerprint covers the update as encoded before compression, so it matches whether the stream that delivered it or the one that reopens it is compressed.
[Push registration](../../crates/mimux-browser/src/views/settings/push_device.rs) bounds its service-worker readiness wait and resolves unavailable readiness through the existing browser fallback.

## Profile and project management

[The picker](../../crates/mimux-browser/src/views/terminal/terminal_picker_view.rs) owns Home's profile switching, profile creation, Manage profile, Projects, Browse files, and Other sessions entries.
[Home's project activity](../../crates/mimux-browser/src/views/terminal/home_projects.rs) lists the active profile's unpaused projects and files activity outside them under Other.
Projects and Other with activity come first, ordered by their first row as mimux-gui's Agents sidebar would list it, and idle projects follow in profile order; the tab rail keeps profile order.
Project headings open their selected workspace context; agent and app rows stay expanded beneath them, including review actions.
A project without activity keeps a plain list row's height, and one with activity becomes a card around its heading and rows.
[Home membership changes](../../crates/mimux-browser/src/views/terminal/home_membership.rs) save immediately. Swipe a heading left to the halfway mark or use its minus button on hover or keyboard focus. The project leaves Home while removal is pending, and its activity moves to Other. A failed removal restores the row and reports the error.
The [heading](../../crates/mimux-browser/src/views/details/details_project.rs) and its removal label move together. The pointer handler writes the transform directly during a swipe and clears it on release or cancellation. CSS handles the return transition. Keep the row's size stable so the browser can reuse what it drew.
Each successful removal offers Undo. The server checks the remaining project order before restoring the old position. On an order conflict, Undo appends the project to the original profile.
[Add project](../../crates/mimux-browser/src/views/terminal/home_add_project.rs) opens a searchable sheet below the list. Search covers the catalog while the list renders rows in batches ahead of scrolling. The sheet stays open across additions, offers the catalog’s creation form, and disables additions at the [profile limit](../../crates/mimux-models/src/profiles/projects_draft.rs). Projects hidden from the active list, including paused members, count toward capacity.
`just e2e-home-projects` checks swipes, Undo and the add sheet in headless Chromium and WebKit. Chromium also covers live activity moving to Other, desktop controls and dismissing or confirming Close all tabs. The Linux WebKit fixture lacks the WebTransport connection for live activity.
The retired `/details` and `/agents` routes redirect to Home.
[Apps](apps.md#home-activity) owns the feed sources and matching.
[The agents feed](../../crates/mimux-browser/src/views/agents/agents_feed.rs) follows the agents' summary, which holds their counts and session marks, and [the app items feed](../../crates/mimux-browser/src/views/details/app_items_feed.rs) each app's counts; each follows its details while Home calls `show_details`, on the shared streaming session.
Home joins live agents with thread history through [the shared lifecycle zones](../../crates/mimux-models/src/agents/thread_zones.rs) and renders [thread rows](../../crates/mimux-browser/src/views/agents/agent_thread_row.rs); [the grouping](../../crates/mimux-browser/src/views/details/details_groups.rs) files agents and items under projects and builds their summaries.
Each project orders needs you, with failed turns after what waits, to review, working, then settled app items. Review rows stay at full opacity. Close also appears on failed rows with no running subagents; it records a review without killing the session, and new activity revives the thread.
[The Closed list](../../crates/mimux-browser/src/views/details/details_lifecycle.rs) sits below the projects, labels each row's project, and lists the newest closed threads within [the shared bound](../../crates/mimux-models/src/agents/thread_history.rs). It starts collapsed and remembers expansion in this browser. Reopen returns a thread to its active zone.
Its search field runs [the closed thread search](../../crates/mimux-browser/src/views/agents/closed_thread_search.rs), which asks `ListClosedAgentThreads` with the typed words once typing pauses, lists the threads it found in place of the newest, with Reopen and Resume, a page at a time, and drops a found thread once it reopens; `just e2e-closed-search` checks it in headless Chromium.
[Resume](../../crates/mimux-browser/src/views/agents/agent_resume_dialog.rs) checks the ended thread’s session when the confirmation dialog opens. The dialog shows the host, directory, and command, and offers Open session if the session is still running. After a successful resume, the browser adds the confirmed session to its available sessions and opens it through normal tab persistence without waiting for a remote catalog refresh.

Clicking an agent row opens its session, except when the click is on another button or ends a drag that selected text. The row heading remains a focusable button for keyboard and screen reader users. When an agent needs input, the row shows its request and answers inline. If the user [typed an answer](terminal/agents.md) and the question dialog is still open, the row replaces the answer options with a message explaining that state. Open terminal takes the user to the session to finish answering.
[Home's phone card switch](../../crates/mimux-browser/src/views/phone_card/phone_card_switch.rs) turns [the phone card](backend.md#phone-card) on or off from the app bar, lit while the card shows, and follows [its stream](../../crates/mimux-browser/src/views/phone_card/phone_card_feed.rs), so a switch from the CLI or the card's own end shows there too.
It is present while the box in use reports a card to switch, so a box without the key or a server without the card has none.
One request runs at a time, and one that leaves the card off after a failure, or fails itself, shows a toast with [the reason and the updates left](../../crates/mimux-browser/src/views/phone_card/phone_card_request.rs).
[Manage profile](../../crates/mimux-browser/src/views/profiles/profile_settings_view/profile_detail.rs) keeps a draft for reordering projects by their grips and saving membership changes together. It also offers layout selection and expandable appearance and details sections.
Projects opens the catalog for creation, editing, and deletion.
The Profiles overview route redirects to Home.

## Git and tasks modules

The client reaches the git and tasks modules' services through [the shared client](../../crates/mimux-client/src/lib.rs) and follows their changes on the shared streaming session, which mimux-server feeds from [each module in process](../../crates/mimux-server/src/webtransport/modules.rs); a module's failure reads in its own words through [the module status message](../../crates/mimux-browser/src/shared/grpc.rs).
[Home's Branches section](../../crates/mimux-browser/src/views/git/home_branches.rs) sits below the projects and shows the git module's [branch state](git/project-status.md#branch-state) of the default scope's projects: [its rows](../../crates/mimux-browser/src/views/git/branch_rows.rs) list the checkouts with something to see and count the rest as up to date, its heading counts the rows and those with a branch to push, Push pushes one branch to GitHub, Push all lists what its dry run would push and what push-all exclusions leave out before pushing, and a branch either one pushed shows GitHub caught up until the stream next reports its project; the section remembers its fold in this browser, and push outcomes arrive as toasts.
Each time the section comes into view, as Home mounts or the page returns to the foreground, [its feed](../../crates/mimux-browser/src/views/git/branches_feed.rs) asks the server to [fetch from GitHub](git/project-status.md#branch-state).
The Tasks terminal action shows [the project's active pwf tasks](../../crates/mimux-browser/src/views/tasks/tasks_sheet.rs) as pwf folds them into groups and blockers, read again after each change to the project's tasks, in a [glass sheet](../../crates/mimux-browser/src/shared/ui/glass_sheet.rs) over the context's terminal: it opens at half height, drags to full height, and closes by dragging down, tapping outside, or pressing the action again, which shows lit while the sheet is open.
The Terminal section's route carries the sheet in its `tasks` query and the opened task in its `task` query, and [the workspace](../../crates/mimux-browser/src/app/project_workspace.rs) pushes each as a history entry, so the browser's back closes them; URLs of the retired Tasks section open the Terminal section with the sheet shown.
[The task's view](../../crates/mimux-browser/src/views/tasks/task_detail.rs) renders its body as Markdown with any HTML shown as text and [only the web links and images](../../crates/mimux-browser/src/views/tasks/task_markdown.rs) that [the Markdown preview rules](../../crates/mimux-models/src/file_preview/markdown.rs) allow, and its Start opens the session panel on that task alone.
Holding a task in the list [marks it](../../crates/mimux-browser/src/views/tasks/task_marks.rs) for one session and raises the sheet to full height; while any task is marked, a tap marks or unmarks a task instead of opening it, and the head counts the marks beside Cancel.
Marks stop at [the tasks one session takes](tasks/session.md#contracts), tasks the list no longer shows lose theirs, and the rest last until Cancel, the sheet closing, or the session starting.
[The floating Start](../../crates/mimux-browser/src/views/tasks/task_session_start.rs) grows into [the session panel](../../crates/mimux-browser/src/views/tasks/task_session_panel.rs), which lists the marked tasks in the list's order, each with a button that unmarks it.
The panel offers [pwf's session choices](../../crates/mimux-browser/src/views/tasks/session_choices_form.rs), which it reads again at each opening while the previous reading shows: Agent and Effort rows whose tap opens a menu beside them of pwf's default and each agent, agent:account, or effort, a Model field, pwf's snippets as toggles with the worktree snippet `w` first, and a prompt pushed to the agent.
A choice left to pwf shows the value pwf uses, marked default, such as the effort of the model the session runs.
The choices start as [the last started session left them in this browser](../../crates/mimux-browser/src/views/tasks/session_choices.rs), without its prompt and without what pwf no longer offers, and the Model and prompt fields suggest the values started sessions used.
Below them the panel shows the exact `pwf session` command, or why the typed model or prompt makes none, and its Start [runs the command](../../crates/mimux-browser/src/views/tasks/start_task.rs) in a new session of the project on the context's machine and opens it.
After changes to marking or starting tasks, run `just e2e-task-session`: [the runner](../../benchmarks/browser/src/bin/task_session_check.rs) marks two tasks at phone size in headless Chromium against a debug server on a private tmux with a stand-in pwf, picks an agent, an effort, and the worktree snippet, checks the command and the arguments pwf receives, then checks that another task's own Start begins with those choices, and leaves a failure's screenshot, accessibility tree, and server log under `.artifacts/task-session-check/`.

## Headers and controls

Use [PageTitle](../../crates/mimux-browser/src/shared/ui/page_title.rs), including through [AppBar](../../crates/mimux-browser/src/shared/ui/app_bar.rs), for headings.
Generic titles lead with text; leading icons identify a project or profile.
Use `PageTitleHelp` for concise guidance with the unframed help icon and a full touch target.

Buttons and list rows show a pressed state, which iOS applies only because the application listens for touches.
`Button`'s `loading` shows a spinner and keeps the label legible; clear a previous error when its work starts again, so a repeated failure reads as a new outcome.

Keep selection and favorite indicators mounted so updates do not move adjacent content.
Use [ColorInput](../../crates/mimux-browser/src/shared/ui/color_input.rs) for custom colors.
It owns the spectrum dialog, keyboard sliders, hex entry, and per-frame update batching.
Keep appearance previews mounted and update their color styles without rebuilding icons.
Use [StarIndicator](../../crates/mimux-browser/src/shared/ui/star_indicator.rs) for favorites.
Display saved setup titles verbatim; field labels identify keybars and menus without title suffixes.
The keybar uses swipe scrolling and full-height keys.
Command-palette actions use round icon controls, with Close or Back in the center.

## Content security policy

[The server](../../crates/mimux-server/src/http/assets.rs) sends the HTML shell with a content security policy that runs only the page's own script files and explains what else the page may load.
[The client's loader](../../crates/mimux-browser/pwa/app-start.js) starts the client from the build's files, which [the Trunk configuration](../../crates/mimux-browser/Trunk.toml) names on its element, and [the service worker](../../crates/mimux-browser/pwa/sw.js) keeps the policy on the shell it holds, including one from another box, whose server [lets it read the policy](../../crates/mimux-server/src/connections.rs).
After changes to the policy, the shell's scripts, or where the page loads from, run `just e2e-content-security`: [the runner](../../benchmarks/browser/src/bin/content_security_check.rs) opens a debug server's app in headless Chromium at phone size, follows a stand-in app's item from Home over WebTransport into the app's frame, fails on any refusal the browser reports, and leaves a failure's screenshot and the server log under `.artifacts/content-security-check/`.

## Zoom

[The HTML shell](../../crates/mimux-browser/index.html) and [its document styles](../../crates/mimux-browser/index.scss) disable browser page zoom, which would break the fixed-height layout and keyboard tracking.
Content that benefits from magnification zooms inside its own scroller through [shared zoom gestures](../../crates/mimux-browser/src/shared/zoom.rs), so closing it cannot leave the app zoomed.

## Dialogs

Use [DialogModal, DialogSheet, or ConfirmationDialogContent](../../crates/mimux-browser/src/shared/ui/dialog.rs) for the shared native dialog surface.
They provide the header, scrolling body, fixed actions, motion, and focus handling.
Supply the header X's localized `close_label`; `on_close` performs cleanup after the closing animation, including programmatic closes.
`close_disabled` blocks X, Escape, and backdrop dismissal while work is pending.
The app-level `DialogNotificationProvider` keeps toasts inside the active modal.

Place actions in a direct `<DialogActions slot:actions>` child. Prefer [IconButton](../../crates/mimux-browser/src/shared/ui/icon_button.rs) controls.
Give icon buttons localized accessible labels and fixed geometry across idle, pending, and saved states. When an icon could also mean dismissal, use a [Button](../../crates/mimux-browser/src/shared/ui/button.rs) with visible confirmation text, as in Close all tabs.
Use `LuSave` for saving, `aria_busy` during icon button submission, and the control’s danger tone or variant for destructive actions.
Dismiss through X, Escape, or the backdrop; do not add a second Cancel footer action.
Use `form_id` to associate a fixed submit action with a body form.

Dialog content stays mounted between openings.
Initialize drafts on opening when cancellation must discard edits.
Long pickers and forms use the expanded surface with loading, empty, and error states for asynchronous content.
[BottomShelf](../../crates/mimux-browser/src/shared/ui/bottom_shelf.rs) shares the modal layer for file previews and retains its drag gesture and header selector.

For nonmodal menus and help panels, [use_presence](../../crates/mimux-browser/src/shared/ui/disclosure.rs) keeps the panel mounted during its exit. Set `inert` when it closes to start [the transition](../../crates/mimux-browser/src/shared/styles/_mixins.scss) and prevent further interaction.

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

Use [Verification](verification.md#client-and-browser-changes) for served-browser checks.
