# CLI work

Read [Project architecture](architecture.md) before changing crate boundaries and [Verification](verification.md) before finishing. The public command and security contract lives in [Private Mimux access with Tailscale](../tailscale-access.md).

## Ownership

`crates/mimux-cli` owns the behavior exposed by the installed `mimux` binary. It uses `mimux-native-service` for service lifecycle and `mimux-client` for project RPCs; `crates/mimux` supplies the distribution wrapper.

The installed command owns setup, local lifecycle, health, and optional private access:

```text
mimux connect
mimux setup
mimux up
mimux down
mimux status
mimux autostart enable
mimux autostart disable
mimux tailscale enable [--json]
mimux tailscale status [--json]
mimux tailscale disable [--json]
mimux lan enable
mimux lan status
mimux lan disable
mimux pair --via lan
mimux devices list
mimux devices revoke <device-id>
mimux project add <json-payload> [--json]
mimux project list [--json]
mimux project get <project-id>
mimux project pause <project-id> [--json]
mimux project resume <project-id> [--json]
mimux data export --to DIR
mimux data import --from DIR
```

`mimux setup` validates the sibling `mimux-server` version, validates `tmux` or `zellij` only when an existing database selects that multiplexer lifecycle, writes the user TOML configuration, and registers the native user service with the persisted autostart preference. A missing or pre-settings database uses direct shell and disabled autostart. The server creates and migrates the database on startup. Cargo owns binary installation and replacement; do not add a downloader, copied runtime directory, self-updater, backup manager, or custom rollback state machine.

Tailscale access and server lifecycle are independent: setup and startup must not inspect or mutate Tailscale, and enabling a Serve mapping must not require, inspect, or start `mimux-server`.

## Portable data

`data export`/`data import` form the machine-handoff contract that Harbor orchestrates. The installed `mimux-server data` subcommands own the database snapshot and manifest; the CLI never opens the database, adds only its portable `config.toml`, and sequences the service. Snapshots exclude the host credential file and every row that identifies a machine or its paired devices, and import keeps the target's own. Import stages and forward-migrates the snapshot while the server runs, refuses a newer or diverging migration history before touching the service, then stops it through the same path as `mimux down` for the file swap and restarts it through the same path as `mimux up` only if it was active. Both commands keep stdout empty and report progress on stderr.

## External boundaries

The service and access commands gather local state without calling a Mimux application endpoint:

- `mimux status` reads process and TCP listener state, then requires one `mimux-server` process to own every listener on the configured port. Linux retains its `/proc` ownership adapter; macOS and Windows use `listeners`.
- Autostart commands serialize against `system_settings`, update the native user service, and commit the matching database value. If database persistence fails, they attempt to restore the previous native state.
- Tailscale commands invoke `tailscale` and classify the typed JSON returned by `tailscale status --json` and `tailscale serve status --json`.

Connection commands invoke the validated sibling `mimux-server connections` command. That executable reads the private host credential and consumes generated connection RPCs. `mimux connect` skips setup and service lifecycle calls when the configured server is healthy.

Project commands read the private host credential beside the selected database, connect to the configured loopback port through `mimux-client`, and call the ProjectService RPCs. They neither start the service nor read project rows directly. Keep network, process, filesystem, and environment reads in the imperative shell; keep version, prerequisite, health, ownership, and Serve-handler classification as local decisions over gathered values.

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

The CLI resolves the database as `<local data>/mimux/mimux.db` and the configuration as `<config>/mimux/config.toml` from `directories::BaseDirs`, matching the server's data root. `ProjectDirs` nests `data` and `config` directories on Windows and would separate the CLI from the server's database.

Parse the complete invocation before effects. Commands that consume configuration load and validate the TOML file before acting; `up` and `down` operate on the already registered service so a damaged configuration cannot prevent shutdown. Resolve the Mimux port from `--port`, then `MIMUX_PORT`, then `server.port` in the user configuration, then the built-in default. `MIMUX_CONFIG` overrides the platform configuration path. The installed CLI does not load dotenv files.

Status output is query data and belongs on stdout, including expected inactive, conflict, and unavailable JSON states. Diagnostics for failed actions and unexpected errors belong on stderr. `tailscale enable --json` and `tailscale disable --json` print the status report for the resulting state, including conflict and unavailable failures, so the server can decode their typed category. Preserve the documented exit codes and `schema_version` when extending reports.

`project list` prints ID, name, and active or paused state, or complete records with `--json`. `project get` prints one complete JSON record. Pause and resume print their result, or `{"id":"<ID>","status":"<state>"}` with `--json`. Every project JSON object, input or output, identifies the project with `id`. Human project IDs use status colors when stdout is a terminal; `NO_COLOR` disables them and `CLICOLOR_FORCE` enables them when `NO_COLOR` is absent.

`project add` accepts one JSON object and calls `ProjectService.CreateProject`. Parse its shape and domain values before reading configuration or credentials or connecting. Reject unknown fields. The server owns uniqueness, referenced profile and terminal-layout existence, and atomic profile membership. Success prints `Added project: <ID>`, or `{"id":"<ID>","status":"active"}` with `--json`.

Project commands classify a failed RPC by the `ErrorReason` in its structured detail and never by the status message:

| Outcome | Exit code |
| -- | -- |
| Project, profile, or terminal layout not found | 6 |
| Duplicate project, already paused or active, or full profile | 4 |
| Server-side invalid argument | 2 |
| Any other reason, including `ERROR_REASON_UNEXPECTED` | 1 |
| No reason, with `UNAVAILABLE`, `DEADLINE_EXCEEDED`, `RESOURCE_EXHAUSTED`, or `UNAUTHENTICATED` | 5 |
| No reason, with any other code | 1 |

```sh
mimux project add '{"id":"MUX","display_name":"Mimux","directory":"/srv/mimux","mux_session_name":"mimux"}'
```

The four fields in the example are required. The payload decodes straight into the shared `NewProject` model, and omitted optional fields keep its defaults, so the CLI and the browser both send fully specified `CreateProject` requests:

| Field | JSON value | Default when omitted |
| -- | -- | -- |
| `color` | Hex RGB string, such as `"#a0dd72"` | No configured color |
| `viewable_extensions` | String array; an empty array disables quick-read extensions | `["md"]` |
| `file_ignore_mode` | `"gitignore"` or `"show_all"` | `"gitignore"` |
| `upload_directory` | `{"kind":"relative","path":".mimux/uploaded"}` or an `"absolute"` kind and absolute path | `.mimux/uploaded` relative to the project |
| `push_notifications` | `"follows_device"`, `"enabled"`, or `"disabled"` | `"follows_device"` |
| `terminal_layout` | `{"terminal_layout_id":1}`; a null or omitted ID follows the user default | User default |
| `profile_id` | Positive integer identifying an existing profile | No profile membership |

## Tests and runtime proof

Protect external behavior at the executable boundary with a temporary fake `tailscale` program and a real isolated listener process named `mimux-server`. Assert command arguments, exit codes, stdout and stderr routing, JSON states, idempotency, conflict refusal, server independence, and preserved unrelated handlers. Keep health and Serve classification unit tests effect-free.

For live Tailscale verification, inspect the original handler first, use an explicit temporary path as the unrelated sentinel, and restore the exact original target. Never use a reset command. Runtime probes may exercise embedded HTTP assets, the gRPC file API, and terminal WebTransport access through the stable HTTPS URL; those probes verify deployment and must remain outside the product CLI.

## Lifecycle boundary

Use `mimux-native-service` as the native lifecycle boundary. Setup registers but does not start the service, `up` and `down` own runtime state, and autostart remains opt-in through explicit actions in the CLI or System settings. Database and prerequisite preflight happens before setup stops an existing service. SQLx owns transactionality of each startup migration; Mimux does not roll back binaries or application data.

Keep platform mechanics behind that boundary. Linux uses the existing systemd-user `service-manager` adapter. macOS uses `launchctl bootstrap`, `bootout`, `kickstart`, and `print` in the current `gui/<uid>` domain. Windows uses a current-user Task Scheduler definition with `InteractiveToken` and `LUA`; do not turn the ordinary server executable into an SCM service or introduce an administrator requirement. A logon trigger represents enabled autostart on Windows, while its absence represents disabled autostart.

The install package exposes matching `mimux` and `mimux-server` executables. The CLI locates the server beside its own executable and rejects a missing or mismatched version before mutation.
