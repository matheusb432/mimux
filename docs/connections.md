# Connect a phone to Mimux

After installing Mimux, run:

```sh
mimux connect
```

This prepares and starts the current-user service when necessary. When network access is enabled, it prints a working six-digit pairing code, its phone link, and a QR code, then opens Connections with that same code. Repeating it on a healthy installation preserves the server and terminals. Use `--no-open` to print the computer management link instead of opening a browser. Terminal output uses color when attached to a terminal; redirected output and `NO_COLOR` stay plain.

For phone terminals, use the Tailscale HTTPS address. Follow [Tailscale setup](tailscale-access.md), then choose Pair a device in Connections. Allow the WebTransport UDP port on the computer as described [below](#webtransport-streams). Plain LAN HTTP supports files and ordinary requests, but cannot open terminal streams.

At the HTTPS address, add Mimux to the phone's Home Screen before pairing, then pair from the new icon. The installed app keeps storage of its own, so it and the browser pair separately. The mobile browser presents installation instructions first, with an option to continue in the browser. When a code link or its QR opened the page, the instructions show that code with a Copy code button, and continuing in the browser spends it, so the installed app then needs a new code from `mimux pair`. [Apple documents the Share, Add to Home Screen, and Open as Web App controls](https://support.apple.com/guide/iphone/iphea86e5236/ios). The pairing form's Paste code button reads a six-digit code or a code link from the clipboard and pairs at once; a link for another address leaves the app unpaired and names that address. LAN HTTP opens the pairing form directly, without Paste code because [clipboard APIs require a secure page](#tailscale-and-installation), and explains that terminals and app installation require HTTPS. The phone needs no Mimux binary. LAN file access needs no Tailscale account; connect both devices to the same router.

## Addresses and trust

LAN is opt-in, unencrypted HTTP on private IPv4 networks. Paired browsers have access to the computer user's files; terminal streams also require a secure page, such as the Tailscale HTTPS address. Use a network you trust. The application requires a credential even when a caller reaches it through loopback or a Tailscale proxy.

Mimux saves a separate LAN port and reports the computer's LAN IP addresses. On Linux, address selection uses the default-route interface so container bridges and secondary VPN interfaces do not become phone addresses.

Enabling or disabling LAN preserves the loopback listener, Tailscale target, and named shell manager. Disabling LAN closes its clients but retains named shells. Restarting the server process still ends direct shells.

Pairing codes expire after 15 minutes and work once. Their hashes, origin, and expiry are committed to SQLite before the CLI or browser receives them. Generating a new code replaces the pending code for that address. The server allows five pairing attempts per minute across clients. The browser removes the code from a QR URL before exchanging it. Device credentials remain long random values that a browser keeps as an HttpOnly cookie and, as [Several computers in one app](#several-computers-in-one-app) describes, the app also keeps in its storage; the server stores their hashes. Pairing persists across server restarts until revoked or browser storage is lost or cleared. Browser cookie retention limits still apply.

The authenticated WebTransport pairing stream sends the current pending, paired, expired, or unavailable state. Pairing commits the device and completion record in one transaction before notifying watchers. The issuing view displays the device name and refreshes the device list on completion. Completion records survive restarts until expired grants are cleaned up; stream state itself is not persisted. Watchers are limited to eight concurrent streams and 15 minutes, and disconnecting releases the subscription.

When the pairing stream cannot open or is interrupted, the issuing view checks the same committed status through authenticated HTTP requests until pairing completes, the code expires, or the view closes. This lets a browser using LAN HTTP observe completion too. It does not enable terminal streams over HTTP.

Connections identifies the current browser in the device list. Revocation asks for confirmation before removing access; revoking the current browser returns it to pairing immediately. Revoking a device also ends its open [app pages](apps.md) and file previews.

The browser stores a paired marker in localStorage to open an existing client immediately while its credential is checked. The marker grants no access. A disconnected or unpaired client retains application navigation, with pairing and recovery available under Settings > Connections. After pairing, the browser reloads the application; after an explicit successful reconnect, it refreshes application data in place.

## LAN troubleshooting

Ethernet on the computer and Wi-Fi on the phone work together on a normal home LAN. Start with the displayed IP address. A DHCP reservation on the router can keep that IP stable. If the IP changes, an installed app can retain the old address; open the new address and pair again because browser storage belongs to each origin.

If the IP address does not load, check the computer's firewall for the TCP port reported by `mimux lan status`. Restrict any allow rule to the trusted LAN interface and subnet. For example, replace these values with your own:

```sh
sudo ufw allow in on eth0 from 192.0.2.0/24 to any port 7682 proto tcp
```

Use the router's main Wi-Fi; guest or device isolation can block communication with Ethernet devices. Mimux does not modify firewall or router settings.

## Command-line controls

```sh
mimux lan enable
mimux lan enable --listen-port 7682
mimux lan status --json
mimux pair
mimux pair --origin http://192.168.1.20:7682 --json
mimux devices list --json
mimux devices revoke <device-id>
mimux lan disable
```

Select an address reported by `mimux lan status`. A requested occupied port fails without changing the primary listener. Disable LAN before deliberately changing its port; changing an address requires pairing at the new origin.

A port names one whole server instance: its loopback listener and its [local socket](agents/backend.md#local-socket) both follow the port, so another port means another complete server. The global `--port` of `mimux`, `pwf` and `gtl` selects the instance they reach, while `--listen-port` selects the independent LAN listener. Port precedence is `--port`, `MIMUX_PORT`, `server.port` in the user configuration, then 7681. Run `mimux setup` to update a registered service after changing its loopback port; its data and configuration stay where they are.

Connection JSON output uses `schema_version: 1`. LAN status distinguishes the running listener (`enabled`) from the saved restart preference (`configured_enabled`) and includes LAN IP addresses and the last activation problem as a stable `issue` code: `port_unavailable` or `restart_setting_unsaved`. Control commands require the matching installed server binary and its current-user state directory. They never infer authority from a local TCP connection.

## Tailscale and installation

[Tailscale HTTPS](tailscale-access.md) provides the secure page required for phone terminal streams. Connections detects an already usable installation and can configure its Mimux Serve mapping. It does not install Tailscale, sign in, manage accounts, or overwrite unrelated mappings.

```sh
mimux tailscale status
mimux tailscale enable
mimux pair --via tailscale
```

Pair separately at the HTTPS origin. LAN and Tailscale have separate browser storage and home-screen installations.

LAN HTTP still serves files and ordinary requests. Terminal, activity, profile-tab, and pairing updates use WebTransport, which requires the page to use HTTPS or a browser-trusted loopback origin. Use the Tailscale HTTPS address for the phone PWA. Clipboard APIs, push notifications, and service-worker caching also require a secure page. At the Tailscale HTTPS address, use the browser's Add to Home Screen or Install action. After successful caching, Mimux can open a disconnected screen when the server is down or the proxy fails; terminal and file operations still require the computer.

## Several computers in one app

One installed app uses every computer that serves your workspace. Install it from one computer's Tailscale HTTPS address and pair it there. Computers that [share one workspace](#one-workspace-on-two-machines) tell the app where the others serve it: each announces its Tailscale HTTPS address to the computers that replicate it, and the computer the app calls lists them when the app checks its pairing, so the app learns them without being told and keeps them for when that computer is off. Connections lists each computer with whether it answers, marks the one the app uses, checks them again on request, and offers Use this computer on another computer that answers and recognizes the app, which moves the app there in place. Each computer needs Tailscale access enabled and its own reachable WebTransport UDP port, as described [below](#webtransport-streams). When a computer was built from different protobuf definitions than the app, the status mark warns, and its details show when each side's commit was made and which side is newer. When the computer the app uses is newer, Update app downloads its version from that computer, whether or not it served the app, keeps it under the app's own address, and reloads onto it, so an app installed from a computer that is off or older still updates. The app keeps the newest version it has: a computer that answers again with an older one does not replace it, and the details name that computer as the one to update. When the app is newer, they name the computer to update; when a side was built without recording its commit, as development builds and builds older than this notice are, they say the order is unknown, and a version without a recorded commit replaces the one the app keeps. An app left open while the computer that served it was updated reloads itself once to that computer's new version, unless the app runs a newer one. The part of the app that keeps it working offline updates only from the computer that served it, so Update app downloads from another computer once the computer that served the app runs a version that does.

Update app thus lets any computer of the workspace that the app uses install its client code into the app, where that code runs under the app's own address with the device credential the app keeps. Pairing the app with a computer, or letting a computer join the workspace, trusts it with the code the app runs as well as with the calls it already accepts that credential for.

Pairing returns the app's device credential, which the app keeps in its storage and sends to every computer as `Authorization: Bearer`; the computer that served the app also sets it as an HttpOnly cookie, which still admits the app there when the credential it sends does not. Paired devices replicate with the workspace, so one pairing works on every computer, and revoking it on any of them ends it on all. The app calls other computers from its own address. A computer accepts such calls only from its own site, the registrable domain that browsers compare for `SameSite` cookies: in a tailnet, every address shares the `<tailnet>.ts.net` site, so computers in another tailnet or on the public internet are refused. A computer accepts the credential only from pages of the app's address, or from native clients.

An app paired before it kept one credential keeps working with the cookie of the computer that served it and the credentials computers added by hand issued it. Once paired, it adopts one of those credentials when the computer that served it accepts it, as it does once both computers share one workspace, and otherwise pairs that computer again through its cookie for a credential and revokes the pairing the cookie named. App pages open at that moment reopen under the new pairing.

Audio from a computer other than the one that served the app plays from the file's preview, which reads the whole file, since the audio player cannot send the credential. Push notifications and plain LAN HTTP addresses still work only on the computer that served the app; a notification's link names the computer that runs its session, so it opens that session whichever computer the app uses. Browser preferences are shared by all computers because they belong to the app's address.

### When a computer is off

The app opens at once on the computer it used last and draws the workspace this phone last saw: Home's profile, projects, activity, apps, and usage, and the tab rail's tabs. The first time, before anything is saved, placeholders hold the screen's layout until the data arrives. Meanwhile it checks every computer it knows, and if the one it used last fails, or stays silent past a short grace period while another one answers and recognizes this app, it continues on that one without reloading. A pairing link always pairs with the computer that served the app.

While the app is visible, it checks the computer it uses every few seconds, or every half minute while a stream connection to it is open, since that connection's loss starts a check at once. Once those checks have failed for longer than a server restart takes, the app moves every request and its stream connection to another computer that answers and recognizes it, in place: it reopens its streams there and refreshes what it shows, which stays on screen meanwhile. Until one answers, it keeps showing what it saved and keeps checking with a bounded backoff. It stays on a computer that answers, so an unstable computer cannot move it back and forth; it returns to the first computer once the one it uses stops answering, or when you choose it in Connections. [The gateway policy](../crates/mimux-browser/src/views/connections/gateway_choice.rs) owns the timings.

Sessions keep naming the computer that runs them, so a tab on the computer that went off keeps that computer's session, which shows as unavailable until the computer answers again; everything else keeps working. Each computer keeps its own active profile, so the app remembers the profile it shows by the identity every computer gives it, follows the active profile of the computer it saw it on, and makes it active on a computer it moves to. A settings page that names a profile, layout, keybar, menu, or action by the number one computer gave it returns to its list after a move, since the other computer numbers them its own way.

A round status mark sits at the end of the app bar on every screen but Connections, after its buttons, so it covers nothing and leaves the title its room; on terminal screens, a dot on the tab rail's Home button shows a status that asks for attention. Its icon and color say what it reports: that the app moved off a computer that stopped answering, such as "tower is asleep or off, using gus", quietly, since nothing is lost; that a host the computer the app uses reached before, or saw go to sleep, is not answering, such as "tower has been asleep or off since 20:22", also quietly, with when that computer last reached it in its details, while the app uses a computer that answers; no computer answering at all, in the danger color: when the computer the app used last had seen every other computer stop answering, it says your computers stopped answering, naming what it last saw of each, such as "tower asleep or off since 20:22 · gus last answered at 21:10", and otherwise it points at this phone's network or Tailscale; and a check or reconnection in progress, with a spinner. Its label, which screen readers and its tooltip read, also says when the screen shows saved data that no computer has refreshed yet. Tap it for the details, Retry, which shows that it is checking and then whether a computer answered, and Connections; the notices that ask nothing can be put away until what they report changes. [The status's decisions](../crates/mimux-browser/src/views/connections/connection_status.rs) own which hosts it reports and which status outranks another.

The installed app runs the version it last received from the computer that served it, which it starts when that computer takes more than a second to send the app. Update that computer, then open the app while it answers so the new version is cached for when it is off.

## Sessions on other hosts

A profile's tabs can attach to sessions running on other machines you reach over SSH, such as another computer in your tailnet. Name this machine and list the other machines' SSH host aliases in Mimux's `config.toml`, then restart the server:

```toml
[remote]
name = "tower"
hosts = ["notebook", "build-box"]
upstream = "notebook"
```

`upstream`, which is optional and must name one of `hosts`, is the machine whose branches this machine's checkouts track; `mimux workspace status` shows it.

Each entry is a destination from your SSH configuration, so its `HostName`, `User`, keys, and connection sharing apply. [The configuration reader](../crates/mimux-infra/src/remote_hosts.rs) rejects malformed or repeated entries and a list left at its former `ghostty.hosts` location; the server ignores an unreadable list and logs why. The server does not start without `name`, which names this machine to the others: saved tabs and agent threads name the machine that runs them, so each alias must be the `name` that machine's own configuration gives it. A host that announces another name is refused, its thread replication shows why, and the server logs a warning; a `hosts` list that names this machine warns when the server starts. `mimux data export` omits `remote.name`, `remote.hosts`, and `remote.upstream`, carries this machine's tabs as the receiving machine's and leaves out its tabs on other machines, and `mimux data import` keeps the receiving machine's.

[The server](../crates/mimux-server/src/remote_hosts.rs) lists each host's sessions over SSH by running `mimux terminal panes --json` there, without prompting for credentials, often while a client follows them, as mimux-gui and the visible PWA do, or follows the activity of a tab on that host, at a low rate while nobody does, so it knows when each host last answered, and on explicit refresh requests; one listing of the host's panes serves both. It keeps checking unavailable hosts with a bounded backoff; the monitor owns the retry timings. Both the GUI and visible PWA follow its snapshots, so a host's sessions and creation choices return automatically when it answers.

When a host does not answer, the server says why as far as it can tell: it is asleep or off, it is on but its Mimux is not answering, which needs the `ssh` login to have run there, or it can't be reached over the network; without a signal that points at one of these, as when `ssh` was refused or its key rejected, it says only that the host isn't answering, and the diagnostics show the `ssh` error. It reads this computer's Tailscale through `tailscale status --json`, finding the host's machine by the name the host's SSH configuration connects to, probes the machine's address on the local network directly while Tailscale reports a direct path to it there, or keeps the last one while Tailscale holds the machine as gone, and reads how `ssh` or the host's Mimux failed. [The classification](../crates/mimux-models/src/terminal/remote_host/unavailability.rs) owns which signal names which state. While Tailscale holds a host's machine as gone, the server dates the outage from when Tailscale last saw the machine and tries `ssh` there only when you retry, open one of its tabs, or create a session there, when the machine answers on the local network, or once it has skipped `ssh` there as long as the longest wait between attempts at a host that does not answer. [The monitor](../crates/mimux-server/src/remote_hosts.rs) owns how often it reads Tailscale and probes the local network.

An unavailable host stays dormant: it produces no ordinary creation offers or permanent Agents warning. While the server holds a host as unreachable, it refuses a tab or a session creation there at once, without trying `ssh`, saying why the host does not answer and since when: the tab says so, such as "notebook has been asleep or off since 20:22." or "notebook can't be reached over the network. Last reached at 20:22.", in the device's 12- or 24-hour clock and the app's language, and a creation says why the session wasn't created. Each refusal asks the server to try the host again soon, even while Tailscale holds it as gone, so a host that answers again is listed within seconds and the phone's tabs on it reattach on their own; mimux-gui's tab keeps its card naming the host and reattaches once the host is listed again. A relay whose `ssh` cannot reach the host marks it unreachable the same way. The phone keeps the sessions such a host last listed in its project lists, dimmed and named unavailable, for a host the server reached before; opening one shows the refusal. A host that disconnects after reporting successfully produces one brief reconnect notice; the [connection model](../crates/mimux-models/src/terminal/remote_host.rs) owns its lifetime, and repeated failures do not extend it. Saved and open tabs remain available during an outage, with reconnect status in the affected terminal. The GUI's Hosts palette command and the PWA's SSH hosts section in Connections expose availability, why a host does not answer, Retry, and expandable diagnostics, and when a host is not running, when the server last reached it; the server refreshes a running host's last contact without sending it to clients. Searching a host's full name in the GUI also reveals it while offline. Session listing and agent observation have separate status, so an unavailable agent service does not hide a usable host.

Sessions whose names follow a project's session grammar join that project on the phone, after its sessions on this machine, and their session buttons name the host, such as `notebook 2`; a host shows only the sessions it runs and the saved tabs on it. When another host answers, each project ends with a button for reachable hosts. It starts the project's main session on a host, or its next free numbered session there once the main session exists. With one reachable host, the button names it and starts that session at once; otherwise it opens a menu listing each reachable host with the session it would start. Starting one runs `mimux project sessions <project> <session>` on that host, so its own Mimux starts the session in the project's directory there; the host needs Mimux on its non-interactive `PATH`, a running server, and an active project with the same ID. Deleting one runs `mimux terminal delete <session>` there, which also closes that host's own tabs for it, then closes its tabs here. A session outside every project, such as one the [quake window](gui/quake.md#quake-window) starts there, runs `mimux terminal scratch <base>` on that host, whose own Mimux starts it in the home directory there and names it; one in a named directory adds `--dir <directory>`, which a host needs a Mimux recent enough to accept, and a host whose Mimux predates it refuses the session instead of starting it in its home directory.

The server relays a tab on another host by running `mimux terminal relay` there over `ssh`, which attaches through that host's own server, whether it keeps its sessions in tmux or herdr-core, so the phone needs no connection to that host. Tabs on a host therefore need its server running; while it restarts, they show their reconnect status and reattach. That host's server also handles Alt+w, Ctrl+Q, and the scratch marker on those tabs. Activity markers and program titles follow those tabs as they follow this machine's: while a client has a tab on another host open, the server's listings of that host's panes keep running and one more `ssh` process per host runs `mimux terminal activity watch` there, which sends that host's own compressed activity and title changes for the open sessions. While a host's Mimux cannot stream activity, because it predates that command or its server is not running, its sessions show no activity markers until the stream runs again. Push notifications, quick-read files, and the phone's quick uploads cover only this machine's sessions. Resolving a path a session on a host shows, and reading or listing it, runs `mimux forward <method>` on that host with the request on its input, so that host's own Mimux answers for its files and sessions; the host needs a Mimux recent enough to have that command. Uploading a file into a project on a host, which the phone does not offer, runs `mimux project upload <project> - --name=<name> --json` there with the file on its input, so that host's Mimux stores it in the project's current upload destination; the host needs a Mimux recent enough to read uploads from standard input. A hidden tab tells that host's server, which keeps it from sizing the session there, as this machine's hidden tabs do. A tab on a host stays after its session ends there, as this machine's tabs do, until a user closes it; opening it starts that session again.

Claude Code agents running on a host show up here too, as long as that host's Claude Code hooks report to its own Mimux: while a client follows every agent, as mimux-gui, the desktop pet, and the visible PWA do, this machine keeps one more `ssh` process per host running `mimux agents watch` there, and stops it shortly after the last such client leaves; answering one of those agents runs `mimux agents answer` on its host. While a host cannot be reached, its agents are unknown rather than shown as they last were.

## One workspace on two machines

Two machines that list each other under `[remote] hosts` can share one workspace: profiles and their projects, projects and their saved tabs, terminal layouts, keybars, actions, controls, command menus, the settings that are not specific to a machine, and paired devices. Each machine keeps its own LAN access, autostart and terminal shell setting, push subscriptions, active profile, and pairing codes.

Join them once from the machine whose workspace is up to date, after checking what joining would do:

```sh
mimux workspace join gus --dry-run
mimux workspace join gus
```

Joining makes the other machine a copy of this one's workspace: it takes every profile, project, saved tab, layout, keybar, action, control arrangement, command menu, and shared setting as this machine holds them, and deletes what this machine lacks. Only paired devices join both ways, so a phone paired with either machine works on both. A record both machines hold, such as a profile named `work` on each, matches by name and becomes one, and the other machine updates its own copy in place, so a window or page there that remembered it still finds it.

The dry run lists, by kind, what the other machine deletes, whose values it replaces, with the saved tabs and profile projects it loses, and which of its devices both keep. Both machines first apply their side of the join and discard it, so the dry run also lists every write either machine would refuse and why. A join with any refusal stops before changing either machine; change or remove those records and join again.

Otherwise the join backs up both databases into a `backups` folder beside each, readable only by you, adds the other machine's devices here, and has the other machine take this workspace. If the other machine still refuses a write then, it keeps its own workspace, the two machines stay unjoined, and the join reports what it refused. Once joined, an edit on either reaches the other within seconds while both answer, and when the other answers again. When both change the same thing while apart, the later change stands, so opening tabs in one project on both at once keeps one machine's tabs. Revoking a device on either machine ends its sessions on both. The phone app calls whichever machine answers, as [Several computers in one app](#several-computers-in-one-app) describes.

To undo a join, restore both machines before starting either: stop Mimux and anything else holding `mimux.db` (`fuser mimux.db` lists them), delete `mimux.db-wal` and `mimux.db-shm` beside it so SQLite does not replay the old write-ahead log onto the restored file, and copy the backup from `backups` over `mimux.db`. A machine restored alone still lists the other as joined and drifts apart from it.

`mimux workspace status` reports how this machine replicates each joined machine and what waits to apply, such as a project another one's name clashes with, a change from a machine whose clock runs minutes ahead, which applies once this clock catches up, or a change from a newer Mimux, which applies once this machine runs it too. A waiting change holds back no other. `mimux workspace leave gus` stops replicating on this machine only and keeps the workspace as it is. `mimux data import` refuses to run on a joined machine, since importing a snapshot replaces the workspace on both; `--force` imports anyway. The imported profiles, layouts, keybars, menus, controls, and actions that match this machine's take their places on both machines, and paired devices stay as they are.

## WebTransport streams

One WebTransport connection carries independent reliable streams for terminals, terminal activity, profile tabs, and pairing updates. Ordinary RPCs still use HTTP. There is no WebSocket fallback.

The server listens on UDP at its main HTTP port, normally 7681, on IPv4 and IPv6 interfaces. `mimux-server --webtransport-interface <ip> --webtransport-port <port>` overrides that listener. The browser discovers the stream address through authenticated `OpenStreamConnection`; it connects directly to the computer's hostname and UDP port. Every stream shares that one connection: after it fails to open, the next attempt waits for one shared, bounded backoff that returning to the app or regaining the network shortens, and a page without WebTransport, such as plain LAN HTTP, never requests it. [The retry policy](../crates/mimux-browser/src/shared/streaming/reconnect_backoff.rs) owns the delays; each stream's own reconnect delay resets only after it stayed open. Tailscale Serve continues to serve the HTTPS page and RPCs; it does not proxy this UDP connection.

The server generates short-lived certificates and rotates them daily. The authenticated bootstrap supplies certificate hashes and a single-use ticket bound to the paired browser's origin. No certificate files or browser trust installation are needed. Revoking a device or disabling its LAN listener closes its streams.

To test an installed iPhone PWA:

1. Run `just ship` to build, verify, and restart the installed server.
2. Keep Tailscale connected on the computer and phone. Permit the stream UDP port through the computer firewall on `tailscale0`; with UFW and the default port, use `sudo ufw allow in on tailscale0 to any port 7681 proto udp`.
3. Fully close and reopen the existing HTTPS PWA. The new service-worker cache version updates the client; reinstalling and pairing again are unnecessary.
4. Open several terminals, type, run a screen-redrawing program, switch tabs, and check that activity markers and shared profile tabs update.
5. Switch apps and return, lock and unlock the phone, then briefly disconnect and reconnect Tailscale. Confirm output resumes and input is neither lost nor duplicated.
6. Open Pair a device and pair another browser to check that completion appears immediately. Revoke that test device and confirm its streams stop.

The startup log includes `WebTransport UDP listener ready`. `ss -lunp` should show the configured UDP port. If the page loads but every stream fails, check that direct UDP route first. Desktop browser automation uses Chromium because Linux Playwright WebKit does not implement WebTransport; the installed iOS PWA check is separate.
