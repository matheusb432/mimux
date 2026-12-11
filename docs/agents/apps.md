# Local apps

Mimux proxies configured local apps' Unix-socket HTTP through device-bound grants into opaque-origin sandboxed frames and follows their items feeds for activity and push notifications.
[The user guide](../apps.md) describes configuration and visible behavior; this guide covers implementation boundaries.

## Source owners

| Concern | Source |
| -- | -- |
| IDs, links, paths, commands, icons, items, and bounds | [App models](../../crates/mimux-models/src/apps.rs), [items](../../crates/mimux-models/src/apps/items.rs), and [Details ordering](../../crates/mimux-models/src/details.rs) |
| Configuration, peer checks, and app processes | [Infrastructure](../../crates/mimux-infra/src/apps.rs), [starter](../../crates/mimux-infra/src/apps/start.rs), and [server composition](../../crates/mimux-server/src/apps.rs) |
| List/mount decisions and shared start turns | [Application operations](../../crates/mimux-application/src/apps.rs), [start table](../../crates/mimux-application/src/apps/app_starts.rs), and [capability ports](../../crates/mimux-application/src/ports.rs) |
| RPC translation and CLI listing | [Server RPCs](../../crates/mimux-server/src/grpc/apps.rs), [protobuf](../../crates/mimux-wire/proto/mimux/v1/app_service.proto), and [CLI](../../crates/mimux-cli/src/apps.rs) |
| Grants and proxy security | [Grant store](../../crates/mimux-server/src/connections/app_grants.rs), [authentication](../../crates/mimux-server/src/connections.rs), [proxy](../../crates/mimux-server/src/http/apps.rs), and [wire encoding](../../crates/mimux-wire/src/apps.rs) |
| Feed decoding, monitoring, and publication | [Decoder](../../crates/mimux-wire/src/apps/items_feed.rs), [monitor](../../crates/mimux-server/src/app_items.rs), [socket requests](../../crates/mimux-server/src/apps/socket.rs), and [stream](../../crates/mimux-server/src/webtransport/app_items.rs) |
| Item pushes | [Targets and notification](../../crates/mimux-models/src/push_notifications/app_items.rs), [gate](../../crates/mimux-server/src/app_items/push_gate.rs), [dispatch](../../crates/mimux-server/src/app_items/pushes.rs), [shown apps](../../crates/mimux-server/src/app_items/views.rs), [target query](../../crates/mimux-application/src/push_notifications/list_app_item_push_targets.rs), and [delivery](../../crates/mimux-application/src/push_notifications/send_app_item_push.rs) |
| Browser frame, eviction, and routing | [Frame](../../crates/mimux-browser/src/views/apps/app_frame.rs), [frame owner](../../crates/mimux-browser/src/views/apps/app_frames.rs), [workspace](../../crates/mimux-browser/src/app/project_workspace.rs), [routes](../../crates/mimux-browser/src/app/workspace_route.rs), and [service worker](../../crates/mimux-browser/pwa/sw.js) |
| Native activity and reveal | [Server updates](../../crates/mimux-gui/src/desktop/server_updates.rs), [panel model](../../crates/mimux-gui/src/window_shell/agents/app_items.rs), [rows](../../crates/mimux-gui/src/agents_panel/app_item_row.rs), and [desktop requests](../../crates/mimux-gui/src/desktop/agents.rs) |
| Browser activity | [Feed](../../crates/mimux-browser/src/views/details/app_items_feed.rs), [grouping](../../crates/mimux-browser/src/views/details/details_groups.rs), and [app shortcuts](../../crates/mimux-browser/src/views/details/details_app_buttons.rs) |

## Configuration

The server reads `[[apps]]` once at startup, from `MIMUX_CONFIG` or the platform default, as it reads `remote.hosts`; a hermetic server reads only an explicit `MIMUX_CONFIG`.
An invalid list serves no apps and logs why, so a typo cannot silently drop one app while the rest serve.
`apps` is machine-local: [portable data](cli.md#rpc-and-portable-data-boundaries) omits it on export and keeps the target's on import.

## Sockets and starts

[Connecting](../../crates/mimux-infra/src/apps.rs) bounds the connect and checks the peer's `SO_PEERCRED` uid against mimux's own, refusing another user's process, because socket permissions are an app's only authentication.
A missing path or a refused connection means the app is stopped; any other failure, the foreign peer included, means it is unreachable.

Only `MountApp` starts an app, and only when its socket is missing or refuses; listing, frame requests and the items feed never do.
Mounts share one start turn per app: concurrent mounts wait and probe again; [model bounds](../../crates/mimux-models/src/apps.rs) define retry spacing and startup deadlines.
The start itself runs on a task [the start table](../../crates/mimux-application/src/apps/app_starts.rs) owns, at most one per app, so a caller that leaves mid-start cannot abandon it; server shutdown ends those tasks, and a start it ends reads as failed rather than starting forever.
[The starter](../../crates/mimux-infra/src/apps/start.rs) runs the argv without a shell in the user's home, with null input and its output on the server's standard error, inside its own transient `systemd-run --user --scope` on Linux, as multiplexer servers start, so the app outlives a mimux restart; a hermetic server runs it directly.
The command and the socket's first answer each have their own bound; a non-zero exit, a timeout or a silent socket report `start_failed` until the next attempt or until the socket answers.

## Grants and the proxy

`MountApp` answers `/api/apps/<grant>/<link>` through the ordinary authenticated RPC path, with the grant's age.
[App grants](../../crates/mimux-server/src/connections/app_grants.rs) live apart from preview grants: each binds the calling credential's connection cancellation, the authority the RPC reached, the calling page's origin when another computer served that page, the app, and the project's path resolved from the catalog at mount, normalized as apps compare paths; they slide an idle lifetime within an absolute one, each request counting as a use and a response keeping its grant in use while it streams, and are bounded per device and overall.
A mount by the same device for the same app, project and authority answers with that device's live grant while enough of its absolute lifetime remains, sliding its idle lifetime and binding it to the mount's connection, so a remount keeps the frame's URLs and the browser's cache of the app's immutable assets; otherwise it issues a new grant.
Revoking the device or disabling its listener invalidates its grants at once and ends their open responses.

`protect` classifies every method under `/api/apps/` as a mounted app: it answers `OPTIONS` itself for opaque-origin preflights, answers `410` to an unknown, expired, revoked or foreign-authority grant, and takes none of the shared admission permits.
The app routes join the router outside the global cross-origin layer, which would otherwise answer `null`-origin preflights itself.

[The proxy](../../crates/mimux-server/src/http/apps.rs) opens a connection of its own per request and holds one of the app's admission permits until the response ends, so streams count against the app's bound and never against the RPCs'.
It forwards the path and query after the grant exactly as received, only allowlisted request headers plus `Host: localhost`, `Mimux-Apps-Version` and, for a project-bound grant, `Mimux-Project-Path`; whatever the browser sent under those names is dropped.
Responses keep only allowlisted headers, a relative-path `Location` or else `502`, and gain a second sandbox CSP, whose `frame-ancestors` admit this server's pages and the grant's calling page from another computer, `no-referrer`, `nosniff`, `no-store` when the app set no caching, `Vary: Origin`, and `null`-origin CORS headers for opaque-origin requests, which mimux's own errors carry too so the app's scripts can read a `410`, and the `Retry-After` of a `503` such as the per-app request cap's.
Those CORS headers add the range, validator and `Retry-After` headers to any the app exposes.
Bodies stream both ways: a declared request length past the bound answers `413` before contacting the app, and an undeclared one is cut at the bound.
The request ends with `410` if the grant's connection is cancelled before the app's headers arrive, and the response stream ends when the app ends it, the client leaves, or that connection is cancelled; shutdown ends it with the server's grace period.
Mimux logs each `410`, `503` and `504` it answers itself with its status and reason and never the grant, at info level with the app the grant names; an unreachable app's `503` is a warning, and an unknown grant's `410` names the address it reached instead and passes [a per-minute bound](../../crates/mimux-server/src/connections/refusal_log.rs) that counts the lines it leaves out, since any client can cause it.
Frame requests under `/mimux/` at the app's root get `404`, and a document destination gets the viewer page that frames the same URL with Return to Mimux, as previews do.

## Places and frames

An app opens in two places.
Each project workspace's drawer lists one section per configured app after Terminal and Files, at `apps/<id>` in [the workspace routes](../../crates/mimux-browser/src/app/workspace_route.rs); its frame mounts with the project, so the proxy scopes every request to the project's path.
Without a project, `/apps/<id>` shows the app on its own screen under mimux's app bar, mounted without one; its back goes back in history when an opener pushed it, and Home otherwise.
Both take a `link` query, where the frame opens.

[The frame](../../crates/mimux-browser/src/views/apps/app_frame.rs) mounts through `MountApp`, shows Starting with the app's start command while the listing says the app is not ready, then loads the grant URL in an iframe with the previews' sandbox tokens and permissions; the outer page's audio-session setup covers it, as it covers previews.
A failed mount says why (not running, failed to start, unreachable, not configured, a paused project or one whose folder cannot scope an app) and offers Retry where retrying can help.
A failure that may pass by itself (not running, failed to start, unreachable, or a failed request) mounts again by itself while the frame is shown and the page visible: after waits that grow up to a bound, for a bounded series that the frame's [retry schedule](../../crates/mimux-browser/src/views/apps/app_frame.rs) sets, and at once when the page returns, the network comes back, or the frame shows again, or when a mount in flight at that moment then fails; Retry mounts at once and starts a new series.
The frame follows its place's `link`: a different one loads it under the same grant, and its page's [location reports](#frame-messages) become the place's link.
Mimux cannot see the frame's own requests, so a frame shown again, or brought back to the foreground, after it went unseen for nearly the grant's idle lifetime, or nearly its absolute lifetime after the grant's issue, which the mount's grant age gives, remounts at its last link.

A workspace's app frame mounts on its section's first visit in a context and stays mounted, hidden, across section, context and route changes, as Files does, so going back and forth keeps the app's page, scroll and playback.
[The page-wide owner](../../crates/mimux-browser/src/views/apps/app_frames.rs) keeps at most a few frames mounted, counting the screen's, and unmounts the least recently shown; it remembers each frame's last link, so selecting the section again, or remounting after an eviction, opens there.
Closing a context's session or leaving the screen unmounts its frames; [the listing](../../crates/mimux-browser/src/views/apps/api/list_apps.rs) keeps its last good answer through a failed refresh, so a network blip during a mount unmounts none.

Opening an item matched to a project shows that project's most recently shown context, or else its first session, on the app's section at the item's link; an unmatched item opens the screen at its link.
[Project workspace](../../crates/mimux-browser/src/app/project_workspace.rs) decides the destination and the app navigation opens it.

## Frame messages

Mimux and an app's page exchange `postMessage` objects whose `mimux` field names their kind; [the frame](../../crates/mimux-browser/src/views/apps/app_frame.rs) accepts the page's only from that frame's own window, and an app that sends or reads none keeps working.

- `{"mimux": "location", "link": <link>}` from the page says where it is; a link that passes the link rules becomes the place's link by replacing the route, so a reload or a resumed PWA opens there.
- `{"mimux": "expired"}` from the page says a request answered `410`, as every request does after a server restart drops the grants it holds in memory; it remounts the frame at its last link, and one within a minute of the last remount it caused shows that the page keeps expiring, with Retry, rather than remounting in a loop.
- `{"mimux": "visibility", "visible": <bool>}` from mimux says whether the user sees the frame: `true` only while the frame is the one on screen, its section in the shown context or the app's screen, and the page is visible. Mimux posts it to the frame's window with the target origin `*`, since the frame's origin is opaque, after each load of its document and whenever that changes. A mounted frame mimux hides stays visible to its page's `document.visibilityState`, since mimux hides it with CSS, so this message is how the page learns it can pause its work.

## Items feeds

[The app items monitor](../../crates/mimux-server/src/app_items.rs) follows every app's items feed while the server runs, so item pushes need no watcher; it never starts an app, so a missing or refusing socket shows the app unreachable without items, retried with the shared retry delays.
Each connection also reads the app's icon, and the last good icon stays in memory while the app is unreachable; `ListApps` carries it, reading it within a short bound when none is known and the socket answers.
A feed silent past its idle bound counts as lost, and an item that breaks the contract's rules is dropped and logged once per connection while the rest of its snapshot stays.

[Project matching](../../crates/mimux-models/src/apps/items.rs) files each item under the deepest active project whose normalized path holds the item's, by whole components, deciding between equal paths by the shared active profile's project order, which Home lists, then the catalog's.
A committed change to the catalog or to profiles reloads [those paths](../../crates/mimux-application/src/apps/get_app_project_paths.rs), and the monitor files every app's items again.
[The activity rank](../../crates/mimux-models/src/details.rs) orders entries by urgency and age in Home and the native sidebar.

Detail responses carry one app per frame: the initial set covers configured apps and subsequent frames replace changed apps.
This keeps each bounded snapshot and icon within the frame limit; summary responses carry the apps' counts and follow count changes.

## Item pushes

[The dispatch](../../crates/mimux-server/src/app_items/pushes.rs) reads each app's latest snapshot, which the monitor keeps through a lost feed so a reconnect is no news, and [the gate](../../crates/mimux-server/src/app_items/push_gate.rs) decides which items push: one whose ID newly needs the user, or whose `since` advanced, once per stretch that neither it nor its app's tab is shown.
An app's first snapshot after the server starts takes items that needed the user before the start, or that carry no `since`, as known, so a restart pushes nothing again.
[The targets](../../crates/mimux-models/src/push_notifications/app_items.rs) file each item under the deepest managed project holding its path, paused ones included, which pushes only while active and its setting allows; an item under none follows the device, and nothing pushes without a subscription; they reload on committed catalog, profile and subscription changes.
A watcher of the app items stream names the app whose tab its page shows in `viewed_app_id`, reopening the stream when that changes, and holds [a view](../../crates/mimux-server/src/app_items/views.rs) while the stream lives; the browser's [feed](../../crates/mimux-browser/src/views/details/app_items_feed.rs) follows only while the page is visible, so a hidden page shows nothing.
Showing an app clears its items' pushes, and a successful `RevealApp` clears the items at its link.
The notification names the app and the item's title, carries its detail, and opens [the item's link](../../crates/mimux-models/src/push_notifications/app_items.rs) in its project's first session on the box in use, or on the app's screen; [delivery](../../crates/mimux-application/src/push_notifications.rs) is the sessions' delivery, described in [activity](terminal/activity.md).

## Revealing items

`RevealApp` asks a running app to show a validated item link in its own desktop window.
It may carry the xdg-activation token, a Wayland compositor's permission to focus a window, that the asking client got for the user's click; the server checks it as [`AppActivationToken`](../../crates/mimux-models/src/apps.rs) and passes it as the body's `activation_token`, which lets the app raise a window it already has open, and leaves the field out without one, so apps that ignore it keep working.
[The socket request](../../crates/mimux-server/src/apps/socket.rs) sends the [wire-defined path, headers, and JSON body](../../crates/mimux-wire/src/apps.rs) directly without a grant or app startup, bounds the header wait, and ignores the body.
The [RPC](../../crates/mimux-server/src/grpc/apps.rs) distinguishes not running, missing link/endpoint, unavailable display, and other failures through structured error reasons.
The app acknowledges `204` after requesting the reveal; this does not establish that the window was displayed.

## The native client

mimux-gui's session window follows [the app items stream](#items-feeds) in detail while it runs, as it follows agents, and reads the apps' names once per connection; [the panel's items](../../crates/mimux-gui/src/window_shell/agents/app_items.rs) put the `needs_you` ones in the Agents sidebar's needs-you zone among the waiting agents by [the shared Details order](../../crates/mimux-models/src/details.rs), after pinned agents and before failed ones, and the header's count adds them.
Each row wears the app's mark, decoded once per icon the app serves, and the appearance of the project the server filed the item under; clicking it asks `RevealApp` for the item's link with an activation token [the row](../../crates/mimux-gui/src/agents_panel/app_item_row.rs) asks GTK's launch context for while it handles the click, on Wayland only, since the compositor grants one only to the focused window with a recent input; and [the desktop's request](../../crates/mimux-gui/src/desktop/agents.rs) turns a failure's error reason, or a server too old to have the RPC, into what the row says for a few seconds.
[Terminal work](terminal.md) owns the rest of the sidebar.

## Home activity

[The app items feed](../../crates/mimux-browser/src/views/details/app_items_feed.rs) follows counts while Home is unmounted, which the Home button's dot reads beside the agents' counts, and detailed items while Home is mounted.
Each detail response replaces what the feed holds of its app, and a first response without one says no app is configured.
Home renders whichever source is known, so a slow or missing feed does not hide the other's activity; it waits for the project catalog and profile to group activity.
[The grouping](../../crates/mimux-browser/src/views/details/details_groups.rs) files agents under the active project whose sessions they run in, and items under the project the server matched them to.
[Client work](client.md#profile-and-project-management) owns Home's project ordering and visible activity contract.
Items open through the app navigation's item destination; Home's app buttons open each app's standalone screen at its root, with the freshest mark the feed or listing holds.

## Verification

[Server tests](../../crates/mimux-server/tests/apps.rs) exercise the real server against temporary socket apps and a stub starter; [distribution tests](../../crates/mimux/tests/installation/running_server.rs) cover `mimux apps list`.
Test grant lifetime/authority, proxy headers and body bounds, feed recovery, start ownership, matching, and frame eviction at their owning modules.
[Monitor tests](../../crates/mimux-server/src/app_items/tests.rs) shorten retry delays, [push tests](../../crates/mimux-server/tests/apps/item_pushes.rs) follow a changing feed to a stand-in push service; [native integration](../../crates/mimux-gui-tests/tests/app_items.rs) follows and reveals a waiting item through a real server.
Use `just gui agents-preview` for the native needs-you zone.
Check mounted frames against a stub app using [workspace runtime isolation](verification.md#client-and-browser-changes).

After changes to Mimux's proxy, frames or items feeds, run `just e2e-local-app`.
[The check](../../benchmarks/browser/src/bin/local_app_check.rs) fronts a bundled stand-in app with generated projects, a release Mimux server, and phone-sized headless Chromium and WebKit; screenshots go to `.artifacts/local-app-check/`.
WebKit lacks WebTransport, so its flow opens an item from the tab's list rather than Home activity.
To check a real app, pass `just e2e-local-app <adapter>` an executable that prepares and stops it as [the fixture](../../benchmarks/browser/src/bin/local_app_check/fixture.rs) describes; keep an adapter that names your own paths out of the repository, such as in a `*.local.*` file, which Git ignores.

Installed iOS PWA behavior needs a physical-phone check after installation: Terminal/app switching preserves place and playback; audio and video seeking work; an item acted on from the desktop updates on the phone; events recover after lock/unlock; both Tailscale and LAN origins work.
