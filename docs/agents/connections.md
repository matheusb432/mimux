# Connections between devices and computers

This guide owns the contracts behind the user pages on [pairing](../connections.md), [several computers](../several-computers.md), [waking](../waking-computers.md) and [troubleshooting](../connection-troubleshooting.md).
[Client work](client.md#connections-and-shared-state) names the browser modules that implement the client side.

## Pairing and credentials

The server commits a pairing code's hash, origin, and expiry to SQLite before returning the code to the CLI or browser. The browser removes the code from the QR URL before exchanging it.
Pairing commits the device and completion record in one transaction before notifying watchers.
The authenticated WebTransport pairing stream sends the current pending, paired, expired, or unavailable state. Completion records survive restarts until expired grants are cleaned up; stream state itself is not persisted. Watchers are limited to eight concurrent streams and 15 minutes, and disconnecting releases the subscription.
When the stream cannot open or is interrupted, the issuing view checks the same committed status over HTTP until pairing completes, the code expires, or the view closes.

[Pairing attempts](../../crates/mimux-server/src/connections/pairing_attempts.rs) count a device behind a proxy by the address the local proxy supplies. Local programs and pages count as one client, and so do forwarded requests from unidentified devices, including requests through Tailscale Serve that name a loopback host. A cap across all clients limits attempts even when a device has several addresses.

Pairing returns a device credential. The app saves it in browser storage and sends it in the `Authorization: Bearer` header. The computer that served the app also sets it as an HttpOnly cookie, which the app falls back to when that computer refuses the header.
The paired marker in localStorage opens an existing client while its credential is checked and grants no access.

When the app calls another computer from its own address, that computer checks that the address belongs to its own site, the registrable domain browsers compare for `SameSite` cookies. In a tailnet, all addresses share the `<tailnet>.ts.net` site. It accepts the credential only from pages at the app's address or from native clients.

Older pairings continue to work with the cookie from the computer that served the app and with credentials from computers added by hand. The app adopts one of those credentials if the original computer accepts it. Otherwise it pairs again through that computer's cookie to get one, and revokes the old pairing unless an open window's terminals may still depend on it. Windows coordinate through Web Locks; without them, a window checks its own terminals. If the browser cannot retain the new credential, the app stays on the cookie.

A device with a passcode cannot register for push notifications. Subscriptions belong to the computer, so once the app learns the device has a passcode it unsubscribes the browser, and each computer drops the subscription at its next notification.

Connection control commands require the matching installed server binary and its current-user state directory. They never infer authority from a local TCP connection.

## Terminal connection

One WebTransport connection carries independent reliable streams for terminals, terminal activity, profile tabs, and pairing updates. Ordinary RPCs still use HTTP. There is no WebSocket fallback.

By default, WebTransport listens on UDP at the main HTTP port, normally 7681. It binds loopback, `server.proxy_stream_ip` if configured, and the Tailscale addresses reported by `mimux tailscale status` while Tailscale Serve maps Mimux. Disabling access closes the connections for that route. See [the mapping](#how-the-server-follows-the-tailscale-mapping) for when the server reads the Serve mapping and how it retains the existing listener if the mapping conflicts. See the [listeners](../../crates/mimux-server/src/webtransport/listeners.rs) for which addresses each route binds.

`mimux-server --webtransport-interface <ip>` binds the specified address instead. For example, use `::` for every interface behind another proxy. Use `--webtransport-port <port>` to change the UDP port. The browser gets the stream address from authenticated `OpenStreamConnection` and connects directly to that hostname and UDP port. Tailscale Serve handles the HTTPS page and RPCs. The UDP connection goes directly to Mimux.

All streams share one connection. If the connection fails to open, they share one retry delay that increases up to a maximum. Returning to the app, regaining the network, displaying a terminal, or choosing its **Retry** shortens the delay. A page without WebTransport skips the connection request. Each stream also has its own reconnect delay that resets after the stream stays open. See the [retry policy](../../crates/mimux-browser/src/shared/streaming/reconnect_backoff.rs) for exact timings.

When its computer is about to go to sleep or shut down, the server opens a stream of its own on each connection, sends a notice saying so, waits briefly for the browser to receive it, and closes the connection. Chromium reports a lost connection without the server's reason, so the app reads each stream the server opens to display the reason from the notice.

[Terminal streams](terminal/streams.md) describes the heartbeat, retirement of a connection that stops answering, and stream resumption.

The server generates short-lived certificates and rotates them daily. The authenticated bootstrap supplies certificate hashes and a single-use ticket bound to the paired browser's origin, so no certificate files or browser trust are needed. Revoking a device closes its streams.

Anyone who can reach that port can cause a refused session, a failed handshake, or a connection over the limit. The server logs [a few such refusals per minute](../../crates/mimux-server/src/connections/refusal_log.rs), with each line reporting how many it skipped since the previous one.

On iPhones with Tailscale older than 1.106.3, packets sent to a sleeping or powered-off computer, including the app's status checks, can exhaust [Tailscale's packet buffers](https://github.com/tailscale/tailscale/issues/21773), which stops every tailnet connection on the phone. During the outage, an awake computer's `tailscaled` journal logs `magicsock: new contact: peer=[…] … via=derp` for the phone every few seconds. On a computer, `tailscale debug netmap` shows a fixed phone's `Cap` as 152 or higher.

### How the server follows the Tailscale mapping

The server uses the Tailscale Serve mapping to update the Tailscale name its loopback listener accepts, the origin it advertises to workspace peers, and the addresses its stream listener binds.
Connections, pairing, enable, and disable read the mapping. The [server also checks it](../../crates/mimux-server/src/tailscale_serve.rs) at these times.

- At startup and periodically after, when the server is not hermetic and no `--webtransport-interface` fixes its stream address.
- Periodically while the server has joined peers, starting when it gains the first.
- Soon after a client reaches the server by name while its Tailscale addresses are not bound, so a mapping made outside Mimux takes effect once a client asks.

The server spaces reads requested by replication or a client a short time apart. A request that names a host the loopback listener does not know also has [the loopback host check](../../crates/mimux-server/src/connections/loopback_hosts.rs) read the mapping, which updates only the Tailscale name. The server keeps the previous name, origin, and stream addresses if the report is conflicting or unavailable.

## Moving between computers

The app opens on the last computer it used and shows what the phone last saved for Home and the tab rail, or placeholders on a first launch. If that computer fails or stays silent past a short grace period, the app switches without reloading as soon as another computer answers and recognizes the pairing. A pairing link always pairs with the computer that served the app.

While visible, the app checks the current computer every few seconds, or every half minute while the stream connection is open. If checks fail for longer than a server restart may take, it moves to another computer that answers and reopens its streams there, keeping the current view on screen. Until one answers, it shows saved data and keeps checking at increasing intervals. It returns to the first computer if the replacement stops answering, or when the user selects it. See the [gateway policy](../../crates/mimux-browser/src/views/connections/gateway_choice.rs) for the timings.

After a computer announces that it is going down, the app moves at once and waits before checking it again, since it may still respond briefly.

Each computer has its own active profile. The app follows the active profile on the current computer and remembers the shared identity of the profile it displays, so on a move it makes that profile active on the new computer. A settings page for a profile, layout, keybar, menu, or action returns to its list, because those pages use IDs each computer assigns.

For audio on another computer, the app uses the file preview, which reads the whole file because the audio player cannot send the credential. The computer that served the app handles push notifications. Browser preferences belong to the app's address and are shared across computers.

[The status rules](../../crates/mimux-browser/src/views/connections/connection_status.rs) decide which hosts the status mark names, which status takes priority, and when tapping it opens Computers instead of its details.

### Client versions

The status mark warns when a computer and the app were built from different protobuf definitions. The app compares release versions first. A build that reports a commit but no version ranks below a versioned build. If the versions match or both are missing, commit times decide, and commits made in the same second tie. Without a recorded commit the order is unknown.

**Update app** downloads the current computer's client, saves it under the installed app's own address, and reloads. An older version from a computer that comes back online cannot replace a newer one the app has saved; a download without a recorded commit replaces it. If the app is open while the computer that served it updates, it reloads itself once to that computer's new version, unless it already runs a newer one. Only that computer can update the code that starts the app offline.

If the computer that served the app takes more than a second to send it, the installed app starts the last complete version it received from there.

## Commands on other hosts

| Action | Command run on the host over SSH |
| -- | -- |
| Attach a terminal | `mimux terminal relay` |
| Start a project session | `mimux project sessions <project> <session>` |
| Start a session outside a project | `mimux terminal scratch <base>`, with `--dir <directory>` for a named directory |
| Delete a session | `mimux terminal delete <session>` |
| List sessions and panes | `mimux terminal panes --json` |
| Follow activity and titles while a client has a tab open | `mimux terminal activity watch` |
| Follow agents while a client shows them | `mimux agents watch` |
| Answer an agent | `mimux agents answer` |
| Resolve, read or list paths | `mimux forward <method>` with the request on standard input |
| Upload to a project | `mimux project upload <project> - --name=<name> --json` with the file on standard input |

The host needs Mimux on its non-interactive `PATH`, a running server, and for a project session an active project with the same ID and an existing directory. A host with an older Mimux that lacks a command or flag refuses the request; without the activity command, its markers are absent.
The host's server handles Alt+w, Ctrl+Q, and the scratch marker. Hiding a tab tells it to leave the hidden tab out of session sizing.
If a host reports a name other than its alias, the server refuses it, logs a warning, and shows the reason in its thread replication status. It also warns at startup if `hosts` includes this machine's own name.

## Host outages in clients

While a host is marked unreachable, the server refuses attempts to open a tab, create or delete a session, forward a request, or upload there without running SSH, asks for another check soon, and says what failed, why, and since when. If an operation cannot reach a host previously marked reachable, the server marks it unreachable. A connection that breaks after SSH login leaves the status as it was, since the host may have closed the connection itself.
A host that previously reported successfully produces one brief reconnect notice when it disconnects. Repeated failures leave the notice on its original timer. Session listing and agent observation report their status separately, so a host with an unavailable agent service can still be used.

The phone treats a host as away if the server reports it as asleep or off, or if the host announced sleep or shutdown. It hides the host's tabs from the tab rail, project chips, drawer, and session steps, and shows an away mark with their count in their place.
If the app starts or resumes on an away tab, or if its host goes away or refuses the tab while it has had no recent use, the app switches to the project's open session on a reachable host, the nearest open tab in the rail, or Home, in that order. A tab opened from the away sheet stays visible. See the [landing rules](../../crates/mimux-browser/src/views/terminal/host_away_landing.rs).
If a previously reachable host stops answering for another reason, the app keeps its last listed sessions, dimmed and marked unavailable. A refusal uses the warning color. A tab that gave up reconnecting or a session the host could not open uses the danger color.
The phone reattaches tabs that are reconnecting, that gave up, or that were refused once the server lists the host as reachable, even if it missed the outage itself. mimux-gui reattaches from the tab's host card.

## Host checks

[The server](../../crates/mimux-server/src/remote_hosts.rs) lists sessions by running `mimux terminal panes --json` over SSH without prompting for credentials. It checks often while a client follows the host's sessions, as mimux-gui and the visible PWA do, or watches a tab's activity there. Otherwise it checks less often to track when each host last answered. It also checks on explicit refresh. Both session and activity tracking use the same pane listing.

The server keeps a dedicated SSH connection open and requests each listing from the same running command. A host with an older Mimux that predates [repeated listings](../../crates/mimux-wire/src/terminal/pane_listing.rs) needs a separate connection per listing.

The host monitor retries unavailable hosts at increasing intervals up to a maximum. These events request an immediate check and reset the retry interval.

- A tab on the host opens, or another operation there succeeds, such as starting a session or reading a file.
- Tailscale reports the host back.
- The host responds to this machine's workspace replication again or announces it woke.
- This machine resumes from sleep. For the next half minute, an unresponsive host is checked every few seconds to allow time for the local network to come up.

Signals that repeatedly lead to failed checks, such as a stale Tailscale report, trigger checks less often, down to the longest retry interval. A host's own wake announcement still triggers an immediate check.

The GUI and visible PWA follow the monitor's snapshots, so session lists and creation options return automatically when a host answers, and its tabs reattach. Workspace replication and agent observation resume immediately. During an outage, both retry on their own schedules. Requests to list hosts again leave agent observation on its retry schedule. The server logs the reason and start time when a host goes away and the duration when it returns, once per change.

### Diagnosing an unresponsive host

The server reports whether the host is asleep or off, awake with Mimux unresponsive, or unreachable over the network. The awake diagnosis requires SSH login to have succeeded. If the evidence is inconclusive, for example because SSH was refused or its key rejected, the server reports that the host is unresponsive and includes the SSH error in diagnostics. The [classification rules](../../crates/mimux-models/src/terminal/remote_host/unavailability.rs) specify which signals support each diagnosis.

The server checks SSH and Mimux failures, reads `tailscale status --json`, and matches the host to a Tailscale machine by the destination name in its SSH configuration. It also probes the last private address that Tailscale reached directly on the local network. That address survives server restarts and stays available while Tailscale uses a relay or IPv6. It is replaced when Tailscale connects directly at another private address and discarded when Tailscale connects directly over the internet. The probe is skipped when the host's [wake configuration](../waking-computers.md#wake-a-computer) shows that this computer is away from the host's home network.

Tailscale can show a machine online for hours after it goes to sleep. If SSH to a machine listed online times out, has no route, loses the connection, or takes too long, the server sends a `tailscale ping`. A reply points to a network problem. If there is no reply, the server reads Tailscale status again.

The server treats the machine as gone only after two consecutive pings without a reply and two status reads showing this computer online with no warning that could affect its own Tailscale connection. This includes warnings about the local network, coordination or relay servers, and warnings the server does not recognize. Otherwise the ping leaves the reported diagnosis unchanged.

A response at the host's address, including an SSH refusal, resets the count. A reply on the local network or this computer resuming from sleep also resets it. If `tailscale ping` itself stops working, the server logs one warning and the failed pings do not count.

If the host failed its last check and Tailscale indicates it is gone, the server can date the outage from Tailscale when that time is later than the host's last response, for example after a server restart during the outage. For a machine listed offline, it uses when Tailscale last saw it. For a machine still listed online, it uses this computer's last handshake with it. If there is no such handshake, it reports the host asleep or off without a time.

In this state the server delays another SSH attempt until you retry, open one of the host's tabs, or create a session there. An attempt also follows any of the signs of life above, a response on the local network, or, if the pause began after unanswered pings, a later ping that no longer counts as unanswered. The server retries anyway once it has skipped SSH for the maximum retry interval. See the [Tailscale poller](../../crates/mimux-server/src/remote_hosts/tailnet.rs) for how often it reads status, pings, and probes the local network.

### Sleep, shutdown, and wake announcements

Hosts that replicate the workspace send power announcements on the replication stream their peers already follow. The announcing server uses logind's `sleep:shutdown` delay inhibitor, which briefly holds sleep or shutdown so the server can notify peers and clients. It releases the hold after each peer acknowledges the notice or its stream ends, subject to a deadline well within logind's limit. A hung or sleeping peer with an open stream can hold it until that deadline.

From the sleep announcement until the machine wakes, the server closes each new connection with the notice. If it remains awake for [long enough](../../crates/mimux-server/src/power_announcement.rs), for example when a driver hangs during suspend, it logs `this machine's sleep appears stuck`, announces a wake, and resumes serving clients. Time spent asleep does not count toward that limit. A shutdown notice lasts until the server stops.

The server that receives the notice marks the host gone immediately, using the time the notice arrived and the reason the host gave, for example "tower went to sleep at 20:22 (idle)" or "tower shut down at 20:22".

- The host reports a lid close when the lid is closed and logind's action for the current state (docked, on external power, or neither) suspends it.
- On GNOME it compares time since local keyboard activity with GNOME's idle suspend delay. Without GNOME's idle monitor, it reports idle sleep if the foreground session recently marked itself idle in logind. A hypridle listener can set that idle hint just before suspending.

If the cause is unknown, the host omits it.

Since the host may still answer before it suspends, the monitor waits a few seconds before retrying. It ignores results from checks started before the pause ended, even if they arrive later. A wake announcement or this computer resuming from sleep ends the pause early. After the pause, a manual retry, tab refusal, or sign of life can start a check. The same triggers as for the Tailscale pause apply, including a retry at the maximum interval in case the wake notice was lost.

The announcement takes precedence over the inferred diagnosis until the host's SSH server (`sshd`) responds, even with a refusal, or the host answers through Mimux, on the local network, or to a Tailscale ping. If the network goes down before the announcement arrives, the server uses the checks above to diagnose the outage.

When a host wakes, it pulls this machine's workspace records. This causes the local server to follow its stream again immediately, so the wake announcement arrives within seconds even after a long sleep. The server checks the host as soon as it receives the notice. Once the host answers, Connections shows when it woke and how long it slept, for example "Woke at 20:36 after 14 min asleep".

The receiving server logs `remote host announced it goes down` and `remote host announced it woke` with the host name. The announcing server logs one of these messages.

- `this machine goes down; the other boxes and its clients were told`, with how long delivery took.
- `this machine goes down; its clients were told, and no other box shares its workspace`
- `this machine goes down; not every other box and client is known to have been told`

Each entry includes these fields.

- `finished` records whether every peer acknowledged or lost its stream and every connection closed before the deadline.
- `peers_told`, `peers_unconfirmed`, `peers_silent`, `peers_gone`, and `peers_absent` count peers that acknowledged, ran an older build without acknowledgements, stayed silent past the deadline, lost their stream first, or shared the workspace without following this machine at the time, respectively.
- `clients_told` counts transport acknowledgements, which confirm delivery to the client but do not show whether the app read the notice. `clients_missed` counts clients whose connections closed before acknowledgement.

## Waking hosts

`mimux wake` has the server send three copies of the packet to the broadcast address of the network whose default gateway is the home router, on that interface even if another card shares the network. `--wait` follows the server's host listings and requests a check every few seconds. The [wake decision](../../crates/mimux-models/src/terminal/remote_host/wake.rs) picks the interface, and the [wake progress rules](../../crates/mimux-models/src/terminal/remote_host/wake_progress.rs) define when Wake appears, the timing, and what counts as a response.
Paired devices use `WakeRemoteHost`. The server reports whether it can wake each host alongside the host's sessions and each workspace computer it advertises, and reads the network again as the computer moves. It cannot identify its network before it has resolved its gateway's MAC address. Workspace peers advertise which hosts they can wake through their [`host_wake` presence list](../../crates/mimux-wire/src/host_wake.rs).
[The configuration reader](../../crates/mimux-infra/src/remote_hosts.rs) ignores a malformed `wake` or `wake_relay` and keeps `hosts`. A relay address must be an `http` or `https` URL with a host and no credentials or fragment.

Computers combines the home phone's list with the workspace computer's list. Computers with the same name share a card, and one appears awake if either source reaches it. The app wakes through the workspace computer if it can send the packet and falls back to the home phone.
When a paired app checks its pairing, the workspace computer supplies the relay address and, once available, its listener and certificate fingerprints. The app keeps what the computer in use names, so it can reach the phone when no computer answers, and forgets a relay the current computer does not name. If the phone's last reported address stops answering, it tries the configured name.
