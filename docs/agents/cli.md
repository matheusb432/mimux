# CLI work

Read [Project architecture](architecture.md) before changing crate boundaries and [Verification](verification.md) before finishing. The public command and security contract lives in [Private Mimux access with Tailscale](../tailscale-access.md).

## Ownership

`crates/mimux-cli` owns the behavior exposed by the installed `mimux` binary. It is an independent process root that shares only the narrow `mimux-native-service` adapter with backend infrastructure; `crates/mimux` supplies the distribution wrapper.

The installed command owns setup, local lifecycle, health, and optional private access:

```text
mimux connect
mimux setup
mimux up
mimux down
mimux status
mimux autostart enable
mimux autostart disable
mimux tailscale enable
mimux tailscale status
mimux tailscale disable
mimux lan enable
mimux lan status
mimux lan disable
mimux pair --via lan
mimux devices list
mimux devices revoke <device-id>
```

`mimux setup` validates the sibling `mimux-server` version, validates `tmux` only when an existing database selects the persistent tmux lifecycle, writes the user TOML configuration, and registers the native user service with the persisted autostart preference. A missing or pre-settings database uses direct shell and disabled autostart. The server creates and migrates the database on startup. Cargo owns binary installation and replacement; do not add a downloader, copied runtime directory, self-updater, backup manager, or custom rollback state machine.

Tailscale access and server lifecycle are independent: setup and startup must not inspect or mutate Tailscale, and enabling a Serve mapping must not require, inspect, or start `mimux-server`.

## External boundaries

The CLI gathers local state without calling a Mimux application endpoint:

- `mimux status` reads process and TCP listener state, then requires one `mimux-server` process to own every listener on the configured port. Linux retains its `/proc` ownership adapter; macOS and Windows use `listeners`.
- Autostart commands serialize against `system_settings`, update the native user service, and commit the matching database value. If database persistence fails, they attempt to restore the previous native state.
- Tailscale commands invoke `tailscale` and classify the typed JSON returned by `tailscale status --json` and `tailscale serve status --json`.

Connection commands invoke the validated sibling `mimux-server connections` command. That executable reads the private host credential and consumes generated connection RPCs. `mimux connect` skips setup and service lifecycle calls when the configured server is healthy.

The CLI must not call a Mimux gRPC or WebTransport endpoint. Keep network, process, filesystem, and environment reads in the imperative shell; keep version, prerequisite, health, ownership, and Serve-handler classification as local decisions over gathered values.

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

For live Tailscale verification, inspect the original handler first, use an explicit temporary path as the unrelated sentinel, and restore the exact original target. Never use a reset command. Runtime probes may exercise embedded HTTP assets, the gRPC file API, and terminal WebTransport access through the stable HTTPS URL; those probes verify deployment and must remain outside the product CLI.

## Lifecycle boundary

Use `mimux-native-service` as the native lifecycle boundary. Setup registers but does not start the service, `up` and `down` own runtime state, and autostart remains opt-in through explicit actions in the CLI or System settings. Database and prerequisite preflight happens before setup stops an existing service. SQLx owns transactionality of each startup migration; Mimux does not roll back binaries or application data.

Keep platform mechanics behind that boundary. Linux uses the existing systemd-user `service-manager` adapter. macOS uses `launchctl bootstrap`, `bootout`, `kickstart`, and `print` in the current `gui/<uid>` domain. Windows uses a current-user Task Scheduler definition with `InteractiveToken` and `LUA`; do not turn the ordinary server executable into an SCM service or introduce an administrator requirement. A logon trigger represents enabled autostart on Windows, while its absence represents disabled autostart.

The install package exposes matching `mimux` and `mimux-server` executables. The CLI locates the server beside its own executable and rejects a missing or mismatched version before mutation.
