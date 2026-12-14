# Private Mimux access with Tailscale

Mimux keeps its primary HTTP listener on loopback. Tailscale Serve can publish that listener as a private HTTPS address for devices in the same tailnet. Optional [LAN access](connections.md) uses a separate listener. Both require pairing for access to your workspace. The [Android app's update information and signed downloads](android.md#updating-over-tailscale) are available without pairing on both listeners.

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

Disable removes only the root `/` handler when it targets Mimux. It preserves other paths, ports, and named Tailscale Services. Enable refuses foreign root handlers, TCP forwarding on port 443, Funnel on port 443, and mixed configurations; disable refuses a foreign root handler, one of Mimux's that Funnel publishes, and one of Mimux's that Serve keeps under a name other than this machine's current Tailscale name, such as after a rename, where `tailscale serve` cannot remove just that handler and `tailscale serve reset` removes it along with the rest of this machine's Serve and Funnel configuration; there is no force option. Disable reads the Serve configuration before the node's state, so while no handler targets Mimux it reports access disabled even when Tailscale is stopped or logged out.

## Port and machine-readable status

The local Mimux port resolves in this order:

1. `--port`
2. `MIMUX_PORT`
3. `server.port` in the Mimux TOML configuration
4. `7681`

The product CLI does not load dotenv files. Run `mimux setup` after changing the port so the registered service and Tailscale commands use the same value.

Both status commands and the Tailscale actions support versioned JSON:

```sh
mimux status --json
mimux tailscale status --json
mimux tailscale enable --json
mimux tailscale disable --json
```

Each JSON object has `"schema_version": 1` and a typed `state`. Expected inactive or conflict states still emit JSON to stdout.
With `--json`, enable and disable print the same report as `mimux tailscale status --json` for the state they leave behind: `enabled` or `disabled` with exit 0, or `conflict` or `unavailable` with exit 4 or 5.
Other action failures keep their diagnostic on stderr.

An unavailable Tailscale report includes a stable `code` and a human-readable `reason`.
The codes are `not_installed`, `not_connected`, `node_missing`, `dns_unavailable`,
`https_unavailable`, `version_unsupported`, `command_failed`, and `command_timed_out`.
Consumers classify the code; the reason is diagnostic text whose wording may change.
The server preserves that category as a Protobuf enum, and the browser decodes it
before selecting a setup instruction. An older CLI report without a code, an
unknown code, or an unsupported report version produces `cli_incompatible`, whose
setup instruction sends the user to [`mimux doctor`](platform-installation.md#checking-the-setup).
Build and install the matching client and server together when changing this contract.

The server runs status, enable, and disable with `--json` and checks each report
against its documented exit code. A successful enable or disable RPC returns the
access the CLI reported. A failed one carries a typed error detail: a conflict
report becomes `TAILSCALE_CONFLICT`, and every other failure becomes
`TAILSCALE_UNAVAILABLE` with its unavailable code. An exit without a report is a
CLI failure; the server keeps its stderr for logs and never classifies it. The
browser localizes the typed detail and then refreshes the status, because a
failed change can still apply partially.

An `enabled` report also lists `addresses`, the node's own Tailscale addresses from
`tailscale status`, which the server's [stream listener](connections.md#webtransport-streams)
binds.

Each `mimux tailscale` invocation spends at most 10 seconds on all of its
`tailscale` calls and reports `command_timed_out` when that budget runs out. The
server stops the CLI two seconds later and reports the same category with
`UNAVAILABLE`, before the browser's own request deadline.

| Exit code | Meaning |
| -- | -- |
| 0 | Healthy, enabled, or successful action |
| 1 | Unexpected failure |
| 2 | Invalid invocation or port configuration |
| 3 | Server stopped or Tailscale mapping disabled |
| 4 | Unhealthy server or conflicting Serve configuration |
| 5 | Required executable, Tailscale state, capability, or permission unavailable |
| 6 | Named project, profile, or terminal layout not found |
| 7 | A `mimux doctor` check failed |

`mimux status` reads process and TCP listener state locally. Healthy means one `mimux-server` process owns every loopback listener on the configured port. Linux uses `/proc`; macOS and Windows use the platform socket tables through `listeners`. The command does not execute `mimux-server` or call an HTTP or WebTransport endpoint.

## How the server follows the mapping

The server notes each report it reads in every place that follows the mapping: the
Tailscale name its loopback listener answers, the origin it announces to the boxes it
replicates with, and the addresses of its stream listener. Besides the reads that
Connections, pairing, enable, and disable make,
[the follower](../crates/mimux-server/src/tailscale_serve.rs) reads the mapping:

- at startup and periodically after, when the server is not hermetic and no
  `--webtransport-interface` fixes its stream address;
- periodically while the server has joined peers, starting when it gains the first;
- soon after a client reaches the server by name while its Tailscale addresses are
  not bound, so a mapping made outside Mimux takes effect once a client asks.

A read that replication or a client asks for waits out a short spacing after the
read before it. A request that names a host the loopback listener does not know also
has [the loopback host check](../crates/mimux-server/src/connections/loopback_hosts.rs)
read the mapping, which updates only the Tailscale name. A conflicting or unavailable
report changes none of these places: a
conflicting Serve configuration leaves the stream listener as it was, and
`mimux-server --webtransport-interface <ip>` binds a fixed address instead.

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
