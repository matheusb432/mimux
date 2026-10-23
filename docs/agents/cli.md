# CLI work

The [Ghostty desktop guide](../ghostty.md) covers the Linux managed renderer,
profile selection, terminal attachment, appearance, and native verification.
The CLI's [companion](../../crates/mimux-cli/src/ghostty/supervisor.rs) composes the
desktop under the [application boundary](architecture.md#cross-boundary-contracts).
[Native streaming](../../crates/mimux-client/src/streaming.rs) owns the reusable
authenticated WebTransport client.
Terminal attachment drains transport closure before its runtime exits, including
signal cancellation, so closing tabs promptly releases server attachments.

Use [Clap definitions](../../crates/mimux-cli/src/cli.rs) for checkout syntax and `mimux <command> --help` for the installed binary.
The [CLI API map](../cli-api.md) maps every PWA database mutation to a resource command and documents payloads, concurrency, and other state boundaries.
[Private access](../tailscale-access.md) and [platform installation](../platform-installation.md) describe user-facing setup.

## Source owners

| Change | Source |
| -- | -- |
| Configured listener port values | [ConfiguredServerPort](../../crates/mimux-models/src/connections.rs) |
| Command dispatch | [Application shell](../../crates/mimux-cli/src/app.rs) |
| Port precedence, configuration and database paths, and the host credential | [Local server](../../crates/mimux-client/src/local_server.rs), shared with mimux-gui |
| Configuration document and settings | [Configuration](../../crates/mimux-cli/src/config.rs) |
| Setup, start/stop, and autostart | [Lifecycle](../../crates/mimux-cli/src/lifecycle.rs) and [native service](../../crates/mimux-native-service/src/lib.rs) |
| Process and listener health | [Server inspection](../../crates/mimux-cli/src/server.rs) |
| Tailscale state and handler classification | [Tailscale adapter](../../crates/mimux-cli/src/tailscale.rs) |
| Connection and device commands | [CLI adapter](../../crates/mimux-cli/src/connections.rs) and [server command](../../crates/mimux-server/src/connections/command.rs) |
| Project JSON input and shared defaults | [ProjectAddJson](../../crates/mimux-cli/src/project/add.rs) and [NewProject](../../crates/mimux-models/src/project/new_project.rs) |
| Resource output and RPC error classification | [Output](../../crates/mimux-cli/src/output.rs) and [RPC adapter](../../crates/mimux-cli/src/rpc.rs) |
| Profile membership, appearance, layouts, and saved tabs | [Profile commands](../../crates/mimux-cli/src/profile.rs) |
| Terminal actions, layouts, keybars, menus, and controls | [Terminal commands](../../crates/mimux-cli/src/terminal.rs) |
| Managed desktop launch, requests, and native event wiring | [Launcher](../../crates/mimux-cli/src/ghostty/open.rs), [companion](../../crates/mimux-cli/src/ghostty/supervisor.rs), [RPC forwarders](../../crates/mimux-cli/src/rpc/desktop_client.rs), and [desktop interactors](../../crates/mimux-application/src/ghostty.rs) |
| Remote host observations and remote tab attachment | [Server listings](../../crates/mimux-server/src/remote_hosts.rs), [observation stream](../../crates/mimux-server/src/webtransport/remote_hosts.rs), and [remote attachment](../../crates/mimux-cli/src/ghostty/remote_attach.rs) |
| Desktop settings picker layout, mouse targets, and key bindings | [Picker](../../crates/mimux-cli/src/ghostty/ui.rs), [view](../../crates/mimux-cli/src/ghostty/ui/view.rs), [keymap](../../crates/mimux-cli/src/ghostty/ui/keymap.rs), [profile project editor](../../crates/mimux-cli/src/ghostty/ui/profile_projects.rs), and the shared [search ranking](../../crates/mimux-models/src/terminal_catalog/search.rs) and [membership choices](../../crates/mimux-models/src/profiles/projects_draft.rs) |
| Ghostty installation and executable selection | [Setup command](../../crates/mimux-cli/src/ghostty/setup.rs), [resolver](../../crates/mimux-cli/src/ghostty/binary.rs), and [build adapter](../../crates/mimux-infra/src/ghostty/setup.rs) |
| Persisted system settings and push subscriptions | [Settings](../../crates/mimux-cli/src/settings.rs) and [Push](../../crates/mimux-cli/src/push.rs) |
| Ordinary and project uploads | [File commands](../../crates/mimux-cli/src/file.rs) |
| Portable snapshots and handoff | [CLI sequencing](../../crates/mimux-cli/src/data.rs) and [server data operations](../../crates/mimux-server/src/data.rs) |
| Machine output and exit status | [Output](../../crates/mimux-cli/src/output.rs) and [errors](../../crates/mimux-cli/src/error.rs) |

## Implementation boundaries

The CLI owns local configuration and command sequencing.
Use `mimux-native-service` for service lifecycle and `mimux-client` for authenticated resource RPCs.
The `mimux` distribution crate supplies the installed binaries; Cargo owns binary installation and replacement.
On Linux, the [root update recipe](../../justfile) also installs `mimux-gui` from its own crate.
The [distribution](../../crates/mimux/Cargo.toml) and [CLI](../../crates/mimux-cli/Cargo.toml) manifests own install features; the [Ghostty guide](../ghostty.md#installation-feature) documents desktop selection.
Parse the complete invocation before effects.
Gather command configuration and transport inputs in the shell; keep desktop workflows at the application boundary described above.
Resource API commands use RPCs without starting the service or reading rows directly.
One-shot stream reads close and drain their connection before the CLI runtime exits, including failed reads.
The desktop picker reads and changes server-owned resources, such as profile membership, through `mimux-client` as the PWA does.
It asks the companion over D-Bus only for desktop-local state and actions, such as open tabs, previews, and catalog refreshes.
The picker requires terminal input and output; redirected invocations fail before loading catalogs or enabling terminal modes.
The companion consumes server-owned remote host observations; the server owns host configuration,
SSH discovery, retry backoff, and refresh scheduling. Desktop refresh and new-tab actions request
fresh observations through `RefreshRemoteHosts`; the shared stream delivers changed snapshots.
Renderer attachment, native tab identity, focus, and appearance previews stay local.
The [picker request scheduler](../../crates/mimux-cli/src/ghostty/ui/requests.rs) keeps remote effects outside input and rendering, coalesces refreshes and previews, and serializes mutations.
Quitting cancels reads and waits for an active mutation; completions preserve newer drafts and cannot reopen a dismissed editor.
Connection management and portable-data commands delegate to the sibling `mimux-server` executable; device pairing exchanges call the authenticated RPC directly.

## Configuration and lifecycle

Use `directories::BaseDirs` consistently with the server's data root; `ProjectDirs` would nest extra directories on Windows.
Commands consuming configuration validate TOML before acting.
`up` and `down` operate on the registered service so broken configuration cannot prevent shutdown.
Keep port precedence as flag, environment, configuration, then default; the installed CLI does not load dotenv files.
Path overrides and default locations belong to the configuration source.
Ghostty setup must work from an installed package without a checkout or running server.
Keep its build assets inside the package, install complete versioned bundles, and save `ghostty.binary` only after installation succeeds.
The [desktop guide](../ghostty.md#executable-configuration) owns executable configuration and precedence.

Setup validates the matching sibling `mimux-server` and prerequisites before stopping an existing service.
Validate tmux or zellij only when the database selects that lifecycle; missing settings use shell.
Setup registers the service without starting it and preserves persisted autostart; autostart is opt-in.
[`just ship`](../../xtask/src/verbs/ship.rs) deploys copies of the release executables and registers the service from them, so later builds cannot change what a restart runs.
Autostart changes serialize against settings, update native registration, and commit the database value; persistence failure attempts restoration of native state.
Startup migrations are transactional, without binary or application-data rollback machinery.

Platform service mechanics remain in `mimux-native-service`: systemd-user on Linux, the current GUI user's LaunchAgent on macOS, and a current-user Task Scheduler task on Windows.
Windows uses the interactive user's least-privilege token without an administrator requirement or SCM service.
Native lifecycle state and process/listener health are separate.
Status requires one `mimux-server` process to own every listener on the configured port.

## RPC and portable-data boundaries

Resource JSON payloads validate shape and local domain values before configuration, credentials, or connection effects and reject unknown fields.
The input decoder accepts a subset of project settings; read `ProjectAddJson` for fields and `NewProject::new` for shared defaults.
The server owns uniqueness, referenced profiles/layouts, and atomic profile membership.
Use structured `ErrorReason` details for RPC failures, never status-message text.
Preserve observed values and revisions supplied by callers; follow [the API concurrency contract](../cli-api.md#concurrency-and-verification) when adding mutations.
All project JSON identifies the project with `id`; preserve terminal-aware ID colors and `NO_COLOR` precedence.

Connection commands invoke the validated sibling `mimux-server connections` command with its private host credential.
`connect` skips setup and lifecycle calls when the server is healthy.

For data handoff, the server owns the consistent database snapshot and manifest; the CLI adds portable TOML and sequences the service without opening the database.
Exclude host credentials, machine/device identity, the active profile, `ghostty.binary`, `remote.hosts`, and saved tabs on other hosts from snapshots and retain the target's values on import; desktop selections under `ghostty/<port>/` stay outside snapshots.
Stage and forward-migrate imports before stopping the service; reject newer or diverging histories before mutation.
Use the ordinary stop/start paths for the swap and restart only when previously active.

## Tailscale constraints

Tailscale access and server lifecycle are independent.
Setup/startup do not inspect or mutate Tailscale; enabling Serve does not require or start the server.
Mimux owns only the node HTTPS root handler targeting its configured loopback port.
The [command runner](../../crates/mimux-cli/src/process.rs) applies one shared deadline to command execution and output collection, including pipes retained by descendants.

- Keep enable, status, and disable explicit.
- Never install/authenticate Tailscale, invoke `sudo`, create auth keys, change tailnet policy, or enable Funnel.
- Refuse foreign root targets, Funnel, TCP forwarding on 443, or mixed 443 handlers without a force path.
- Accept both `127.0.0.1` and equivalent `localhost` targets as Mimux-owned.
- Disable the explicit root path and preserve unrelated handlers; never call `tailscale serve reset`.
- Ignore unrelated ports and named Tailscale Services.

## Output and verification

Status reports belong on stdout, including expected inactive, conflict, and unavailable JSON states.
Failed-action diagnostics and unexpected errors belong on stderr.
Tailscale JSON actions return the resulting typed status even for conflict or unavailable outcomes.
Portable-data commands keep stdout empty and progress on stderr.
Preserve report schema versions and exit classifications from their source and tests.

[Executable tests](../../crates/mimux-cli/tests/cli.rs) use external-command fixtures and isolated listeners to verify arguments, output routing, idempotency, conflicts, and unrelated-handler preservation.
[Distribution tests](../../crates/mimux/tests/installation.rs) verify resource RPCs against the real server and disposable persisted state, including reads after restart.
When changing install features, test `mimux` and `mimux-cli` separately with defaults, `--no-default-features`, and explicit feature selection so workspace feature unification cannot hide missing forwarding.
Keep health and Serve classification tests effect-free.
For live Tailscale checks, inspect and restore the exact original handler, using an explicit temporary unrelated sentinel instead of reset.
[Verification](verification.md) owns gates and disposable native-host smoke checks.
