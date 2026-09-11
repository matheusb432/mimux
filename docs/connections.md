# Connect a phone to Mimux

After installing Mimux, run:

```sh
mimux connect
```

This prepares and starts the current-user service when necessary. When network access is enabled, it prints a working six-digit pairing code, its phone link, and a QR code, then opens Connections with that same code. Repeating it on a healthy installation preserves the server and terminals. Use `--no-open` to print the computer management link instead of opening a browser. Terminal output uses color when attached to a terminal; redirected output and `NO_COLOR` stay plain.

In Connections, enable network access if needed and choose Pair a device. One address selector groups the available connections. Tailscale HTTPS is preferred when configured; otherwise Mimux uses the LAN IP. Connect the phone and computer to the same router for LAN access.

On a phone, add Mimux to the Home Screen before pairing, then open the new icon and enter the code. The mobile browser presents installation instructions first, with an option to continue in the browser. Browser and installed-app sessions pair separately. [Apple documents the Share, Add to Home Screen, and Open as Web App controls](https://support.apple.com/guide/iphone/iphea86e5236/ios). Scanning the QR fills the browser code; the installed app can use the same code while it remains unused. The phone needs no Mimux binary or Tailscale account for LAN access.

## Addresses and trust

LAN is opt-in, unencrypted HTTP on private IPv4 networks. Paired browsers can use the computer user's terminals and files. Use a network you trust. The application requires a credential even when a caller reaches it through loopback or a Tailscale proxy.

Mimux saves a separate LAN port and reports the computer's LAN IP addresses. On Linux, address selection uses the default-route interface so container bridges and secondary VPN interfaces do not become phone addresses. Automatic local hostname discovery is deferred to MUX-0224.

Enabling or disabling LAN preserves the loopback listener, Tailscale target, and named shell manager. Disabling LAN closes its clients but retains named shells. Restarting the server process still ends direct shells.

Pairing codes expire after 15 minutes and work once. Their hashes, origin, and expiry are committed to SQLite before the CLI or browser receives them. Generating a new code replaces the pending code for that address. The server allows five pairing attempts per minute across clients. The browser removes the code from a QR URL before exchanging it. Device credentials remain long random values stored in HttpOnly cookies; the server stores their hashes. Pairing persists across server restarts until revoked or browser storage is lost or cleared. Browser cookie retention limits still apply.

The authenticated `WatchPairing` server stream sends the current pending, paired, expired, or unavailable state. Pairing commits the device and completion record in one transaction before notifying watchers. The issuing view displays the device name and refreshes the device list on completion. Completion records survive restarts until expired grants are cleaned up; stream state itself is not persisted. Watchers are limited to eight concurrent streams and 15 minutes, and disconnecting releases the subscription.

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

Connection JSON output uses `schema_version: 1`. LAN status distinguishes the running listener (`enabled`) from the saved restart preference (`configured_enabled`) and includes LAN IP addresses and any activation error. Control commands require the matching installed server binary and its current-user state directory. They never infer authority from a local TCP connection.

## Tailscale and installation

[Tailscale HTTPS](tailscale-access.md) remains optional and user-provided. Connections detects an already usable installation and can configure its Mimux Serve mapping. It does not install Tailscale, sign in, manage accounts, or overwrite unrelated mappings.

```sh
mimux tailscale status
mimux tailscale enable
mimux pair --via tailscale
```

Pair separately at the HTTPS origin. LAN and Tailscale have separate browser storage and home-screen installations.

LAN HTTP supports browser access and, where the phone browser offers it, Home Screen web apps. Secure-context clipboard APIs, push notifications, and service-worker caching require HTTPS or a browser-trusted local development origin. At the Tailscale HTTPS address, use the browser's Add to Home Screen or Install action. After successful caching, Mimux can open a disconnected screen when the server is down or the proxy fails; terminal and file operations still require the computer.

MUX-0218 is verified through isolated CLI, server, and browser automation. Independent-computer and physical-phone verification is tracked in MUX-0221; it has not been established by the development machine's Tailscale setup. An independent phone client managing several computers is MUX-0220.
