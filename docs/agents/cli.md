# CLI work

[CLI instructions](../../crates/mimux-cli/AGENTS.md) cover invocation, configuration, effects, and output.
[Native streaming](../../crates/mimux-client/src/streaming.rs) provides the reusable authenticated WebTransport client. [Terminal attachment](../../crates/mimux-cli/src/terminal/attach.rs) drains transport closure before exit so detaching releases the server attachment.

Use [Clap definitions](../../crates/mimux-cli/src/cli.rs) for checkout syntax and `mimux <command> --help` for the installed binary.
The [CLI API map](../cli-api.md) maps PWA database mutations to a resource command and documents payloads, concurrency, and other state boundaries.
[Private access](../tailscale-access.md) and [platform installation](../platform-installation.md) describe user-facing setup.

## Source owners

| Change | Source |
| -- | -- |
| Configured listener port values | [ConfiguredServerPort](../../crates/mimux-models/src/connections.rs) |
| Command dispatch | [Application shell](../../crates/mimux-cli/src/app.rs) |
| Port precedence, configuration and database paths, [local socket](backend.md#local-socket) connection for the selected instance, and host credential for device pairing | [Local server](../../crates/mimux-client/src/local_server.rs), shared with mimux-gui |
| Configuration document and settings | [Configuration](../../crates/mimux-cli/src/config.rs) |
| Setup, start/stop, and autostart | [Lifecycle](../../crates/mimux-cli/src/lifecycle.rs) and [native service](../../crates/mimux-native-service/src/lib.rs) |
| Process and listener health | [Server inspection](../../crates/mimux-cli/src/server.rs) |
| Updating a release installation | [Update](../../crates/mimux-cli/src/update.rs) embeds [install.sh](../../install.sh) and [install.ps1](../../install.ps1) for their respective platforms. [Release test](../../crates/mimux-cli/tests/update.rs) |
| Uninstalling with `mimux uninstall` | [Uninstall](../../crates/mimux-cli/src/uninstall.rs) uses the native service, Tailscale adapter, and agent installation code. [Purge](../../crates/mimux-cli/src/uninstall/purge.rs) lists the folders `--purge` deletes per platform. [Uninstall guide](../platform-installation.md#uninstalling) |
| Setup checks via `mimux doctor` and the `mimux connect` report if Mimux fails to start | [Doctor](../../crates/mimux-cli/src/doctor.rs) runs the sibling [`mimux-server doctor`](../../crates/mimux-server/src/doctor.rs) to check the server's configuration readers and hosted releases. `connect` prints its error, then the doctor report. See [Setup checks](../platform-installation.md#checking-the-setup). |
| Disposable demo, `mimux demo` | [CLI command](../../crates/mimux-cli/src/demo.rs), which runs the sibling [`mimux-server demo`](../../crates/mimux-server/src/demo.rs). [Demo guide](#demo) |
| Tailscale state and handler classification | [Tailscale adapter](../../crates/mimux-cli/src/tailscale.rs) |
| Connection and device commands | [CLI adapter](../../crates/mimux-cli/src/connections.rs) and [server command](../../crates/mimux-server/src/connections/command.rs) |
| Project JSON input and shared defaults | [ProjectAddJson](../../crates/mimux-cli/src/project/add.rs) and [NewProject](../../crates/mimux-models/src/project/new_project.rs) |
| Resource output and RPC error classification | [Output](../../crates/mimux-cli/src/output.rs) and [RPC adapter](../../crates/mimux-cli/src/rpc.rs), over the [shared error kinds](../../crates/mimux-client/src/lib.rs) |
| Profile membership, appearance, layouts, and saved tabs | [Profile commands](../../crates/mimux-cli/src/profile.rs) |
| Terminal actions, layouts, keybars, menus, and controls. List, check, and delete sessions or start scratch sessions. | [Terminal commands](../../crates/mimux-cli/src/terminal.rs) |
| Listing, reading, typing into, and running commands in terminal panes | [Pane commands](../../crates/mimux-cli/src/terminal/panes.rs). [Working with panes](terminal/panes.md#reading-and-typing-into-panes) |
| Optional tmux bindings and Ctrl+click link opening, `mimux tmux` | [The installer](../../crates/mimux-cli/src/tmux/install.rs) shares its key commands with `mimux tmux config`. [tmux commands](../../crates/mimux-cli/src/tmux.rs) use the same [link opener](../../crates/mimux-client/src/local_server/open_link.rs) as mimux-gui. [tmux bindings setup](../platform-installation.md#tmux-bindings) |
| Settings picker layout, mouse targets, key bindings, and requests | [Picker](../../crates/mimux-cli/src/gui/ui.rs), [view](../../crates/mimux-cli/src/gui/ui/view.rs), [keymap](../../crates/mimux-cli/src/gui/ui/keymap.rs), [profile project editor](../../crates/mimux-cli/src/gui/ui/profile_projects.rs), [usage account choices](../../crates/mimux-cli/src/gui/ui/usage.rs), [request scheduler](../../crates/mimux-cli/src/gui/ui/requests.rs), [settings bus client](../../crates/mimux-client/src/desktop_bus.rs), [mimux-gui launcher](../../crates/mimux-cli/src/gui/launcher.rs), and the shared [search ranking](../../crates/mimux-models/src/terminal_catalog/search.rs) and [membership choices](../../crates/mimux-models/src/profiles/projects_draft.rs) |
| Persisted system settings and push subscriptions | [Settings](../../crates/mimux-cli/src/settings.rs) and [Push](../../crates/mimux-cli/src/push.rs) |
| Cloning missing project checkouts and archiving project working trees | [Clone](../../crates/mimux-cli/src/project/clone.rs), [export](../../crates/mimux-cli/src/project/export.rs), and [archive writing](../../crates/mimux-cli/src/project/archive.rs). [Checkout selection and naming](../../crates/mimux-models/src/project/checkout.rs). [Project commands in the CLI API map](../cli-api.md#projects-eight-database-mutations) |
| Ordinary and project uploads | [File commands](../../crates/mimux-cli/src/file.rs) |
| Portable snapshots and handoff | [CLI sequencing](../../crates/mimux-cli/src/data.rs) and [server data operations](../../crates/mimux-server/src/data.rs) |
| Agent reports, status-line usage reports, the agent stream for watching hosts, and answers | [Agent commands](../../crates/mimux-cli/src/agents.rs). [Agent status guide](terminal/agents.md#agent-status) |
| Close and reopen agent threads, sync hosts, and list threads and closed history with resume commands | [Thread commands](../../crates/mimux-cli/src/agents/threads.rs). [Agent status guide](terminal/agents.md#agent-status) |
| Wait in the background for an agent in a named session to need its owner, finish, or exit | [Agent waits](../../crates/mimux-cli/src/agents/wait.rs). [Agent status guide](terminal/agents.md#agent-status) |
| Listing, searching, and showing past Claude Code and Codex sessions, as text or `--json` | [Transcript commands](../../crates/mimux-cli/src/agents/transcripts.rs). [Agent transcript guide](terminal/transcripts.md) |
| Registering and removing the agent hooks and the mimux and pwf MCP servers in Claude Code and Codex homes | [Agent installation](../../crates/mimux-cli/src/agents/install.rs) preserves other settings as written. [Agent status](terminal/agents.md#agent-status) and [MCP registration](mcp.md#registration) |
| The Ask conversations' `UserPromptSubmit` hook, `mimux ask context` | [Ask commands](../../crates/mimux-cli/src/ask.rs), over [the context pointer](../../crates/mimux-wire/src/ask.rs) the Ask window writes |
| Machine output and exit status | [Output](../../crates/mimux-cli/src/output.rs) and [errors](../../crates/mimux-cli/src/error.rs) |
| Local app listing | [App commands](../../crates/mimux-cli/src/apps.rs). [Apps guide](apps.md) |
| Waking a configured host and exporting Android setup | [Wake command](../../crates/mimux-cli/src/wake.rs) follows [Waking a host](../waking-computers.md#wake-a-computer). Its QR mode runs the installed server's [computer list writer](android.md#the-computer-list) without contacting the service. |
| The MCP server coding agents run as `mimux mcp` | [MCP crate](../../crates/mimux-mcp/src/lib.rs). [MCP guide](mcp.md) |
| The phone card's switch and status, `mimux phone-card` | [Phone card commands](../../crates/mimux-cli/src/phone_card.rs). [Phone card guide](backend.md#phone-card) |
| Resource monitor recordings, reports, waits, and snapshots | [Monitor commands](../../crates/mimux-cli/src/monitor.rs). [Resource monitor guide](backend.md#resource-monitors) |
| What paired browsers reported about their connections, `mimux monitor clients` | [Client events](../../crates/mimux-cli/src/monitor/clients.rs). [Connection diagnostics](backend.md#diagnostics) |
| Requests relayed here by another machine's server for files, terminal paths, terminal panes, and thread resumes | [Forward](../../crates/mimux-cli/src/forward.rs). [File browsing and uploads](files.md#browsing-and-uploads) |
| Delivering builds to the other boxes | [CLI command](../../crates/mimux-cli/src/project/deliver.rs) checks the project setting and runs the sibling [`mimux-server deliver`](../../crates/mimux-server/src/build_delivery.rs). The server command uses the [delivery operation](../../crates/mimux-application/src/build_delivery/deliver_build.rs) and its [Git, SSH, and `rsync` adapters](../../crates/mimux-infra/src/build_delivery.rs). [Build delivery commands](../cli-api.md#delivering-builds-to-the-other-boxes) |
| Join or leave workspace replication, report its status, create backups, and watch other boxes through the record stream | [Workspace commands](../../crates/mimux-cli/src/workspace.rs). [Workspace replication](backend.md#replication) |

## Implementation boundaries

The `mimux` distribution crate supplies the public `mimux` and `mimux-server` commands.
The installed commands share the [version display](../../crates/cli_version.rs). The [release reader](../../crates/mimux-cli/src/cli.rs) implements the [installation checks](../platform-installation.md#installing) for setup and doctor.
The CLI and server crates build `mimux-cli` and `mimux-dev` for checkout commands and integration tests.
The [`just install` recipe](../../justfile) installs locally. On Linux it replaces executables with `install` and includes `mimux-gui` from its own crate by default. Other platforms use `cargo install`.
After the local install on Linux, `just update` runs [`mimux project deliver`](../cli-api.md#delivering-builds-to-the-other-boxes) if the restarted server answers. When the project enables build delivery, eligible hosts install the built files without recompiling.
The [distribution](../../crates/mimux/Cargo.toml) and [CLI](../../crates/mimux-cli/Cargo.toml) list the install features.
The [settings picker](../gui/configuration.md#settings-picker) reads and changes server-owned resources, such as profile membership, through `mimux-client` as the PWA does.
It asks mimux-gui's session window over [the settings bus](../../crates/mimux-wire/src/ghostty/desktop_bus.rs) only for desktop-local state and actions, such as open tabs, previews, and catalog refreshes; [the bus client](../../crates/mimux-client/src/desktop_bus.rs) fails a call the window leaves unanswered past the window's own reply timeout.
Its Usage section follows the server's usage stream for the tracked accounts and saves the Agents sidebar's rows, its usage windows, and account visibility through [the shared usage display file](pet.md#shared-usage-display-choices), never through the pet.
Its Pet section uses the [local pet control boundary](../../crates/mimux-client/src/local_server/pet_control.rs) for the running pet’s own choices, as [Desktop pet work](pet.md) describes.
The picker requires terminal input and output; redirected invocations fail before loading catalogs or enabling terminal modes.
Its request scheduler keeps remote effects outside input and rendering, coalesces refreshes and previews, and serializes mutations.
Quitting cancels reads and waits for an active mutation; completions preserve newer drafts and cannot reopen a dismissed editor.
Connection management, portable-data, and build delivery commands delegate to the sibling `mimux-server` executable; `pair --passcode-stdin` writes the passcode [its reader](../../crates/mimux-cli/src/connections/passcode.rs) took from standard input to the delegated command's standard input. Device pairing exchanges call the RPC on the loopback listener with this computer's credential, and `devices passcode` calls it over the local socket.
Commands that another host's server runs over SSH with machine-made input, `forward`, `agents answer`, `agents watch`, `terminal activity watch`, and `terminal relay`, stay out of help and keep their syntax, since hosts of different versions run each other's.
`ask` stays out of help too, since the Ask window's hooks are what runs it.
The terminal session verbs take `--host` for a configured host, which the server reaches through that host's own Mimux or, for `list` and `check`, answers from its latest listing.

## Configuration and lifecycle

Setup checks prerequisites and validates the matching sibling `mimux-server`. It also [selects the machine name](../../crates/mimux-cli/src/machine_name.rs) before stopping an existing service.
Without a database, [first-run setup](../../crates/mimux-cli/src/lifecycle/first_run.rs) probes the available terminal programs and saves [the choices](../../crates/mimux-wire/src/first_run.rs) beside the database path for [server startup](backend.md#database-lifecycle). [Platform installation](../platform-installation.md#setup) describes the prompts and defaults.
If a database exists, setup validates the multiplexer selected by its saved lifecycle. Older databases without that setting use the shell lifecycle.
Setup registers the service without starting it and preserves persisted autostart; autostart is opt-in.
On Linux, [the unit](../../crates/mimux-native-service/src/platform/linux.rs) sends the initial stop signal to the server, so its terminal streams end as lost before the attachments it started exit, and clients reattach once it returns.
[`just ship`](../../xtask/src/verbs/ship.rs) deploys copies of the release executables and registers the service from them, so later builds cannot change what a restart runs.
`just update` registers the service from the installed executables again before restarting a running server.
Autostart changes are serialized with other settings changes. They update native service registration and commit the database value. If the commit fails, the CLI tries to restore the previous registration.
Startup migrations are transactional, without binary or application-data rollback machinery.

Platform service mechanics remain in `mimux-native-service`: systemd-user on Linux, the current GUI user's LaunchAgent on macOS, and a current-user Task Scheduler task on Windows.
Windows uses the interactive user's least-privilege token without an administrator requirement or SCM service.
Native lifecycle state and process/listener health are separate.
Status requires one `mimux-server` process to own every listener on the configured port.

## Demo

`mimux demo` runs the sibling `mimux-server demo` in place of itself, so Ctrl-C reaches the demo alone.
The demo listens on loopback at [its own default port](../../crates/mimux-server/src/demo.rs), apart from the installed server's, or at the one the global `--port` names; it reads neither `MIMUX_PORT` nor the configuration, and `mimux-server demo --port 0` lets its server take a free port, which the demo learns from the server's ready line.
It keeps everything in one `mimux-demo-*` folder under the system's temporary directory: [the sample](../../crates/mimux-server/src/demo/sample.rs) home and projects, the configuration, and its server's database, state, and log.
Ctrl-C, a termination request, or a hangup of its terminal stops its server and deletes that folder, also while the demo starts.
The demo runs the same server executable with `--demo`. This isolated server runs direct shells and sends no push notifications. It exits when its standard input closes, so killing the demo outright still stops the server and leaves the temporary folder behind.
The server runs in [an environment built from scratch](../../crates/mimux-server/src/demo/environment.rs) that points every home, data, configuration, state, runtime, and temporary folder into the demo's folder and keeps the tool path, locale, and time zone from outside.
A `tailscale` stand-in first on `PATH` and a bus address that leads nowhere keep it off the tailnet and the desktop session, and its configuration names no hosts, apps, or accounts.
The sample includes a profile with projects, sessions, and agent activity. Its agents run in no terminal, so [a stand-in](../../crates/mimux-server/src/demo/agent_terminal.rs) that only a `--demo` server holds takes the answers to them, and each shell starts with a line that says so. The demo prints a link that pairs the browser when opened, using a one-use pairing code.
The demo serves at the installed server's loopback address on another port, and a browser keeps one cookie per host whatever the port, so pairing the demo replaces the cookie that admits that browser's media and other plain URL loads from an installed Mimux at that address; the demo suggests a private window for this.
[`just demo-screenshots`](../../benchmarks/browser/src/bin/demo_screenshots.rs) writes the README's screenshots of it, and [its integration tests](../../crates/mimux-server/tests/demo.rs) run it under a disposable home.

## RPC and portable-data boundaries

The input decoder accepts a subset of project settings; read `ProjectAddJson` for fields and `NewProject::new` for shared defaults.
The server enforces uniqueness, checks profile and layout references, and updates profile membership atomically.
All project JSON identifies the project with `id`; preserve terminal-aware ID colors and `NO_COLOR` precedence.

Connection commands invoke the validated sibling `mimux-server connections` command with its private host credential.
`connect` skips setup and lifecycle calls when the server is healthy, and then refuses a `--name` other than the configured one, which the running server would not use; otherwise it writes the chosen name before setup or start.

For data handoff, the server produces a consistent database snapshot and manifest. The CLI adds portable TOML and manages the service steps without opening the database.
Exclude host credentials, machine/device identity, the active profile, the workspace store with its records, peers, and parked records, `server.port`, `remote.name`, `remote.hosts`, `remote.upstream`, `apps`, and saved tabs on other hosts from snapshots and retain the target's values on import.
Import refuses a target with joined peers unless `--force` is passed, keeps the target's shared IDs for the imported records that match its own, and marks its replica store to restamp, so the imported workspace replaces the one its joined peers hold, as [Backend](backend.md#replication) describes.
[The snapshot](../../crates/mimux-infra/src/snapshot.rs) carries the source's own tabs with no host, which the target's server [names](terminal/tabs.md#tab-intent-and-navigation) when it starts.
Import matches profiles by shared ID first, then by name. Matched profiles retain the target's local IDs. Unmatched profiles get IDs unused on the target, so the active profile and the profiles remembered by mimux-gui still refer to the same profile or to no profile.
The window state mimux-gui keeps under `gui/<port>/`, the Ask window's conversations and context pointers included, and the Ask home beside the database stay outside snapshots.
Snapshots keep agent threads but not the agent store's identity or its peers' cursors, so an imported database starts another incarnation.
Stage and forward-migrate imports before stopping the service; reject newer or diverging histories before mutation.
Use the ordinary stop/start paths for the swap and restart only when previously active.
After stopping the service, import refuses with a conflict, before the swap, while any process listens on the configured port or, on Linux, holds the database or its journal open, so a server started outside the service keeps its database. [`require_released`](../../crates/mimux-cli/src/server.rs) checks for open listeners and files.

## Tailscale constraints

The HTTPS root mapping also serves [Android app releases](backend.md#android-app-releases) without pairing. [The phone](android.md#self-update-over-tailscale) uses the same HTTPS origins as the web app, so it needs no additional Serve handler.

[CLI instructions](../../crates/mimux-cli/AGENTS.md#effects-and-output) describe which Tailscale changes the CLI can make.
The [command runner](../../crates/mimux-cli/src/process.rs) shares one deadline across execution and output collection, including pipes retained by descendants.
[Handler classification](../../crates/mimux-cli/src/tailscale.rs) accepts equivalent loopback targets and refuses foreign roots, Funnel, TCP forwarding on 443, and mixed 443 handlers without a force path.

The server runs `mimux tailscale` status, enable and disable with `--json` and checks each [report](../cli-api.md#status-reports) against its exit code.
A successful enable or disable RPC returns the access the CLI reported. A failed one carries a typed error detail: a conflict report becomes `TAILSCALE_CONFLICT`, and other failures become `TAILSCALE_UNAVAILABLE` with their code as a Protobuf enum, which the browser decodes to choose a setup instruction. It then refreshes the status, because a failed change can still apply partially.
An older CLI report without a code, an unknown code, or an unsupported report version produces `cli_incompatible`, whose instruction sends the user to `mimux doctor`. An exit without a report is a CLI failure: the server logs its stderr and does not classify it. Build and install matching clients and servers when changing this contract.
Each `mimux tailscale` invocation spends at most 10 seconds on all of its `tailscale` calls and reports `command_timed_out` when that budget runs out. The server stops the CLI two seconds later and reports the same category with `UNAVAILABLE`, before the browser's own request deadline.
Disable reads the Serve configuration before the node's state, so while no handler targets Mimux it reports access disabled even when Tailscale is stopped or logged out.

## Output and verification

[Executable tests](../../crates/mimux-cli/tests/cli.rs) use external-command fixtures and isolated listeners to verify arguments, output routing, idempotency, conflicts, and unrelated-handler preservation.
[Distribution tests](../../crates/mimux/tests/installation.rs) verify resource RPCs against the real server and disposable persisted state, including reads after restart.
When changing install features, test `mimux` and `mimux-cli` separately with defaults, `--no-default-features`, and explicit feature selection so workspace feature unification cannot hide missing forwarding.
For live Tailscale checks, inspect and restore the exact original handler, using an explicit temporary unrelated sentinel instead of reset.
[Verification](verification.md) lists the required checks and disposable native-host smoke checks.
