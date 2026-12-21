# Mimux security model

**Pair a device only if you trust it with a shell on your computer.** Anyone who can use the unlocked app can browse your home folder, read files, use existing terminals and start new shells. Commands run with your account's permissions, even outside the projects you added to Mimux.

## Which computers can the device reach?

For **hosts listed under `[remote] hosts`**, Mimux can forward [file and terminal requests over SSH](several-computers.md#open-terminals-on-other-computers) using the server computer's SSH access. The phone needs no SSH key of its own. This works even if the computers have separate workspaces.

Computers in a **[joined workspace](several-computers.md#share-one-workspace)** share paired devices. Joining merges the device lists in both directions. Once the pairing reaches a computer, the phone can use the same credential to connect to it directly.

## How do I control access?

Keep [pairing codes](connections.md#pair-your-phone), links and QR codes private. The code works once. The resulting device credential stays in the browser or installed app. On a shared phone, set a [device passcode](connections.md#devices-with-a-passcode) so the app requires an unlock before it opens the workspace.

If you lose a phone, revoke its pairing in **Connections** or use the [device commands](connections.md#remove-a-device). Check for separate pairings for the browser and the installed app. Each joined computer ends the device's sessions when it receives the revocation. A computer that was offline needs to sync before it can enforce the change.

## What listens on the network?

Mimux's HTTP server listens on loopback, an address reachable only from the computer itself. Local web clients still need credentials for workspace access. To connect a phone, use [Tailscale Serve](tailscale-access.md) or [your own HTTPS proxy](connections.md#your-own-https-address) on a private network. The proxy handles the page and API requests.

Plain HTTP pairing over the local network is disabled. Mimux rejects old LAN HTTP credentials even if a joined computer copies them back. They cannot open terminal streams. [Pair again over HTTPS](connections.md#pair-your-phone) and update all joined computers.

[WebTransport](agents/connections.md#terminal-connection) carries terminal streams directly to Mimux over UDP. By default it listens on loopback. It also listens on the computer's Tailscale addresses while Serve points to Mimux and on `server.proxy_stream_ip` if configured. The `--webtransport-interface` option overrides that selection.

Keep both HTTPS and UDP access limited to trusted devices. Anyone who can reach the UDP port can start a connection. To open a terminal stream, the app first has to authenticate with Mimux and obtain a ticket.

## Who can wake a computer?

The [Android wake relay](android.md#wake-relay) has **no login**. Anyone who can reach it can see the computer list and request wakes without pairing or entering a Mimux passcode. Revoking a pairing leaves that network access in place.

Use your tailnet's access rules to restrict who can reach the relay over Tailscale. The [relay](../crates/mimux-android/src/relay/mod.rs) picks the first phone address in [Tailscale's shared IPv4 range](https://tailscale.com/docs/concepts/tailscale-ip-addresses). If another network uses that range, the relay can listen there, outside your tailnet's access rules.

The relay checks the destination (`Host`) and the page making the request (`Origin`). It accepts HTTP wake requests from its own page and WebTransport sessions from the HTTPS addresses in `page_origins`. These checks limit what other web pages can do. They do not identify the caller. Both routes share a [limit of six wake requests per minute](../crates/mimux-android/src/relay/wake_limit.rs) across all computers.

## Which services receive data?

- For configured usage accounts, Mimux asks Claude Code or Codex for usage. Each program uses its own saved login to contact Anthropic or OpenAI. Mimux does not read the login credentials for these checks.
- The phone card uses your PushWard key to send agent status counts to PushWard.
- If you subscribe to notifications, Mimux sends encrypted notifications through your browser's push service. Notification text can appear on the phone's lock screen.

See [outbound traffic](outbound-traffic.md) for what each feature sends and how to control it. If you find a vulnerability, [report it privately](../SECURITY.md#report-a-vulnerability).
