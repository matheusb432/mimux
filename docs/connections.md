# Connect a phone to Mimux

After installing Mimux, run:

```sh
mimux connect
```

This prepares and starts the current-user service when necessary. When network access is enabled, it prints a working six-digit pairing code, its phone link, and a QR code, then opens Connections with that same code. Repeating it on a healthy installation preserves the server and terminals. Use `--no-open` to print the computer management link instead of opening a browser. Terminal output uses color when attached to a terminal; redirected output and `NO_COLOR` stay plain.

For phone terminals, use the Tailscale HTTPS address. Follow [Tailscale setup](tailscale-access.md), then choose Pair a device in Connections. Allow the WebTransport UDP port on the computer as described [below](#webtransport-streams). Plain LAN HTTP supports files and ordinary requests, but cannot open terminal streams.

At the HTTPS address, add Mimux to the phone's Home Screen before pairing, then open the new icon and enter the code. The mobile browser presents installation instructions first, with an option to continue in the browser. LAN HTTP opens the pairing form directly and explains that terminals and app installation require HTTPS. Browser and installed-app sessions pair separately. [Apple documents the Share, Add to Home Screen, and Open as Web App controls](https://support.apple.com/guide/iphone/iphea86e5236/ios). Scanning the QR fills the browser code; the installed app can use the same code while it remains unused. The phone needs no Mimux binary. LAN file access needs no Tailscale account; connect both devices to the same router.

## Addresses and trust

LAN is opt-in, unencrypted HTTP on private IPv4 networks. Paired browsers have access to the computer user's files; terminal streams also require a secure page, such as the Tailscale HTTPS address. Use a network you trust. The application requires a credential even when a caller reaches it through loopback or a Tailscale proxy.

Mimux saves a separate LAN port and reports the computer's LAN IP addresses. On Linux, address selection uses the default-route interface so container bridges and secondary VPN interfaces do not become phone addresses. Automatic local hostname discovery is deferred to MUX-0224.

Enabling or disabling LAN preserves the loopback listener, Tailscale target, and named shell manager. Disabling LAN closes its clients but retains named shells. Restarting the server process still ends direct shells.

Pairing codes expire after 15 minutes and work once. Their hashes, origin, and expiry are committed to SQLite before the CLI or browser receives them. Generating a new code replaces the pending code for that address. The server allows five pairing attempts per minute across clients. The browser removes the code from a QR URL before exchanging it. Device credentials remain long random values stored in HttpOnly cookies; the server stores their hashes. Pairing persists across server restarts until revoked or browser storage is lost or cleared. Browser cookie retention limits still apply.

The authenticated WebTransport pairing stream sends the current pending, paired, expired, or unavailable state. Pairing commits the device and completion record in one transaction before notifying watchers. The issuing view displays the device name and refreshes the device list on completion. Completion records survive restarts until expired grants are cleaned up; stream state itself is not persisted. Watchers are limited to eight concurrent streams and 15 minutes, and disconnecting releases the subscription.

When the pairing stream cannot open or is interrupted, the issuing view checks the same committed status through authenticated HTTP requests until pairing completes, the code expires, or the view closes. This lets a browser using LAN HTTP observe completion too. It does not enable terminal streams over HTTP.

Connections identifies the current browser in the device list. Revocation asks for confirmation before removing access; revoking the current browser returns it to pairing immediately. Revoking a device also ends its open [app pages](apps.md) and file previews.

The browser stores a paired marker in localStorage to open an existing client immediately while its cookie is checked. The marker grants no access. A disconnected or unpaired client retains application navigation, with pairing and recovery available under Settings > Connections. After pairing or an explicit successful reconnect, the browser reloads application data.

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

The global `--port` selects the existing loopback service, while `--listen-port` selects the independent LAN listener. Existing port precedence remains `--port`, `MIMUX_PORT`, user configuration, then 7681. Run `mimux setup` to update a registered service after changing its loopback port.

Connection JSON output uses `schema_version: 1`. LAN status distinguishes the running listener (`enabled`) from the saved restart preference (`configured_enabled`) and includes LAN IP addresses and the last activation problem as a stable `issue` code: `port_unavailable` or `restart_setting_unsaved`. Control commands require the matching installed server binary and its current-user state directory. They never infer authority from a local TCP connection.

## Tailscale and installation

[Tailscale HTTPS](tailscale-access.md) provides the secure page required for phone terminal streams. Connections detects an already usable installation and can configure its Mimux Serve mapping. It does not install Tailscale, sign in, manage accounts, or overwrite unrelated mappings.

```sh
mimux tailscale status
mimux tailscale enable
mimux pair --via tailscale
```

Pair separately at the HTTPS origin. LAN and Tailscale have separate browser storage and home-screen installations.

LAN HTTP still serves files and ordinary requests. Terminal, activity, profile-tab, and pairing updates now use WebTransport, which requires the page to use HTTPS or a browser-trusted loopback origin. Use the Tailscale HTTPS address for the phone PWA. Clipboard APIs, push notifications, and service-worker caching also require a secure page. At the Tailscale HTTPS address, use the browser's Add to Home Screen or Install action. After successful caching, Mimux can open a disconnected screen when the server is down or the proxy fails; terminal and file operations still require the computer.

## Several computers in one app

One installed app can use every computer in your tailnet. Install it from one computer's Tailscale HTTPS address. On each other computer, enable Tailscale access and run `mimux pair --via tailscale`. In the app, open Connections, choose Add computer, and enter that computer's HTTPS address and code. The app pairs and switches to it. Computers in Connections lists every paired computer and switches between them; switching reloads the app. Removing a computer revokes this app's device there and forgets it; an offline computer keeps the device until you revoke it from that computer's Connections. Update every computer to a version with this feature. When a computer was built from different protobuf definitions than the app, a notice asks you to update both. An app left open while the computer that served it was updated reloads itself once to that computer's new version.

The app keeps working when the computer that served it is off, as long as its shell is cached. Launching it waits briefly for that computer, then opens the cached app on the selected computer; Connections stays available to switch to a reachable one. Install from the computer that is on most often, since every launch waits on it.

Connections reports failed saves and keeps its controls available to retry. If pairing succeeds but the computer cannot be saved, allow browser storage and retry in the same form; a new pairing code is unnecessary.

The app calls other computers from its own address. A computer accepts such calls only from its own site, the registrable domain that browsers compare for `SameSite` cookies. In a tailnet, every address shares the `<tailnet>.ts.net` site, so computers in another tailnet or on the public internet are refused. The device credential remains an HttpOnly cookie for the other computer's address, bound to the app's address, so that computer lists the device under the app's address. Each computer needs its own reachable WebTransport UDP port, as described [below](#webtransport-streams).

Push notifications and plain LAN HTTP addresses still work only on the computer that served the app. Browser preferences are shared by all computers because they belong to the app's address.

### When a computer is off

The computer you switch to in Connections is your preferred computer. When the app starts, it checks every paired computer at once and uses the preferred one if it answers. If the preferred computer fails, or stays silent past a short grace period while another one answers, the app uses the first other computer in Connections order that answers and recognizes this app. A pairing link always uses the computer that served the app.

While the app is visible, it checks the computer it uses every few seconds, or every half minute while a stream connection to it is open, since that connection's loss starts a check at once. Once those checks have failed for longer than a server restart takes, the app reloads on the first other paired computer that answers; until one answers, it shows that the computer is not answering and keeps checking with a bounded backoff. It never leaves a computer that answers. [The failover policy](../crates/mimux-browser/src/views/connections/computer_failover.rs) owns the timings.

A banner names the computer that is not answering and the one in use, and Home's computer button names the computer in use. Terminal sessions and files stay on the computer that runs them: the other computer shows its own profiles, tabs, and sessions, and the preferred computer's terminals are there again when the app returns to it. While the app uses another computer, it checks the preferred one and offers to switch back once it answers; it does not switch back during the session while the computer in use answers, so an unstable computer cannot move you back and forth. Reloads keep the other computer for the session. Reopening the app tries the preferred computer first again. To keep using the other computer, choose Make preferred on it in Connections.

The installed app runs the version it last received from the computer that served it. Update that computer, then open the app while it answers so the new version is cached for when it is off.

## Sessions on other hosts

A profile's tabs can attach to tmux sessions running on other machines you reach over SSH, such as another computer in your tailnet. List their SSH host aliases in Mimux's `config.toml`, then restart the server:

```toml
[remote]
hosts = ["notebook", "build-box"]
```

Each entry is a destination from your SSH configuration, so its `HostName`, `User`, keys, and connection sharing apply. [The configuration reader](../crates/mimux-infra/src/remote_hosts.rs) rejects malformed or repeated entries and a list left at its former `ghostty.hosts` location; the server ignores an unreadable list and logs why. Each machine names the others with its own aliases, so `mimux data export` omits `remote.hosts` and the tabs on other hosts, and `mimux data import` keeps the receiving machine's.

[The server](../crates/mimux-server/src/remote_hosts.rs) lists each host's tmux sessions over SSH, without prompting for credentials, periodically while a client follows them, as mimux-gui and the visible PWA do, or follows the activity of a tab on that host, and on explicit refresh requests; one listing of the host's panes serves both. It keeps checking unavailable hosts with a bounded backoff; the monitor owns the retry timings. Both the GUI and visible PWA follow its snapshots, so a host's sessions and creation choices return automatically when it answers.

An unavailable host stays dormant: it produces no ordinary creation offers or permanent Agents warning. A host that disconnects after reporting successfully produces one brief reconnect notice; the [connection model](../crates/mimux-models/src/terminal/remote_host.rs) owns its lifetime, and repeated failures do not extend it. Saved and open tabs remain available during an outage, with reconnect status in the affected terminal. The GUI's Hosts palette command and the PWA's SSH hosts section in Connections expose availability, Retry, and expandable diagnostics, and when a host is not running, when it was last seen; the server refreshes a running host's last contact without sending it to clients. Searching a host's full name in the GUI also reveals it while offline. Session listing and agent observation have separate status, so an unavailable agent service does not hide a usable host.

Sessions whose names follow a project's session grammar join that project on the phone, after its sessions on this machine, and their session buttons name the host, such as `notebook 2`; a host shows only the sessions it runs and the saved tabs on it. When another host answers, each project ends with a button for reachable hosts. It starts the project's main session on a host, or its next free numbered session there once the main session exists. With one reachable host, the button names it and starts that session at once; otherwise it opens a menu listing each reachable host with the session it would start. Starting one runs `mimux project sessions <project> <session>` on that host, so its own Mimux starts the session in the project's directory there; the host needs Mimux on its non-interactive `PATH`, a running server, and an active project with the same ID. Deleting one runs `mimux terminal delete <session>` there, which also closes that host's own tabs for it, then closes its tabs here. A session outside every project, such as one the [quake window](gui.md#quake-window) starts there, runs `mimux terminal scratch <base>` on that host, whose own Mimux starts it in the home directory there and names it.

The server relays a tab on another host by running `ssh -t <host>` with the same tmux attachment it uses for this machine's sessions, so the phone needs no connection to that host. Activity markers and program titles follow those tabs as they follow this machine's: while a client has a tab on another host open, the server's listings of that host's panes keep running and one more `ssh` process per host runs `mimux terminal activity watch` there, which sends that host's own compressed activity and title changes for the open sessions. A host whose Mimux predates that command, or whose server is not running, has each open session's output watched on its own `ssh` connection instead, until its stream runs. Push notifications, quick-read files, and the phone's quick uploads cover only this machine's sessions. Resolving a path a session on a host shows, and reading or listing it, runs `mimux forward <method>` on that host with the request on its input, so that host's own Mimux answers for its files and sessions; the host needs a Mimux recent enough to have that command. Uploading a file into a project on a host, which the phone does not offer, runs `mimux project upload <project> - --name=<name> --json` there with the file on its input, so that host's Mimux stores it in the project's current upload destination; the host needs a Mimux recent enough to read uploads from standard input. Every attachment sizes the shared window, including the phone's hidden tabs, because this machine cannot name its tmux client on the other host. A tab on a host stays after its session ends there, as this machine's tabs do, until a user closes it; opening it starts that session again.

Claude Code agents running on a host show up here too, as long as that host's Claude Code hooks report to its own Mimux: while a client follows every agent, as mimux-gui, the desktop pet, and the visible PWA do, this machine keeps one more `ssh` process per host running `mimux agents watch` there, and stops it shortly after the last such client leaves; answering one of those agents runs `mimux agents answer` on its host. While a host cannot be reached, its agents are unknown rather than shown as they last were.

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
