# Private Mimux access with Tailscale

Mimux keeps its primary HTTP listener on loopback. Tailscale Serve can publish that listener as a private HTTPS address for devices in the same tailnet. Optional [LAN access](connections.md) uses a separate listener. Both routes require browser pairing.

Mimux does not install, authenticate, or administer Tailscale. It never enables Tailscale Funnel. The `mimux` CLI manages only the node-level HTTPS root handler that targets the configured Mimux port.

## Prerequisites

1. [Install Tailscale](https://tailscale.com/download) 1.52 or newer on the Mimux host and each viewing device.
2. Authenticate the devices into the same tailnet. On the host, the standard interactive command is:

   ```sh
   tailscale up
   ```

3. Enable [MagicDNS](https://tailscale.com/docs/features/magicdns) and [HTTPS certificates](https://tailscale.com/docs/how-to/set-up-https-certificates) for the tailnet.
4. Ensure the host user can change Tailscale Serve configuration. Tailscale operator access and tailnet policy remain the user's responsibility.
5. Install Mimux and run `mimux connect` to prepare the local service and open Connections.

The viewing device does not need the Mimux CLI. It needs only Tailscale and a browser.

## Supported flow

Enable private access explicitly:

```sh
mimux tailscale enable
```

This command configures HTTPS port 443 and path `/` to proxy to `http://127.0.0.1:7681`. It prints the stable node MagicDNS URL, such as `https://host.example-tailnet.ts.net`.

Enabling access does not start Mimux and does not require `mimux-server` to be running. Check the mapping and local server independently:

```sh
mimux tailscale status
mimux status
```

The root Serve mapping carries the embedded browser client and ordinary RPCs. Terminals, activity, profile tabs, and pairing updates use a shared WebTransport connection directly to the computer over UDP, normally port 7681. Permit that port on `tailscale0`; Tailscale Serve does not proxy it. The application supplies its certificate hashes and one-use connection ticket automatically. Run `mimux pair --via tailscale` or choose Pair through Tailscale in Connections and enter the pairing code in the phone PWA. LAN and HTTPS origins pair separately. See [the WebTransport phone test steps](connections.md#webtransport-streams).

Disable only the Mimux mapping explicitly:

```sh
mimux tailscale disable
```

Disable removes only the root `/` handler when it targets Mimux. It preserves other paths, ports, and named Tailscale Services. Mimux refuses foreign root handlers, TCP forwarding on port 443, Funnel on port 443, and mixed configurations; there is no force option.

## Port and machine-readable status

The local Mimux port resolves in this order:

1. `--port`
2. `MIMUX_PORT`
3. `server.port` in the Mimux TOML configuration
4. `7681`

The product CLI does not load dotenv files. Run `mimux setup` after changing the port so the registered service and Tailscale commands use the same value.

Both status commands support versioned JSON:

```sh
mimux status --json
mimux tailscale status --json
```

Each JSON object has `"schema_version": 1` and a typed `state`. Expected inactive or conflict states still emit JSON to stdout.

| Exit code | Meaning |
| -- | -- |
| 0 | Healthy, enabled, or successful action |
| 1 | Unexpected failure |
| 2 | Invalid invocation or port configuration |
| 3 | Server stopped or Tailscale mapping disabled |
| 4 | Unhealthy server or conflicting Serve configuration |
| 5 | Required executable, Tailscale state, capability, or permission unavailable |

`mimux status` reads process and TCP listener state locally. Healthy means one `mimux-server` process owns every loopback listener on the configured port. Linux uses `/proc`; macOS and Windows use the platform socket tables through `listeners`. The command does not execute `mimux-server` or call an HTTP or WebTransport endpoint.

## Equivalent manual Serve commands

For the default Mimux port, the supported CLI flow is equivalent to:

```sh
tailscale serve status --json
tailscale serve --bg --https=443 --set-path=/ http://127.0.0.1:7681
tailscale serve --https=443 --set-path=/ off
```

The explicit `--set-path=/` on disable is the ownership boundary. Do not use `tailscale serve reset`; it removes unrelated node-level Serve configuration.

Inspect Tailscale state directly when a prerequisite fails:

```sh
tailscale version
tailscale status
tailscale serve status
```

Mimux does not change Tailscale installation, login, auth keys, tailnet ACLs, grants, DNS settings, certificates, or operator permissions. LAN access is separately opt-in through Connections or `mimux lan enable`. Tailscale management never enables LAN or a public endpoint.
