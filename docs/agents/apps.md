# Local apps

A local app serves HTTP/1.1 on a Unix socket only its user reaches; mimux lists the apps its configuration names, opens them behind device-bound grants in opaque-origin sandboxed frames, in a tab of each project workspace or on their own screen, proxies the frames' requests to their sockets, and follows their items feeds for Details.
The MUX-0337 specification, in that pwf task's docs, owns the product decisions and links the contract both mimux and Heron build to; this guide owns mimux's half as it lands.
[The user guide](../apps.md) describes configuration.

## Source owners

| Change | Source |
| -- | -- |
| App IDs, names, sockets, start commands, links, normalized paths and the list's bounds | [App models](../../crates/mimux-models/src/apps.rs) |
| The `[[apps]]` reader and socket connections | [Infrastructure](../../crates/mimux-infra/src/apps.rs) |
| Running start commands | [App processes](../../crates/mimux-infra/src/apps/start.rs) |
| Reading the list at startup and composing the starter | [Server configuration](../../crates/mimux-server/src/apps.rs) |
| Listing apps and their states | [List apps](../../crates/mimux-application/src/apps/list_apps.rs), [the socket port](../../crates/mimux-application/src/ports/local_app_sockets.rs), [its RPC](../../crates/mimux-server/src/grpc/apps.rs) and [the contract](../../crates/mimux-wire/proto/mimux/v1/app_service.proto) |
| When a mount starts an app, and how long its RPC may wait | [Mount app](../../crates/mimux-application/src/apps/mount_app.rs), [shared start turns](../../crates/mimux-application/src/apps/app_starts.rs), [the starter port](../../crates/mimux-application/src/ports/local_app_starter.rs), the start bounds in [app models](../../crates/mimux-models/src/apps.rs) and [the client's mount deadline](../../crates/mimux-client/src/lib.rs) |
| Grant URLs, the project header's encoding and the proxy's own headers | [App wire contract](../../crates/mimux-wire/src/apps.rs) |
| Grant lifetimes, bounds and authorization | [App grants](../../crates/mimux-server/src/connections/app_grants.rs) and [`protect`](../../crates/mimux-server/src/connections.rs) |
| Forwarded headers, bodies, timeouts, admission and mimux's own answers | [The proxy](../../crates/mimux-server/src/http/apps.rs) |
| Frame navigations through the service worker | [Service worker](../../crates/mimux-browser/pwa/sw.js) |
| Items, their bounds, icons and project matching | [App items](../../crates/mimux-models/src/apps/items.rs) |
| The Details order of projects, agents and items | [Details order](../../crates/mimux-models/src/details.rs) |
| Reading the feed's events and snapshots | [Items feed](../../crates/mimux-wire/src/apps/items_feed.rs) |
| Following feeds, their timing, icons and the projects they match | [The app items monitor](../../crates/mimux-server/src/app_items.rs), [its socket requests](../../crates/mimux-server/src/apps/socket.rs) and [the project paths query](../../crates/mimux-application/src/apps/get_app_project_paths.rs) |
| The app items stream | [Its responses](../../crates/mimux-server/src/webtransport/app_items.rs) and [the contract](../../crates/mimux-wire/proto/mimux/v1/app_items_stream.proto) |
| Revealing a link in the app's own window | [The RPC](../../crates/mimux-server/src/grpc/apps.rs), [its socket request](../../crates/mimux-server/src/apps/socket.rs), [the request's path and body](../../crates/mimux-wire/src/apps.rs) and [the contract](../../crates/mimux-wire/proto/mimux/v1/app_service.proto) |
| mimux-gui's waiting items: following them, their order among agents, their rows and reveals | [Its server streams](../../crates/mimux-gui/src/desktop/server_updates.rs), [the panel's items](../../crates/mimux-gui/src/window_shell/agents/app_items.rs), [their rows](../../crates/mimux-gui/src/agents_panel/app_item_row.rs) and [its reveal request](../../crates/mimux-gui/src/desktop/agents.rs) |
| `mimux apps list` | [App commands](../../crates/mimux-cli/src/apps.rs) |
| The browser's listing, mounts and their failures | [List apps](../../crates/mimux-browser/src/views/apps/api/list_apps.rs) and [mount app](../../crates/mimux-browser/src/views/apps/api/mount_app.rs) |
| The frame, its states, location reports and remounts | [App frame](../../crates/mimux-browser/src/views/apps/app_frame.rs) and [its notices](../../crates/mimux-browser/src/views/apps/app_frame_status.rs) |
| Which frames stay mounted and where each last was | [App frames](../../crates/mimux-browser/src/views/apps/app_frames.rs) |
| An app's tab in each project workspace, and where an item opens | [Project workspace](../../crates/mimux-browser/src/app/project_workspace.rs), its [routes](../../crates/mimux-browser/src/app/workspace_route.rs) and [the drawer](../../crates/mimux-browser/src/views/terminal/ui/terminal_tabs/drawer.rs) |
| The standalone screen | [App screen](../../crates/mimux-browser/src/views/apps/app_screen_view.rs) |
| The app's mark | [App mark](../../crates/mimux-browser/src/views/apps/app_mark.rs) |
| Following the items in the browser, as counts or in detail | [App items feed](../../crates/mimux-browser/src/views/details/app_items_feed.rs) and [their decoding](../../crates/mimux-wire/src/grpc/apps.rs) |
| Home's Details row and the Home button's dot | [Details row](../../crates/mimux-browser/src/views/details/details_row.rs), [its sources](../../crates/mimux-browser/src/views/details/details_summary_row.rs), [the phrases](../../crates/mimux-browser/src/views/details/details_labels.rs) and [the terminal tabs](../../crates/mimux-browser/src/views/terminal/ui/terminal_tabs.rs) |
| The Details screen, its projects, items and header | [Details screen](../../crates/mimux-browser/src/views/details/details_view.rs), [grouping](../../crates/mimux-browser/src/views/details/details_groups.rs), [project rows](../../crates/mimux-browser/src/views/details/details_project.rs), [item rows](../../crates/mimux-browser/src/views/details/app_item_row.rs) and [app buttons](../../crates/mimux-browser/src/views/details/details_app_buttons.rs) |

## Configuration

The server reads `[[apps]]` once at startup, from `MIMUX_CONFIG` or the platform default, as it reads `remote.hosts`; a hermetic server reads only an explicit `MIMUX_CONFIG`.
An invalid list serves no apps and logs why, so a typo cannot silently drop one app while the rest serve.
`apps` is machine-local: [portable data](cli.md#rpc-and-portable-data-boundaries) omits it on export and keeps the target's on import.

## Sockets and starts

[Connecting](../../crates/mimux-infra/src/apps.rs) bounds the connect and checks the peer's `SO_PEERCRED` uid against mimux's own, refusing another user's process, because socket permissions are an app's only authentication.
A missing path or a refused connection means the app is stopped; any other failure, the foreign peer included, means it is unreachable.

Only `MountApp` starts an app, and only when its socket is missing or refuses; listing, frame requests and the items feed never do.
Mounts share one start turn per app: a mount arriving while a start runs waits for it, then probes again, and a start begun under a minute ago is not repeated, so the mount fails with the app's state.
The start itself runs on a task [the start table](../../crates/mimux-application/src/apps/app_starts.rs) owns, at most one per app, so a caller that leaves mid-start cannot abandon it; server shutdown ends those tasks, and a start it ends reads as failed rather than starting forever.
[The starter](../../crates/mimux-infra/src/apps/start.rs) runs the argv without a shell in the user's home, with null input and its output on the server's standard error, inside its own transient `systemd-run --user --scope` on Linux, as multiplexer servers start, so the app outlives a mimux restart; a hermetic server runs it directly.
The command and the socket's first answer each have their own bound; a non-zero exit, a timeout or a silent socket report `start_failed` until the next attempt or until the socket answers.

## Grants and the proxy

`MountApp` answers `/api/apps/<grant>/<link>` through the ordinary authenticated RPC path.
[App grants](../../crates/mimux-server/src/connections/app_grants.rs) live apart from preview grants: each binds the calling credential's connection cancellation, the authority the RPC reached, the app, and the project's path resolved from the catalog at mount, normalized as apps compare paths; they slide an idle lifetime within an absolute one and are bounded per device and overall.
Revoking the device or disabling its listener invalidates its grants at once and ends their open responses.

`protect` classifies every method under `/api/apps/` as a mounted app: it answers `OPTIONS` itself for opaque-origin preflights, answers `410` to an unknown, expired, revoked or foreign-authority grant, and takes none of the shared admission permits.
The app routes join the router outside the global cross-origin layer, which would otherwise answer `null`-origin preflights itself.

[The proxy](../../crates/mimux-server/src/http/apps.rs) opens a connection of its own per request and holds one of the app's admission permits until the response ends, so streams count against the app's bound and never against the RPCs'.
It forwards the path and query after the grant exactly as received, only allowlisted request headers plus `Host: localhost`, `Mimux-Apps-Version` and, for a project-bound grant, `Mimux-Project-Path`; whatever the browser sent under those names is dropped.
Responses keep only allowlisted headers, a relative-path `Location` or else `502`, and gain a second sandbox CSP, `no-referrer`, `nosniff`, `no-store` when the app set no caching, and `null`-origin CORS headers for opaque-origin requests, which mimux's own errors carry too so the app's scripts can read a `410`.
Bodies stream both ways: a declared request length past the bound answers `413` before contacting the app, and an undeclared one is cut at the bound.
The request ends with `410` if the grant's connection is cancelled before the app's headers arrive, and the response stream ends when the app ends it, the client leaves, or that connection is cancelled; shutdown ends it with the server's grace period.
Frame requests under `/mimux/` at the app's root get `404`, and a document destination gets the viewer page that frames the same URL with Return to Mimux, as previews do.

## Places and frames

An app opens in two places.
Each project workspace's drawer lists one section per configured app after Terminal and Files, at `apps/<id>` in [the workspace routes](../../crates/mimux-browser/src/app/workspace_route.rs); its frame mounts with the project, so the proxy scopes every request to the project's path.
Without a project, `/apps/<id>` shows the app on its own screen under mimux's app bar, mounted without one; its back goes back in history when an opener pushed it, and Home otherwise.
Both take a `link` query, where the frame opens.

[The frame](../../crates/mimux-browser/src/views/apps/app_frame.rs) mounts through `MountApp`, shows Starting with the app's start command while the listing says the app is not ready, then loads the grant URL in an iframe with the previews' sandbox tokens and permissions; the outer page's audio-session setup covers it, as it covers previews.
A failed mount says why (not running, failed to start, unreachable, not configured, a paused project or one whose folder cannot scope an app) and offers Retry where retrying can help.
The frame follows its place's `link`: a different one loads it under the same grant, and a location report, accepted only from that frame's own window with a link that passes the link rules, becomes the place's link by replacing the route, so a reload or a resumed PWA opens there.
Mimux cannot see the frame's own requests, so a frame shown again, or brought back to the foreground, after it went unseen for nearly the grant's idle lifetime, or nearly its absolute lifetime after its mount, remounts at its last link.

A workspace's app frame mounts on its section's first visit in a context and stays mounted, hidden, across section, context and route changes, as Files does, so going back and forth keeps the app's page, scroll and playback.
[The page-wide owner](../../crates/mimux-browser/src/views/apps/app_frames.rs) keeps at most a few frames mounted, counting the screen's, and unmounts the least recently shown; it remembers each frame's last link, so selecting the section again, or remounting after an eviction, opens there.
Closing a context's session or leaving the screen unmounts its frames; [the listing](../../crates/mimux-browser/src/views/apps/api/list_apps.rs) keeps its last good answer through a failed refresh, so a network blip during a mount unmounts none.

Opening an item matched to a project shows that project's most recently shown context, or else its first session, on the app's section at the item's link; an unmatched item opens the screen at its link.
[Project workspace](../../crates/mimux-browser/src/app/project_workspace.rs) decides the destination and the app navigation opens it.

## Items feeds

[The app items monitor](../../crates/mimux-server/src/app_items.rs) follows every app's items feed while a watcher of the app items stream holds interest, and for a linger after the last leaves, as other hosts' agents are followed; it never starts an app, so a missing or refusing socket shows the app unreachable without items, retried with the shared retry delays.
Each connection also reads the app's icon, and the last good icon stays in memory while the app is unreachable; `ListApps` carries it, reading it within a short bound when none is known and the socket answers.
A feed silent past its idle bound counts as lost, and an item that breaks the contract's rules is dropped and logged once per connection while the rest of its snapshot stays.

[Project matching](../../crates/mimux-models/src/apps/items.rs) files each item under the deepest active project whose normalized path holds the item's, by whole components, deciding between equal paths by the shared active profile's project order, which Home lists, then the catalog's.
A committed change to the catalog or to profiles reloads [those paths](../../crates/mimux-application/src/apps/get_app_project_paths.rs), and the monitor files every app's items again.
[The Details order](../../crates/mimux-models/src/details.rs) is the shared policy clients sort Details with.

The stream's detail responses each carry one app, the first set every configured app and later ones only the apps that changed, so one app's bounded snapshot and icon always fit a stream frame however many apps the configuration lists; summary responses carry every app's counts and follow only their changes.

## Revealing items

`RevealApp` asks an app to show a link, such as an item's, in the app's own window on this computer's display, for a desktop client the user clicked an item in.
[The server](../../crates/mimux-server/src/grpc/apps.rs) sends `POST /mimux/v1/reveal` on the app's socket directly, without a grant, as it follows the feed, with `Host: localhost`, `Mimux-Apps-Version`, `Content-Type: application/json` and the body `{"link":"<link>"}`, whose link passes the link rules; it never starts the app, so a missing or refusing socket fails as the app not running.
The app shows the link, raising its window or opening one, and answers `204` once it has asked its window to; `404` when it has nothing at the link, as an app without the endpoint answers too, and `503` when it cannot show a window, such as without a display.
[The socket request](../../crates/mimux-server/src/apps/socket.rs) bounds the wait for the answer's headers and ignores its body; `RevealApp` reports each answer with its own error reason.

## The native client

mimux-gui's session window follows [the app items stream](#items-feeds) in detail while it runs, as it follows agents, and reads the apps' names once per connection; [the panel's items](../../crates/mimux-gui/src/window_shell/agents/app_items.rs) put the `needs_you` ones in the Agents sidebar's needs-you zone among the waiting agents by [the shared Details order](../../crates/mimux-models/src/details.rs), after pinned agents and before failed ones, and the header's count adds them.
Each row wears the app's mark, decoded once per icon the app serves, and the appearance of the project the server filed the item under; clicking it asks `RevealApp` for the item's link, and [the desktop's request](../../crates/mimux-gui/src/desktop/agents.rs) turns a failure's error reason, or a server too old to have the RPC, into what the row says for a few seconds.
[Terminal work](terminal.md) owns the rest of the sidebar.

## Details

Details replaced the Agents screen, as the MUX-0337 specification's Details on the phone section describes.
[The app items feed](../../crates/mimux-browser/src/views/details/app_items_feed.rs) follows the stream's counts while no Details screen is mounted, which Home's row and the Home button's dot read beside the agents' counts, and the apps' items while one is; each detail response replaces what the feed holds of its app, and a first response without one says no app is configured.
Home's row and the screen count whatever source is known, so a slow or missing feed never hides the other's; the screen waits for the project catalog, since it decides where agents and items go.
[The grouping](../../crates/mimux-browser/src/views/details/details_groups.rs) files agents under the active project whose sessions they run in, by the projects' session names, and items under the project the server matched them to, in Home's order, which is the active profile's projects and then the rest of the catalog; [the shared Details order](../../crates/mimux-models/src/details.rs) then orders projects and entries.
The open project follows [the shared expansion](../../crates/mimux-browser/src/shared/expansion.rs): the first until the user picks another or folds it.
Items open through the app navigation's item destination, and the header's buttons open each app's standalone screen at its root, with the freshest mark the feed or the listing holds.

## Verification

[Server tests](../../crates/mimux-server/tests/apps.rs) run the built server against stub apps on temporary sockets that record requests, stream events and items feeds, serve icons, answer ranges, echo bodies and answer reveals, and a stub start command; [distribution tests](../../crates/mimux/tests/installation.rs) drive `mimux apps list` against it.
Unit tests beside the grant store, the proxy, the wire contract, the items feed, the start turns, matching and the Details order cover lifetimes, header filters, path encoding, feed bounds, start decisions and ordering; [the monitor's tests](../../crates/mimux-server/src/app_items/tests.rs) shorten its linger to check that a feed closes only once it has passed.
Host tests beside the browser's routes, frame owner, frame and item destinations cover app sections and their links, eviction order, location report acceptance, remount timing and where items open; the dev gallery's App frame story and the centered rail story show each frame state and an app's section.
Host tests beside mimux-gui's panel model cover where waiting items fall among agents, what the header counts and how a reveal asks and fails; [the native client's test](../../crates/mimux-gui-tests/tests/app_items.rs) follows a stub app's waiting item through a real server into the panel and reveals it, and `just gui agents-preview` draws an invented app's waiting item in the shelf.
Host tests beside the app items feed, the grouping, the Details row and its phrases cover how responses build the feed, where agents and items go, which project opens first, what folded rows, the Home row and the header count; the gallery's Details stories show the screen's states and Home's row.
Check frames in a served client against a stub app, as [Verification](verification.md#client-and-browser-changes) describes for workspaces.

`just e2e-heron <folder holding heron and heron-server>` runs [the Heron check](../../benchmarks/browser/src/bin/heron_app_check.rs) after a change to how mimux fronts apps or to Heron's web socket: the release server, in front of a disposable Heron profile whose peer is a second one, with generated git projects, a worktree and a loose folder that push rounds, walked at phone size in headless Chromium and then WebKit, which lacks WebTransport and so opens rounds from the tab's list instead of Details; screenshots land in `.artifacts/heron-app-check/`.

Desktop browsers do not establish the installed iOS PWA's behavior, so once both builds are installed, check on the phone that going back and forth between a project's Terminal and Heron tabs keeps the round's place and playback, audio plays in the frame, a video seeks, a pick made in Heron's window shows on the phone, the page's events survive locking and unlocking it, and pages work on both the Tailscale and LAN origins.
