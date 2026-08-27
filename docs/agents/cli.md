# CLI work

Read [Project architecture](architecture.md) before changing crate boundaries and [Verification](verification.md) before finishing. The public command and security contract lives in [Private Mimux access with Tailscale](../tailscale-access.md).

## Ownership

`crates/mimux-cli` owns the behavior exposed by the installed `mimux` binary. It is an independent process root with no dependency on other workspace crates; `crates/mimux` supplies the distribution wrapper.

The installed command owns setup, local lifecycle, health, and optional private access:

```text
mimux setup
mimux up
mimux down
mimux status
mimux autostart enable
mimux autostart disable
mimux tailscale enable
mimux tailscale status
mimux tailscale disable
```

`mimux setup` validates the sibling `mimux-server` and `mimux-migrator` versions, validates `tmux`, runs the migrator while the service is stopped, writes the user TOML configuration, and registers the native user service with autostart disabled. Cargo owns binary installation and replacement; do not add a downloader, copied runtime directory, self-updater, backup manager, or custom rollback state machine.

Tailscale access and server lifecycle are independent: setup and startup must not inspect or mutate Tailscale, and enabling a Serve mapping must not require, inspect, or start `mimux-server`.

## External boundaries

The CLI gathers local state without calling a Mimux application endpoint:

- `mimux status` reads Linux process and TCP listener state, then requires one `mimux-server` process to own every listener on the configured port.
- Tailscale commands invoke `tailscale` and classify the typed JSON returned by `tailscale status --json` and `tailscale serve status --json`.

The CLI must not call a Mimux gRPC or WebSocket endpoint. Keep network, process, filesystem, and environment reads in the imperative shell; keep version, prerequisite, health, ownership, and Serve-handler classification as local decisions over gathered values.

## Tailscale safety boundary

Mimux owns only the node-level HTTPS root handler that targets its configured loopback port.

- Keep enable, status, and disable explicit. Installation and server startup must not mutate Serve configuration.
- Never install or authenticate Tailscale, invoke `sudo`, create auth keys, change tailnet policy, or enable Funnel.
- Treat foreign root targets, Funnel, TCP forwarding on port 443, and mixed port 443 handlers as conflicts. Do not add a force path.
- Accept the canonical `127.0.0.1` target and the legacy `localhost` equivalent as Mimux-owned.
- Disable with the explicit root path and preserve every unrelated handler. Never call `tailscale serve reset`.
- Ignore unrelated ports and named Tailscale Services.

Keep command arguments and JSON fields tolerant of unrelated Tailscale configuration while failing closed on the port and handler that Mimux would change.

## CLI contract

Parse the complete invocation before effects. Commands that consume configuration load and validate the TOML file before acting; `up` and `down` operate on the already registered service so a damaged configuration cannot prevent shutdown. Resolve the Mimux port from `--port`, then `MIMUX_PORT`, then `server.port` in the user configuration, then the built-in default. `MIMUX_CONFIG` overrides the platform configuration path. The installed CLI does not load dotenv files.

Status output is query data and belongs on stdout, including expected inactive, conflict, and unavailable JSON states. Diagnostics for failed actions and unexpected errors belong on stderr. Preserve the documented exit codes and `schema_version` when extending reports.

## Tests and runtime proof

Protect external behavior at the executable boundary with a temporary fake `tailscale` program and a real isolated listener process named `mimux-server`. Assert command arguments, exit codes, stdout and stderr routing, JSON states, idempotency, conflict refusal, server independence, and preserved unrelated handlers. Keep health and Serve classification unit tests effect-free.

For live Tailscale verification, inspect the original handler first, use an explicit temporary path as the unrelated sentinel, and restore the exact original target. Never use a reset command. Runtime probes may exercise embedded HTTP assets, the gRPC file API, and terminal WebSocket access through the stable HTTPS URL; those probes verify deployment and must remain outside the product CLI.

## Lifecycle boundary

Use the `service-manager` crate at the lifecycle boundary. Setup registers but does not start the service, `up` and `down` own runtime state, and autostart remains opt-in through explicit actions. A setup failure after shutdown leaves the service stopped so the operator can fix the cause and rerun setup. SQLx owns transactionality of each migration; Mimux does not roll back binaries or application data.

The install package exposes matching `mimux`, `mimux-server`, and `mimux-migrator` executables. The CLI locates the latter two beside its own executable and rejects missing or mismatched versions before mutation. macOS and Windows 11 support belongs to MUX-0180; the current setup path is Linux-only.
