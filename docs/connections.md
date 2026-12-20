# Connect a phone to Mimux

Before pairing, read the [security model](security-model.md). A paired phone can run commands as you and access the other computers in your joined workspace.

After installing Mimux, run:

```sh
mimux connect
```

The command prepares and starts the current-user service if needed. It sets and prints the machine name using the same rules as [setup](platform-installation.md). Use `--name NAME` to choose the name. If Mimux cannot start, for example because it cannot read its configuration or another process owns its port, the command prints the error followed by the results of [`mimux doctor`](platform-installation.md#checking-the-setup).

A running server keeps its startup name. To change it when `connect` rejects a different `--name`, run `mimux setup --name NAME`, then `mimux up`. With Tailscale access enabled, `connect` prints a six-digit pairing code, a phone link, and a QR code, then opens Connections with the same code. Running it again on a healthy installation preserves the server and terminals. Use `--no-open` to print the computer management link without opening a browser. Output uses color in a terminal and plain text when redirected or when `NO_COLOR` is set.

For phone access, use the Tailscale HTTPS address or [your own HTTPS address](#your-own-https-address). Follow [Tailscale setup](tailscale-access.md), then choose Pair a device in Connections. Allow the WebTransport UDP port on the computer when its firewall filters Tailscale traffic, as described [below](#webtransport-streams).

Open the HTTPS address on your phone, add Mimux to the Home Screen, then pair from the new icon. The installed app has its own storage, so it pairs separately from the browser. The mobile browser shows installation instructions first and offers the option to continue in the browser. On iPhone, see [Apple's steps for Share, Add to Home Screen, and Open as Web App](https://support.apple.com/guide/iphone/open-as-web-app-iphea86e5236/ios).

If you opened a pairing link or QR code, the instructions show the code and a **Copy code** button. Continuing in the browser uses up the code. Run `mimux pair` for a fresh code for the installed app.

The pairing form's **Paste code** button accepts a six-digit code or a pairing link from the clipboard and pairs immediately. If the link is for a different address, the form names that address and leaves the app unpaired. The phone needs no Mimux binary.

## Addresses and trust

Mimux serves phones through Tailscale Serve or a configured HTTPS proxy. Keep your pairing codes private and revoke devices you no longer use. If you paired over unencrypted LAN HTTP, pair again at the HTTPS address. Update each computer in a shared workspace so they all reject credentials from LAN HTTP.

The local HTTP listener runs on loopback. It accepts loopback and localhost names, the configured proxy host and port, and the computer's Tailscale name while Tailscale access is on. This prevents a website from gaining access by pointing its own domain at this computer. Workspace access requires a credential on each route.

Pairing codes work once and expire after 15 minutes. Generating a code replaces the pending one for that address. The server commits the code's hash, origin, and expiry to SQLite before returning the code to the CLI or browser. The browser removes the code from the QR URL before exchanging it.

Each client gets a few attempts per minute. A device behind a proxy counts by the address the local proxy supplies. Local programs and pages count as one client. Forwarded requests from unidentified devices also share one client's limit, including requests through Tailscale Serve that name a loopback host. A cap across all clients limits attempts even when a device has several addresses. See the [pairing attempt limits](../crates/mimux-server/src/connections/pairing_attempts.rs).

Device credentials are long random values. The browser keeps one in an HttpOnly cookie, and the app also keeps it in its own storage as described in [Several computers in one app](#several-computers-in-one-app). The server stores the hashes. Pairing survives server restarts and lasts until revocation or loss of browser storage, subject to the browser's cookie retention limits.

The authenticated WebTransport pairing stream sends the current pending, paired, expired, or unavailable state. Pairing commits the device and completion record in one transaction before notifying watchers. The issuing view displays the device name and refreshes the device list on completion. Completion records survive restarts until expired grants are cleaned up; stream state itself is not persisted. Watchers are limited to eight concurrent streams and 15 minutes, and disconnecting releases the subscription.

When the pairing stream cannot open or is interrupted, the issuing view checks the same committed status through authenticated HTTP requests until pairing completes, the code expires, or the view closes.

Connections identifies the current browser in the device list. Revocation asks for confirmation before removing access; revoking the current browser returns it to pairing immediately. Revoking a device also ends its open [app pages](apps.md) and file previews.

The browser stores a paired marker in localStorage to open an existing client immediately while its credential is checked. The marker grants no access. A disconnected or unpaired client retains application navigation, with pairing and recovery available under Settings > Connections. After pairing, the browser reloads the application; after an explicit successful reconnect, it refreshes application data in place.

## Command-line controls

```sh
mimux pair --via tailscale
mimux devices list --json
mimux devices revoke <device-id>
```

Each port selects a separate server instance with its own loopback listener and [local socket](agents/backend.md#local-socket). The global `--port` of `mimux`, `pwf` and `gtl` selects the instance they reach. Port precedence is `--port`, `MIMUX_PORT`, `server.port` in the user configuration, then 7681. Run `mimux setup` to update a registered service after changing its loopback port; its data and configuration stay where they are.

Connection JSON output uses `schema_version: 1`. Control commands require the matching installed server binary and its current-user state directory. They never infer authority from a local TCP connection.

## Devices with a passcode

A paired device can need a passcode before it reaches anything on the computer, such as a phone that other people use too. Only this computer gives a device a [passcode of digits](../crates/mimux-models/src/connections/device_lock.rs), when pairing it or later:

```sh
mimux pair --via tailscale --passcode-stdin
mimux devices passcode set <device-id>
mimux devices passcode clear <device-id>
```

`pair --passcode-stdin` and `devices passcode set` read the passcode from standard input, without echo when that is a terminal, so it stays out of shell history and process lists. A device paired with a passcode needs it from its first page. `mimux devices list` marks each device that needs one. Setting or clearing a passcode ends the device's open sessions, terminals, app pages, and file previews included.

A locked device can see its paired and locked status, the computer name, and the home phone's [wake relay](#waking-through-the-home-phone), in addition to the information an unpaired browser can see. The computer refuses all other requests until the device unlocks, with one exception. The device can pair again using a fresh code.

Unlocking lasts for [a limited time](../crates/mimux-infra/src/connections.rs). When that time expires, the device's sessions end and the app asks for the passcode again. The app also asks when it returns after [a few minutes away](../crates/mimux-browser/src/views/connections/device_lock/kept_unlock.rs). Each browser tab and the installed app unlock separately.

Each computer allows [a few wrong passcodes per device within a time window](../crates/mimux-server/src/connections/unlock_attempts.rs), then says how long to wait. The computer stores the passcode as a salted hash.

On [one workspace on several machines](#one-workspace-on-several-machines), the passcode travels with the device, so a passcode set on any joined machine locks the device on each, and one unlock opens them all. A machine the passcode has not reached yet still lets the device in without it, and refuses to unlock it until the passcode arrives, when it ends the device's sessions.

A device with a passcode cannot pair other devices, since a fresh pairing would have none, and cannot register for push notifications, whose text would show on its locked screen. Subscriptions belong to the computer rather than to a device, so the app ends one its browser made before: once it learns the device has a passcode, it unsubscribes the browser, and each computer drops the subscription at its next notification.

## Tailscale and installation

[Tailscale HTTPS](tailscale-access.md) provides the secure page required for phone terminal streams. Connections detects an already usable installation and can configure its Mimux Serve mapping. It does not install Tailscale, sign in, manage accounts, or overwrite unrelated mappings.

```sh
mimux tailscale status
mimux tailscale enable
mimux pair --via tailscale
```

Terminal, activity, profile-tab, and pairing updates use WebTransport, which requires the page to use HTTPS or a browser-trusted loopback origin. Use HTTPS for the phone PWA. Clipboard APIs, push notifications, and service-worker caching also require a secure page. At the HTTPS address, use the browser's Add to Home Screen or Install action. After successful caching, Mimux can open a disconnected screen when the server is down or the proxy fails; terminal and file operations still require the computer.

## Your own HTTPS address

For a single computer on a trusted private network, run Caddy on the computer running Mimux. The phone needs a browser with WebTransport. It can pair and open terminals without Tailscale. The [home phone wake relay](#waking-through-the-home-phone) and [workspace discovery](#several-computers-in-one-app) still use Tailscale.

1. Give the computer a stable private address and a DNS name that resolves to it on the phone. Replace `192.0.2.10` and `desk.example.test` below with yours. Use a certificate for that name whose chain the phone trusts.
2. In [Mimux's config.toml](platform-installation.md#platform-ownership), add these keys to the existing `[server]` table or create it. The origin is the HTTPS address with no path. Include the port if it differs from 443.

   ```toml
   [server]
   proxy_origin = "https://desk.example.test"
   proxy_stream_ip = "192.0.2.10"
   ```

3. Add this site to your Caddyfile, using the paths to your certificate chain and private key. If you changed Mimux's HTTP port, change the upstream port too. Reload Caddy.

   ```caddyfile
   https://desk.example.test {
       bind 192.0.2.10
       tls /etc/caddy/fullchain.pem /etc/caddy/key.pem
       reverse_proxy 127.0.0.1:7681
   }
   ```

   [Caddy's reverse proxy](https://caddyserver.com/docs/caddyfile/directives/reverse_proxy#defaults) keeps the original `Host` and `Origin` and supplies the client IP in `X-Forwarded-For`. Keep the HTTP upstream on loopback.
4. Allow the phone to reach Caddy on TCP 443 and Mimux directly on **UDP 7681** (or the configured [stream port](#webtransport-streams)). Keep both private. If the page loads but terminals fail to connect, check UDP to the same hostname. The proxy handles the page and API calls. Mimux handles the encrypted terminal connection with its own short-lived certificate.
5. Restart Mimux to load the settings, then print a pairing link.

   ```sh
   mimux down
   mimux up
   mimux pair --origin https://desk.example.test
   ```

6. Open the link on the phone and follow the pairing instructions. For another code, repeat the last command with the same address. A bare `mimux pair` still selects Tailscale.

If you use the Android wake relay, refresh its [computer list](android.md#the-computer-list) to include the proxy origin. The app also checks those servers for updates.

## Several computers in one app

Install the app from one computer's Tailscale HTTPS address and pair it there. Computers that [share one workspace](#one-workspace-on-several-machines) exchange their Tailscale HTTPS addresses. When the app checks its pairing, it saves those addresses so it can reach the other computers if this one is off. Each computer needs Tailscale access and a reachable [WebTransport UDP port](#webtransport-streams).

Connections marks the current computer and shows which others respond. You can check them again or select **Use this computer** on another computer that responds and recognizes the app. The app switches in place.

### Updating the installed app

The status mark warns when a computer and the app were built from different protobuf definitions, which describe the messages they exchange. Its details show each side's commit time and which side is newer. The app compares release versions first. A build that reports a commit but no version ranks below a versioned build. If the versions match or both are missing, commit times decide. The same commit or commits made in the same second tie.

When the current computer is newer, **Update app** downloads and saves that computer's version under the installed app's own address, then reloads it. This works even if the computer that originally served the app is older or off. An older version from a computer that comes back online cannot replace a newer version the app has saved. If a computer is older than the app, the details name the computer to update.

If either build lacks a recorded commit, as with development builds and builds that predate this notice, the details say the order is unknown. A download without a recorded commit replaces the saved version. If you leave the app open while the computer that served it updates, the app reloads itself once to that computer's new version, unless it already runs a newer one. Only the computer that originally served the app can update the code that starts it offline. Update that computer to a version that supports downloading from another computer to use **Update app** across computers.

Any workspace computer the app uses can supply client code through **Update app**. The code runs under the installed app's address and uses its stored device credential. When you pair the app with a computer or let it join the workspace, you trust that computer to supply code that runs with the stored credential and to accept requests made with it.

### Pairing across computers

Pairing returns a device credential. The app saves it in browser storage and sends it over HTTPS in the `Authorization: Bearer` header. The computer that served the app also sets it as an HttpOnly cookie. If the credential from the header fails there, the app can still authenticate with the cookie.

Paired devices replicate with the workspace. One pairing works on every joined computer, and revocation on any of them ends access on all. When the app calls another computer from its own address, that computer checks that the address belongs to its own site, the registrable domain browsers compare for `SameSite` cookies. In a tailnet, all addresses share the `<tailnet>.ts.net` site. Requests from other tailnets and public internet sites are refused. The computer accepts the credential only from pages at the app's address or from native clients.

Older pairings continue to work with the cookie from the computer that served the app and with credentials from computers added by hand. The app adopts one of those credentials if the original computer accepts it, for example once the two computers share one workspace. Otherwise the app pairs again through that computer's cookie to get a credential.

After pairing again, the app revokes the old pairing unless an open window's terminals may still depend on it. Windows coordinate through Web Locks, a browser feature for sharing locks between windows. In browsers without Web Locks or on older app builds, a window checks its own terminals. If the browser cannot retain the new credential, the app stays on the cookie. Any app pages open during the change reopen under the new pairing.

### Audio, notifications, and preferences

For audio on another computer, the app uses the file preview, which reads the whole file because the audio player cannot send the credential. The computer that served the app handles push notifications. Each notification link names the computer running the session, so it opens the right session regardless of which computer the app is using. Browser preferences belong to the app's address and are shared across computers.

### When a computer is off

The app opens on the last computer it used and immediately shows what the phone last saved for Home and the tab rail. This includes the profile, projects, activity, apps, usage, and tabs. On a first launch with no saved data, placeholders hold the layout until the data arrives. Meanwhile, the app checks every known computer. If the last computer fails or stays silent past a short grace period, the app switches without reloading as soon as another computer answers and recognizes the pairing. A pairing link always pairs with the computer that served the app.

While visible, the app checks the current computer every few seconds, or every half minute while the stream connection is open. If it loses the connection, the heartbeat detects that within seconds and starts a check immediately. If checks fail for longer than the app allows for a server restart, it switches to another computer that answers and recognizes it. It sends new requests and reopens its streams there, keeping the current view on screen while it refreshes the data.

Until a computer answers, the app shows saved data and keeps checking at increasing intervals up to a maximum. After switching computers, the app stays on the one that answers. It returns to the first computer if the replacement stops answering and the first is available again, or if you select it in Connections. This avoids switching back and forth on an unstable connection. See the [gateway policy](../crates/mimux-browser/src/views/connections/gateway_choice.rs) for the timings.

A computer about to sleep or shut down sends a notice before closing the stream connection. If it arrives, the app switches immediately and shows the reason, for example "tower went to sleep at 20:22 (idle), using gus". The app waits before checking that computer again because it may still respond briefly while going down. If the network goes down before the notice arrives, the app follows the usual checks.

A session keeps the identity of the computer that runs it. The phone sets aside the tabs on the computer that went offline until it returns, as described in [Sessions on other hosts](#sessions-on-other-hosts). Other operations continue through the new computer.

Each computer has its own active profile. The app follows the active profile on the current computer and remembers the shared identity of the profile it displays. On a switch, it makes that profile active on the new computer. A settings page for a profile, layout, keybar, menu, or action returns to its list because those pages use IDs assigned separately by each computer.

The round status mark sits after the buttons in the app bar, outside Connections and Computers. On terminal screens, a dot on the Home button in the tab rail indicates a status that needs attention.

- A quiet notice tells you when the app switches computers, for example, "tower is asleep or off, using gus" or "tower went to sleep at 20:22 (idle), using gus".
- A quiet notice also appears when the current computer can no longer reach a host it reached before or saw go to sleep. For example, "tower has been asleep or off since 20:22". The details show when the current computer last reached that host.
- If no computer answers, the mark uses the danger color. If the last connected computer saw every other computer stop answering, the notice points to the computers as the cause and gives their last known states, for example, "tower asleep or off since 20:22 · gus last answered at 21:10" or "gus went to sleep at 21:10 (idle)". Otherwise the mark points to the phone's network or Tailscale.
- A spinner shows that a check or reconnection is in progress.

When the app is showing saved data, the tooltip and accessible label say how old it is. The details show the save time. Tap the mark for details, Retry, and Connections. Retry shows the check in progress and whether a computer answered. You can dismiss notices that need no action until their status changes.

Tapping the mark opens [Computers](#waking-through-the-home-phone) when a host stops answering, the app switches computers, or no computer answers and a home phone is configured. The details appear below the cards. See the [status rules](../crates/mimux-browser/src/views/connections/connection_status.rs) for which hosts appear and which status takes priority.

If the computer that served the app takes more than a second to send it, the installed app starts the last complete version it received from that computer. If no version is cached, it waits for the computer. Update that computer, then open the app while it answers so the new version is cached for when it is off.

### Keeping a Linux computer awake

In **Settings > System**, choose what keeps this computer awake when plugged in and on battery. The settings apply to the computer running the session. Changes apply without restarting Mimux. Desktops without a battery use the plugged-in setting. Mimux also uses that setting if UPower, the Linux power service, cannot report the power source.

| Mode | What keeps the computer awake | Default for |
| --- | --- | --- |
| `agents_and_terminals` | Working agents in Mimux sessions and typing into terminals from the app or another computer | Plugged in |
| `terminals` | Remote typing, including from a phone | Battery |
| `off` | Neither activity | |

Run `mimux settings get` to see both settings. The two `off` commands disable the holds.

```sh
mimux settings get
mimux settings keep-awake off
mimux settings keep-awake-on-battery off
```

Use any mode in the table in place of `off`. With the battery default, a laptop left alone can sleep while an agent works. The agent pauses until the laptop wakes and an in-flight request may fail. Other programs can still prevent sleep. These settings leave screen blanking and locking alone.

Reading an open terminal, connecting over SSH or running an agent outside Mimux does not count. The status mark shows which computers Mimux is keeping awake, why and the earliest their desktops might suspend. Run `mimux status` for this computer.

Remote typing delays automatic sleep on desktops configured to suspend when idle. The timing depends on the desktop.

- **GNOME** starts its idle timer again when the hold ends, after up to a minute without typing or the idle delay if shorter. Local input and waking also reset the timer. If another program blocks a suspend request through logind, the Linux login manager, GNOME may wait until local input or a wake before trying again. This can also happen if GNOME's session manager cannot take the hold for a working agent.
- **hypridle** counts from local activity, so Mimux keeps the hold for the idle delay after the last remote input.
- **Login screen** uses a temporary logind block that a login-screen suspend service can detect for a few minutes after typing stops. Mimux estimates sleep time from GNOME's idle delay. The block applies while the login screen is in front, even over a running desktop, and lets a desktop you log in to suspend normally.

## Sessions on other hosts

A profile's tabs can attach to sessions running on other machines you reach over SSH, such as another computer in your tailnet. Name this machine and list the other machines' SSH host aliases in Mimux's `config.toml`, then restart the server:

```toml
[remote]
name = "tower"
hosts = ["notebook", "build-box"]
upstream = "notebook"
```

`upstream`, which is optional and must name one of `hosts`, is the machine whose branches [box sync](#syncing-git-checkouts) sets this machine’s checkouts to track. `mimux workspace status` shows it.

Each entry is an alias from your SSH configuration. Its `HostName`, `User`, keys, and connection sharing settings apply. If the list contains malformed or duplicate entries, the server ignores it and logs the reason. See the [configuration reader](../crates/mimux-infra/src/remote_hosts.rs).

The server requires `name` at startup. If it is missing, `mimux setup` and `mimux connect` write it as part of [installation](platform-installation.md). Use each host's configured `name` as its SSH alias here, since saved tabs and agent threads identify the machine that runs them by name. If a host reports a different name, the server refuses it, logs a warning, and shows the reason in its thread replication status. The server also warns at startup if `hosts` includes this machine's own name.

`mimux data export` omits `remote.name`, `remote.hosts`, and `remote.upstream`. It exports local tabs as tabs on the receiving machine and skips tabs on other hosts. `mimux data import` keeps the receiving machine's remote settings.

### Starting and using remote sessions

On the phone, sessions that follow a project's naming rules appear under that project, after its local sessions. Each host shows the sessions it runs and the tabs saved on it. For a remote session, the phone puts the host's initial in a small outline in place of the tab icon, before the session name, or before the number on a project's session button. The outline is solid while the host answers and dashed while it is away. The initial leaves room for the session name on a narrow tab. The accessible name includes the host, for example `notebook: work-2`.

When another host is reachable, each project shows a button at the end of its session list. If one host is reachable, the button names it and starts the session immediately. If several are reachable, it opens a menu showing each host and the session it would start. The first session on a host gets the project's main session name. After that, Mimux uses the next free number on that host.

- **Start a project session.** Mimux runs `mimux project sessions <project> <session>` on the host. That host needs Mimux on its non-interactive `PATH`, a running server, and an active project with the same ID and an existing project directory. Its server starts the session there. If these requirements fail, the tab or toast identifies the host as having no checkout of the project.
- **Delete a session.** Mimux runs `mimux terminal delete <session>` on the host, closing that host's tabs for the session, then closes the corresponding tabs here.
- **Start a session outside a project.** The [quake window](gui/quake.md#quake-window), for example, runs `mimux terminal scratch <base>` on the host. That host names the session and starts it in its home directory. A session in a named directory adds `--dir <directory>`. Hosts with an older Mimux that lacks the flag refuse the request.

The server runs `mimux terminal relay` over `ssh` to attach through the remote host's own Mimux server, with either tmux or herdr-core. The phone connects through the current computer. If the host's server restarts, its tabs show their reconnect status and reattach. The host's server handles Alt+w, Ctrl+Q, and the scratch marker. Hiding a tab tells that server to leave the hidden tab out of session sizing, just as on local tabs. A tab stays open after its session ends until you close it. Opening the tab again restarts the session.

While a client has a remote tab open, the server continues to list that host's panes and runs one more `ssh` process per host for `mimux terminal activity watch`. The command streams compressed activity and program title changes for open sessions. If the host's server is down or its Mimux predates the command, activity markers are absent until streaming resumes.

For paths shown in a remote session, Mimux runs `mimux forward <method>` on the host with the request on standard input. The host's Mimux resolves the path and reads or lists it. For project uploads, Mimux runs `mimux project upload <project> - --name=<name> --json` on the host with the file on standard input. The host stores it in the project's current upload destination. These operations require a host version that supports the forwarding command or standard-input uploads, respectively. Push notifications, quick-read files, and quick uploads cover local sessions. The phone cannot upload to a project on another host.

### Remote agents

Claude Code agents appear here when the host's Claude Code hooks report to its own Mimux. While a client follows all agents, as mimux-gui, the desktop pet, and the visible PWA do, the server runs one extra `ssh` process per host for `mimux agents watch`. It stops the process shortly after the last such client leaves. Answering an agent runs `mimux agents answer` on its host. The agents' status is unknown while the host is unreachable.

### Tabs and diagnostics during an outage

In mimux-gui, open **Hosts** from the palette. On the phone, open **SSH hosts** in Connections. Both show host availability, the reason for an outage and expandable diagnostics. On the phone, **Check again** in an SSH host row or its terminal sheet asks the server to refresh its remote hosts and shows the selected host’s status. The button in **Computers** checks the workspace servers instead. In mimux-gui, choose **Retry**. They show when the server last reached a host that is down. The server updates that time for reachable hosts internally. In the GUI, searching for a host's full name also finds it while offline.

A host outage removes that host from ordinary session creation options. Saved and open tabs are still available, and affected terminals show their reconnect status. When a host that previously reported successfully disconnects, it produces one brief reconnect notice. Repeated failures leave the notice on its original timer. See the [connection model](../crates/mimux-models/src/terminal/remote_host.rs).

An unavailable host leaves no permanent Agents warning. Session listing and agent observation report their status separately, so a host with an unavailable agent service can still be used.

While a host is marked unreachable, the server immediately refuses attempts to open a tab, create or delete a session, forward a request, or upload there. It skips SSH, asks for another check soon even if Tailscale reports the host gone, and says what failed, why, and since when. A tab might say "notebook has been asleep or off since 20:22." or "notebook can't be reached over the network. Last reached at 20:22." Messages follow the app's language and the device's 12- or 24-hour clock. The phone gives sleeping and powered-off hosts the dedicated treatment below.

If a relay or other operation cannot reach a host previously marked reachable, the server marks it unreachable and reports the reason. A connection that breaks after SSH login leaves the host's status as it was, since the host may have closed the connection itself.

When the server lists the host as reachable again, mimux-gui reattaches from the tab's host card. The phone reattaches tabs that are reconnecting, that gave up, or that were refused, even if it missed the outage itself.

#### Sleeping or powered-off hosts on the phone

The phone treats a host as away if the server reports it as asleep or off, or if the host announced sleep or shutdown. The app hides its tabs from the tab rail, project chips, drawer, and session steps. It keeps project tabs in the rail for reachable sessions and for projects in the profile even if they have no reachable sessions.

For each away host with open tabs, a dashed outline with its initial and tab count sits beside the project settings button, over the end of the tab rail. The tabs keep their widths underneath. The same marker appears at the end of the chips for a project with sessions on that host. Tap the marker to see how long the host has been away, open or close its tabs, or choose **Check again**. The sheet groups tabs by project and omits the project heading if its sole session has the same name.

A tab opened from the sheet shows the session name, the host's status and when it changed, and a note that the tab reconnects automatically. It offers **Check again**, **Close tab**, and a button to open the project's session on a reachable host or start one on the computer the app uses. If that computer reports it has no checkout, the button disappears.

If the app starts or resumes on an away tab, or if its host goes away or refuses the tab while it has had no recent use, the app switches to the project's open session on a reachable host, the nearest open tab in the rail, or Home, in that order. A tab opened from the sheet stays visible. See the [landing rules](../crates/mimux-browser/src/views/terminal/host_away_landing.rs) for the exact choice and recency window. When the host answers, the hidden tabs return to their places and any displayed tab reattaches in place.

#### Other outages on the phone

If a previously reachable host stops answering for another reason, the app keeps its last listed sessions in their project lists, dimmed and marked unavailable. Opening one shows the refusal in place with **Retry** and **Close**. Both the refusal and the tab marker use the warning color. A tab that gave up reconnecting or a session the host could not open uses the danger color.

### Waking a host

A computer can wake a sleeping or powered-off host with Wake-on-LAN when both are on the host's home network. In the waking computer's `config.toml`, add a `wake` entry under `[remote]` keyed by the host's alias in `hosts`. Use the MAC addresses of the host's network card and the network's default gateway.

```toml
[remote]
name = "laptop"
hosts = ["desktop"]
wake = { desktop = { mac = "00:11:22:33:44:55", home_gateway_mac = "66:77:88:99:aa:bb" } }
```

`wake` may also give this computer's own entry, keyed by its `name`, for [the home phone's computer list](android.md#the-computer-list), which takes its computers from `wake`; `mimux wake` refuses this computer's own name, since this computer is awake to run it.

Set `mac` to the address of the host's network card that listens for the wake packet, usually its wired card. Set `home_gateway_mac` to the router's MAC address, which distinguishes the home network from others that use the same IP addresses. Run `ip neigh` on a computer at home to see it. The host needs its Ethernet cable plugged in and its card configured to wake on a magic packet. Waking from power-off also requires firmware support configured to allow waking over the network.

If `wake` is malformed, the server ignores it and keeps `hosts`. See the [configuration reader](../crates/mimux-infra/src/remote_hosts.rs).

#### Wake from the command line

Run `mimux wake desktop` to have the local server send three copies of the wake packet to the broadcast address of the network whose default gateway is the home router. The packets stay on the chosen interface even if another card shares the network. The command prints that interface when it sends the packets. Use `--wait` to confirm that the host's Mimux answers. It follows the server's host listings and requests a check every few seconds for up to three minutes.

The command reports why it cannot send a packet if the host has no wake target, none of this computer's default gateways matches the home router, or this computer cannot identify its network. The last case can happen before it has resolved its gateway's MAC address or on a platform other than Linux.

Paired devices make the same request using `WakeRemoteHost`. The server reports whether it can wake each host alongside the host's sessions and each workspace computer it advertises to the app. It reads the network again as the computer moves. See the [wake decision](../crates/mimux-models/src/terminal/remote_host/wake.rs) for which interface it uses.

#### Wake from the app or mimux-gui

On the phone, choose **Wake** on an unresponsive host's terminal tab or sheet, or on its card in **Computers**. An awake host whose Mimux alone is unresponsive has no Wake button. Opening a host's tab, including when the app reopens on it, leaves the host asleep until you choose **Wake**.

The app asks the computer it uses to send the packet. It shows an estimate such as "Waking tower… usually about 30 s", and asks that computer to check the hosts every few seconds. Once the host answers in the listing, its tabs reattach. After three minutes with no answer, the app says to check the host's network cable and Wake-on-LAN settings. The [wake progress rules](../crates/mimux-models/src/terminal/remote_host/wake_progress.rs) define when Wake appears, the timing, and what counts as a response. `mimux wake --wait` uses the same rules.

If the current computer cannot send the packet, the app shows the reason in place of Wake, for example "gus isn't on tower's home network, so it can't wake it." If another reachable computer can wake the host, the app names it. You can switch to that computer in Connections.

The mimux-gui session and quake windows offer Wake on the Hosts page, on the card for a tab whose host is unresponsive, and on palette rows for creating a session on that host. See [the palette](gui/palette.md#session-palette) and [tabs](gui/tabs.md).

When the local computer is away from the host's home network, mimux-gui names another reachable host that can send the packet, if there is one. For example, "This computer isn't on tower's home network, but nas is, so nas can wake it." Hosts that share the workspace with this computer advertise which hosts they can wake through their [`host_wake` presence list](../crates/mimux-wire/src/host_wake.rs).

### Waking through the home phone

While no computer answers, the app can wake one through the [wake relay](android.md#wake-relay) of [the home phone](android.md). Give the relay's address in each computer's `config.toml`, as one `wake_relay` line inside `[remote]`:

```toml
[remote]
name = "laptop"
wake_relay = "http://home-phone:7979/"
```

Open Computers from the status mark, **Connections → Computers**, or the **Computers** shortcut in the embedded Boxes app. The screen combines the home phone's computer list with the current workspace computer's list. Computers with the same name share a card. A computer appears awake if either source reaches it, including while the home phone is still checking it.

Choose **Wake** on a computer's card. The app uses the current workspace computer if it can send the packet, and falls back to the home phone if it cannot. The screen says when the home phone is off its home Wi-Fi and cannot reach the computers with a wake packet.

The card shows whether the computer is awake, asleep or off, waking, or failed to wake. During a wake it shows the usual duration and elapsed time. When the attempt ends, it shows how long waking took or tells you to check the cable if the computer never answered.

On the lock screen, **Wake a computer** opens the phone's list without a passcode or workspace details.

When a paired app checks its pairing, the workspace computer supplies the relay address and, once available, its listener and certificate fingerprints. The app remembers the information from the computer it uses, so it can connect directly to the phone over WebTransport while Computers is open, even when no workspace computer answers. It verifies the relay certificate against the saved fingerprints.

If the home phone stops answering, the screen drops its readings and continues to show live answers from the workspace. If the phone ends the session, the app reopens it after a delay. If the phone's last reported address stops answering, the app tries the configured relay name. The screen links to the relay's own page in a new tab if the browser lacks WebTransport, no saved fingerprint is currently valid, the phone is unresponsive, or it runs a different version.

Without `wake_relay`, the app offers no home phone. If the current computer has no relay configured, the app forgets any relay it saved. The server ignores invalid relay addresses and keeps `hosts`. The address must be an `http` or `https` URL with a host and no credentials or fragment. See the [configuration reader](../crates/mimux-infra/src/remote_hosts.rs).

### How the server checks hosts

[The server](../crates/mimux-server/src/remote_hosts.rs) lists sessions by running `mimux terminal panes --json` over SSH without prompting for credentials. It checks often while a client follows the host's sessions, as mimux-gui and the visible PWA do, or watches a tab's activity there. Otherwise it checks less often to track when each host last answered. It also checks on explicit refresh. Both session and activity tracking use the same pane listing.

The server keeps a dedicated SSH connection open and requests each listing from the same running command. A host with an older Mimux that predates [repeated listings](../crates/mimux-wire/src/terminal/pane_listing.rs) needs a separate connection per listing.

The host monitor retries unavailable hosts at increasing intervals up to a maximum. These events request an immediate check and reset the retry interval.

- A tab on the host opens, or another operation there succeeds, such as starting a session or reading a file.
- Tailscale reports the host back.
- The host responds to this machine's workspace replication again or announces it woke.
- This machine resumes from sleep. For the next half minute, an unresponsive host is checked every few seconds to allow time for the local network to come up.

Signals that repeatedly lead to failed checks, such as a stale Tailscale report, trigger checks less often, down to the longest retry interval. A host's own wake announcement still triggers an immediate check.

The GUI and visible PWA follow the monitor's snapshots, so session lists and creation options return automatically when a host answers, and its tabs reattach. Workspace replication and agent observation resume immediately. During an outage, both retry on their own schedules. Requests to list hosts again leave agent observation on its retry schedule. The server logs the reason and start time when a host goes away and the duration when it returns, once per change.

#### Diagnosing an unresponsive host

The server reports whether the host is asleep or off, awake with Mimux unresponsive, or unreachable over the network. The awake diagnosis requires SSH login to have succeeded. If the evidence is inconclusive, for example because SSH was refused or its key rejected, the server reports that the host is unresponsive and includes the SSH error in diagnostics. The [classification rules](../crates/mimux-models/src/terminal/remote_host/unavailability.rs) specify which signals support each diagnosis.

The server checks SSH and Mimux failures, reads `tailscale status --json`, and matches the host to a Tailscale machine by the destination name in its SSH configuration. It also probes the last private address that Tailscale reached directly on the local network. That address survives server restarts and stays available while Tailscale uses a relay or IPv6. It is replaced when Tailscale connects directly at another private address and discarded when Tailscale connects directly over the internet. The probe is skipped when the host's [wake configuration](#waking-a-host) shows that this computer is away from the host's home network.

Tailscale can show a machine online for hours after it goes to sleep. If SSH to a machine listed online times out, has no route, loses the connection, or takes too long, the server sends a `tailscale ping`. A reply points to a network problem. If there is no reply, the server reads Tailscale status again.

The server treats the machine as gone only after two consecutive pings without a reply and two status reads showing this computer online with no warning that could affect its own Tailscale connection. This includes warnings about the local network, coordination or relay servers, and warnings the server does not recognize. Otherwise the ping leaves the reported diagnosis unchanged.

A response at the host's address, including an SSH refusal, resets the count. A reply on the local network or this computer resuming from sleep also resets it. If `tailscale ping` itself stops working, the server logs one warning and the failed pings do not count.

If the host failed its last check and Tailscale indicates it is gone, the server can date the outage from Tailscale when that time is later than the host's last response, for example after a server restart during the outage. For a machine listed offline, it uses when Tailscale last saw it. For a machine still listed online, it uses this computer's last handshake with it. If there is no such handshake, it reports the host asleep or off without a time.

In this state the server delays another SSH attempt until you retry, open one of the host's tabs, or create a session there. An attempt also follows any of the signs of life above, a response on the local network, or, if the pause began after unanswered pings, a later ping that no longer counts as unanswered. The server retries anyway once it has skipped SSH for the maximum retry interval. See the [Tailscale poller](../crates/mimux-server/src/remote_hosts/tailnet.rs) for how often it reads status, pings, and probes the local network.

#### Sleep, shutdown, and wake announcements

Hosts that replicate the workspace send power announcements on the replication stream their peers already follow. The announcing server uses logind's `sleep:shutdown` delay inhibitor, which briefly holds sleep or shutdown so the server can notify peers and clients. It releases the hold after each peer acknowledges the notice or its stream ends, subject to a deadline well within logind's limit. A hung or sleeping peer with an open stream can hold it until that deadline.

From the sleep announcement until the machine wakes, the server closes each new connection with the notice. If it remains awake for [long enough](../crates/mimux-server/src/power_announcement.rs), for example when a driver hangs during suspend, it logs `this machine's sleep appears stuck`, announces a wake, and resumes serving clients. Time spent asleep does not count toward that limit. A shutdown notice lasts until the server stops.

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

## Syncing Git checkouts

Listing a host for terminal access leaves box sync off on a new installation. To opt in for one project, open the [Branches panel](gui/branches.md), select its **Sync off** button, review the Git changes and choose **On**. **Off** excludes the project even when the server default is on. **Server default** removes the override. These choices are local to the computer running the server. When upgrading, existing Git projects keep sync enabled as a local override.

To sync new projects by default on this computer, set the following in Mimux's `config.toml` and restart the server.

```toml
[git]
box_sync = true
```

Mimux checks active projects against the same absolute paths on the SSH hosts in `[remote] hosts`. Each computer pulls changes into its own checkout, so enable sync on both computers for changes to travel both ways. Use hosts and checkouts you trust. The server logs planned configuration changes before writing them.

- Mimux adds or corrects a Git remote named after each host that has a copy, clears any separate push URL for it and fetches updates. It sets `receive.denyCurrentBranch=updateInstead`, which lets a push update a clean checked-out branch.
- If `remote.upstream` has the project, the local branch tracks its branch of the same name.
- When a clean branch is behind, Mimux copies missing Git LFS objects and runs `git merge --ff-only`. This can run the repository's `post-merge` hook. Dirty or diverged checkouts stay in place. Turning sync off stops future sync rounds for that project and leaves existing Git settings in place.

Separately, Mimux fetches `origin` for active Git projects about every 30 minutes to keep branch counts current. Set `periodic_fetch = false` under `[git]` and restart the server to stop those scheduled fetches. Opening Branches still requests a refresh. [Build delivery](cli-api.md#delivering-builds-to-the-other-boxes) runs when invoked and has its own project setting.

## One workspace on several machines

Machines that list each other under `[remote] hosts` can share one workspace: profiles and their projects, projects and their saved tabs, terminal layouts, keybars, actions, controls, command menus, the settings that are not specific to a machine, and paired devices. Each machine keeps its own autostart and terminal shell setting, push subscriptions, active profile, and pairing codes.

Join two machines once from the one whose workspace is up to date, after checking what joining would do, and add another machine the same way from one already joined:

```sh
mimux workspace join gus --dry-run
mimux workspace join gus
```

Joining copies this machine's profiles, projects, saved tabs, layouts, keybars, actions, control arrangements, command menus, and shared settings to the other machine. It deletes records this machine lacks. Paired devices are merged in both directions, so a phone paired with either machine works on both. Records with the same name, such as a profile named `work` on each machine, become one. Mimux updates the other machine's copy in place. Windows and pages there can still find the same record.

The dry run groups changes by record type. It lists what the other machine would delete or replace, including any saved tabs and profile projects it would lose, and which paired devices both machines would keep. Both machines try their side of the join and discard the changes, so the dry run can also report each write either machine would refuse and why. If either refuses a write, the join stops before changing either machine. Change or remove the records before trying again.

If the checks pass, Mimux backs up each database to a `backups` folder beside it that only you can read. It adds the other machine's devices here, then applies this workspace to the other machine. If the other machine still refuses a write at that point, it keeps its workspace, the machines stay unjoined, and the join reports the refused writes.

Once joined, edits reach machines that are online within seconds and offline machines when they return. If two machines edit the same thing while apart, the later change wins. For example, opening tabs for the same project on two machines at once leaves one machine's tabs. Revoking a device from any joined machine ends its sessions on each. The phone app uses whichever computer answers, as described in [Several computers in one app](#several-computers-in-one-app).

### Undoing a join

Follow these steps on **both machines** before starting Mimux on either. If you restore just one machine, the restored machine still lists its peer as joined and their workspaces drift apart.

1. Stop Mimux and anything else holding `mimux.db`. Run `fuser mimux.db` to see which processes have it open.
2. Delete `mimux.db-wal` and `mimux.db-shm` beside the database so SQLite cannot replay the old write-ahead log onto the restored file.
3. Copy the backup from `backups` over `mimux.db` on each machine.

### Checking replication and leaving a workspace

`mimux workspace status` shows how this machine replicates with each joined machine and lists changes waiting to apply. A project might conflict with another project's name. A change from a machine whose clock runs minutes ahead can apply once this clock catches up. A change from a newer Mimux can apply once this machine updates. Other changes can still apply while one is waiting.

`mimux workspace leave gus` stops replication on this machine and keeps its current workspace. `mimux data import` refuses to run on a joined machine unless you pass `--force`, because importing a snapshot replaces the workspace across the joined machines. Mimux matches imported profiles, layouts, keybars, menus, controls, and actions against the records on the machine running the import. It replaces the matching records on every joined machine. Paired devices stay as they are.

## WebTransport streams

One WebTransport connection carries independent reliable streams for terminals, terminal activity, profile tabs, and pairing updates. Ordinary RPCs still use HTTP. There is no WebSocket fallback.

By default, WebTransport listens on UDP at the main HTTP port, normally 7681. It binds loopback, `server.proxy_stream_ip` if configured, and the Tailscale addresses reported by `mimux tailscale status` while Tailscale Serve maps Mimux. Disabling access closes the connections for that route. See [Private access](tailscale-access.md#how-the-server-follows-the-mapping) for when the server reads the Serve mapping and how it retains the existing listener if the mapping conflicts. See the [listeners](../crates/mimux-server/src/webtransport/listeners.rs) for which addresses each route binds.

`mimux-server --webtransport-interface <ip>` binds the specified address instead. For example, use `::` for every interface behind another proxy. Use `--webtransport-port <port>` to change the UDP port. The browser gets the stream address from authenticated `OpenStreamConnection` and connects directly to that hostname and UDP port. Tailscale Serve handles the HTTPS page and RPCs. The UDP connection goes directly to Mimux.

All streams share one connection. If the connection fails to open, they share one retry delay that increases up to a maximum. Returning to the app, regaining the network, displaying a terminal, or choosing its **Retry** shortens the delay. A page without WebTransport skips the connection request. Each stream also has its own reconnect delay that resets after the stream stays open. See the [retry policy](../crates/mimux-browser/src/shared/streaming/reconnect_backoff.rs) for exact timings.

While the app is visible, it asks the computer every few seconds to echo a heartbeat on that connection, and replaces the connection once an echo is overdue, so a computer that vanishes stops looking connected within seconds; returning to the app asks at once.

When its computer is about to go to sleep or shut down, the server opens a stream of its own on each connection, sends a notice saying so, waits briefly for the browser to receive it, and closes the connection. Chromium reports a lost connection without the server's reason. The app reads each stream the server opens so it can display the reason from the notice.

The server generates short-lived certificates and rotates them daily. The authenticated bootstrap supplies certificate hashes and a single-use ticket bound to the paired browser's origin. No certificate files or browser trust installation are needed. Revoking a device closes its streams.

To test an installed iPhone PWA:

1. Run `just ship` to build, verify, and restart the installed server.
2. Keep Tailscale connected on the computer and phone. On Linux, Tailscale's own firewall rules accept traffic on `tailscale0` before UFW sees it; when they do not, as with `tailscale up --netfilter-mode=off` or `nodivert`, or another firewall filters `tailscale0` first, permit the stream UDP port there; with UFW and the default port, use `sudo ufw allow in on tailscale0 to any port 7681 proto udp`.
3. Fully close and reopen the existing HTTPS PWA. The new service-worker cache version updates the client; reinstalling and pairing again are unnecessary.
4. Open several terminals, type, run a screen-redrawing program, switch tabs, and check that activity markers and shared profile tabs update.
5. Switch apps and return, lock and unlock the phone, then briefly disconnect and reconnect Tailscale. Confirm output resumes and input is neither lost nor duplicated.
6. Open Pair a device and pair another browser to check that completion appears immediately. Revoke that test device and confirm its streams stop.

The server logs `WebTransport UDP listener ready` for each address it binds and `WebTransport UDP listener closed` for each address it stops listening on while it runs. `ss -lunp` should show the configured UDP port at those addresses. If the page loads but every stream fails, check the direct UDP route first.

Anyone who can reach that port can cause a refused session, a failed handshake, or a connection over the limit. The server logs [a few such refusals per minute](../crates/mimux-server/src/connections/refusal_log.rs), with each line reporting how many it skipped since the previous one. Desktop browser automation uses Chromium because Linux Playwright WebKit lacks WebTransport. The installed iOS app has its own check.

An iPhone needs Tailscale 1.106.3 or later. On older builds, packets sent to a sleeping or powered-off computer, including the app's status checks, can exhaust Tailscale's packet buffers on iOS. Every tailnet connection on the phone then stops for minutes or until you turn Tailscale off and on. See [tailscale/tailscale#21773](https://github.com/tailscale/tailscale/issues/21773).

During the outage, the app cannot reach even an awake computer. That computer's `tailscaled` journal logs `magicsock: new contact: peer=[…] … via=derp` for the phone every few seconds. On a computer, `tailscale debug netmap` shows a fixed phone's `Cap` as 152 or higher.
