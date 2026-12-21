# CLI API and browser mutation map

The CLI exposes the 51 RPCs that can mutate database state from the PWA, following the `mimux project` resource-command pattern.
It also exposes the browser's upload and terminal-session actions.
The [Protobuf services](../crates/mimux-wire/proto/mimux/v1), [browser adapters](../crates/mimux-browser/src/views), and [server handlers](../crates/mimux-server/src/grpc) own the contracts behind this map.

## Calling the API

Run `mimux up` before API commands.
Commands connect to the [local socket](agents/backend.md#local-socket) of the server instance their port selects, which acts as this computer without a credential; `devices pair` uses the loopback listener with the private host credential beside the selected database.
[Local server discovery](../crates/mimux-client/src/local_server.rs) owns path overrides, flag/environment/configuration port precedence, and both connections.
Resource commands parse IDs, JSON shape, and local domain invariants before loading configuration or connecting.
The server owns referenced-resource checks, uniqueness, transactions, and committed-change events shared with the PWA.

Structured mutations accept one inline JSON object, as `project add` does.
Unknown fields and malformed nested objects are rejected.
`get` commands return JSON; `list --json` returns complete records, while ordinary `list` prints summaries.
New resource records and mutation acknowledgements identify resources with `id`.
Settings acknowledgements return the updated setting by name.
Project add retains its `id` and `status` acknowledgement; pause, resume, manage, and unmanage report each selected project's outcome.
The existing versioned connection reports retain their schemas.
Diagnostics go to stderr and failed mutations leave stdout empty.
[Structured RPC classification](../crates/mimux-cli/src/rpc.rs), over the [shared error kinds](../crates/mimux-client/src/lib.rs), maps failures to [exit codes](#exit-codes).

Use `mimux <resource> <action> --help` for arguments and examples.
Terminal resources live under `mimux terminal`: `action`, `layout`, `keybar`, `menu`, and `controls`.
All resource API commands support the global `--port` option.

## Exit codes

| Code | Meaning |
| -- | -- |
| 0 | Healthy, enabled, or successful action |
| 1 | Unexpected failure |
| 2 | Invalid command or port configuration |
| 3 | Mimux stopped or Tailscale access off |
| 4 | Unhealthy server or conflicting Tailscale Serve entry |
| 5 | Required program, Tailscale state, or permission unavailable |
| 6 | Named project, profile, or terminal layout not found |
| 7 | A `mimux doctor` check failed |

## Status reports

`mimux status`, `mimux tailscale status`, `mimux tailscale enable` and `mimux tailscale disable` accept `--json`. Each report has `"schema_version": 1` and a `state`. Inactive and conflicting states still print a report to stdout. Enable and disable print the same report as `mimux tailscale status --json` for the state they leave behind.

A Tailscale report whose state is `unavailable` has a `reason` for people and a stable `code` for scripts: `not_installed`, `not_connected`, `node_missing`, `dns_unavailable`, `https_unavailable`, `version_unsupported`, `command_failed` or `command_timed_out`. An `enabled` report lists the computer's own Tailscale `addresses`.

`mimux status` is healthy when one `mimux-server` process owns every loopback listener on the port. It reads local process and socket state and calls no server endpoint.

## Projects: eight database mutations

[Browser owner](../crates/mimux-browser/src/views/projects/api.rs), [RPC contract](../crates/mimux-wire/proto/mimux/v1/project_service.proto), [CLI owner](../crates/mimux-cli/src/project.rs).

| RPC | CLI action | Persisted effect |
| -- | -- | -- |
| `CreateProject` | `project add JSON` | Creates a project and optionally appends it to a profile atomically. |
| `UpdateProject` | `project edit ID JSON` | Patches selected settings, including quick-read mode, extensions, uploads, push policy, and layout selection. |
| `DeleteProject` | `project delete ID` | Deletes the project, memberships, saved tabs, and the tasks and git modules' settings for it, keeping its files on disk; an ID only a module still holds counts as found. |
| `PauseProject` | `project pause ID` or `--kind personal\|work` | Pauses the project, or every managed project of that affiliation, and removes them from visible workspaces while retaining membership. |
| `ResumeProject` | `project resume ID` or `--kind personal\|work` | Restores the retained memberships to visible workspaces; a resume by kind holds projects paused by ID. |
| `UnmanageProject` | `project unmanage ID` | Takes the project out of management, hiding it wherever a paused project is hidden. |
| `ManageProject` | `project manage ID` | Brings the project back under management; it reappears unless it is paused. |
| `SetProjectAppearance` | `project appearance ID JSON` | Replaces icon, optional color override, and terminal-tab title policy. |

`project groups ID [GROUP]...` replaces the project's groups through `UpdateProject`; no groups clears them.
Use `project list --json` and `project get ID` to inspect projects. Add `--field NAME` to `project get ID` to print one value. For shell pickers, `project ls [--profile [NAME]]` prints `directory<TAB>ID<TAB>display name` for each active project in ID order by default. With `--profile`, it uses the named profile's order or the local active profile's order if you omit the name.
Project records carry `git_remote`, `affiliation`, `groups` in name order, `include_in_full_export`, `build_delivery` (`on` or `off`, which [build delivery](#delivering-builds-to-the-other-boxes) reads), and `paused_by` (`id`, `affiliation`, or null). The `status` is `active`, `paused`, or `unmanaged`. An unmanaged project reports `unmanaged` even if it is paused.
`project clone (ID | --all)` and `project export [ID | --all]` read the catalogue through `ListProjects` and do their Git and archive work in the CLI process, on the server's machine, without a database write.
Clone runs `git clone -- REMOTE DIRECTORY` for each selected managed project, paused ones included, whose directory is missing, and reports each as cloned, present, without a remote, or failed, exiting nonzero when one failed.
Export writes a project's working tree, honoring its ignore files and with its `.git` unless `--no-git`, as tar+zstd, refusing a tree larger than `--max-size` without `--force`; without an ID it exports the managed project holding the current directory.
`--all` packs each active project that includes itself in full exports, without Git history, into one tar, skipping projects with no checkout.
Both default their output under `~/mimux-exports`; [the selection and naming decisions](../crates/mimux-models/src/project/checkout.rs) own which projects each selects and the archive names.
[ProjectAddJson](../crates/mimux-cli/src/project/add.rs) owns accepted creation fields; [NewProject](../crates/mimux-models/src/project/new_project.rs) owns defaults.
Project creation and retrieval include `quick_read_mode`.

```sh
mimux project add '{"id":"MUX","display_name":"Mimux","directory":"/srv/mimux","mux_session_name":"mimux"}' --json
mimux project edit MUX '{"quick_read_mode":"include","viewable_extensions":["md","rs"]}' --json
mimux project appearance MUX '{"icon":"terminal","color_override":null,"terminal_tab_title":"icon_project_name"}'
```

An omitted edit field retains its value.
`color:null` clears the configured color, `git_remote:null` the remote, and `terminal_layout:{"terminal_layout_id":null}` restores inherited layout selection.
An empty extensions array clears the selection.
Null is rejected for settings that cannot be cleared.
[ChangesJson](../crates/mimux-cli/src/project/edit.rs) owns this translation.

Directory and mux-session renames require the server's explicit warning acknowledgements.
A rejected edit prints the required values without committing any changes.
Supply `--acknowledge directory_renamed`, `--acknowledge mux_session_renamed`, or both comma-separated when accepting their consequences.
The [update operation](../crates/mimux-application/src/projects/update_project.rs) owns which changes close saved tabs and how warning acknowledgements are checked.

### Delivering builds to the other boxes

`project deliver [--artifact PATH]... [--force] [--build-there] [--dry-run] [-- COMMAND...]` delivers the current checkout's commit and local build to the corresponding checkout on each host in `remote.hosts`. See [open terminals on other computers](several-computers.md#open-terminals-on-other-computers) for `remote.hosts` and `remote.name`.
Running the command requests delivery even when [background checkout sync](git/syncing-checkouts.md) is off. Projects such as Mimux invoke it from `just update` after installing locally. Use `just install` for a local Mimux install.
New projects allow delivery by default.
The command checks `build_delivery` for the managed project containing the current directory. In a sibling worktree named `<checkout>.<name>`, it checks the project containing the corresponding directory in the main checkout. If delivery is `off`, it reports that and exits 0 without contacting a remote host.
It reads the setting from the running server, so it fails while the server is unreachable.

Each remote host fetches the local `HEAD` through the SSH alias for this computer and fast-forwards its checkout. Delivery copies each `--artifact` file with `rsync` to the same path relative to the checkout root. The host runs `just update` or the command supplied after `--` and records the commit as `mimux.installedcommit` in the checkout's Git configuration.
The install command runs with `MIMUX_BUILD_DELIVERY_PREBUILT=1` when this box's files are in place, with `MIMUX_BUILD_DELIVERY_SOURCE` naming this box, which makes a `project deliver` it runs change no other box, and with `XDG_RUNTIME_DIR` set for user services; its output streams to this terminal.
Each box runs it under coreutils `timeout`, which stops it there before this box stops waiting for it; [the adapter](../crates/mimux-infra/src/build_delivery.rs) owns both bounds.
Delivery skips hosts that already installed the commit. A missing artifact fails the command before it changes any host.

A box receives the files only when it can run them, whatever its distribution or glibc release: this box reads each file's ELF program interpreter, `NEEDED` libraries, and the symbol versions it requires of them, and asks the box in one SSH command for its kernel and architecture and whether its linker cache has those libraries with those versions.
Weak version requirements are not checked, a file that requires `GLIBC_PRIVATE` goes to no box, and files that are not ELF need nothing; [the compatibility rules](../crates/mimux-models/src/build_delivery/compatibility.rs) and [the probe](../crates/mimux-infra/src/build_delivery/platform_probe.rs) own the details.
A box that cannot run the files, or gets none because no `--artifact` was given or this checkout has tracked changes, is reported and left unchanged; `--build-there` lets it build the commit itself instead.

[The delivery plan](../crates/mimux-models/src/build_delivery/checkout.rs) leaves the remote build in place when the checkout has a detached HEAD, is on another branch or has changes to tracked files. It also skips installation if the remote checkout or its recorded build includes commits missing from this computer.

In those cases, `--force` installs the local build from a temporary detached worktree named `<checkout>.delivery-*` beside the remote checkout. It leaves the checkout untouched and removes the worktree afterwards.
If this computer stops waiting or loses its connection mid-install, the remote install may still be running. The command leaves the worktree in place and reports its path.

Use `--dry-run` to see the checks and proposed actions on each computer without making changes.
Delivery reports and skips unreachable computers and missing checkouts. A failed install exits 1.

```sh
mimux project edit MUX '{"build_delivery":"off"}'
mimux project deliver --dry-run --artifact target/install/release/mimux
```

## Profiles and saved tabs: thirteen database mutations

[Browser profiles](../crates/mimux-browser/src/views/profiles/api.rs), [browser tabs](../crates/mimux-browser/src/views/terminal/profile_terminal_tabs.rs), [profile RPCs](../crates/mimux-wire/proto/mimux/v1/profile_service.proto), [tab RPCs](../crates/mimux-wire/proto/mimux/v1/profile_terminal_tab_service.proto), [CLI owner](../crates/mimux-cli/src/profile.rs).

| RPC | CLI action | Persisted effect |
| -- | -- | -- |
| `EnsureActiveProfile` | `profile ensure-active` | Initializes or selects an active workspace when necessary. |
| `CreateProfile` | `profile add JSON` | Creates a named profile. |
| `UpdateProfile` | `profile edit ID JSON` | Renames the profile, replaces its ordered project membership, or both at once, each with its observed value as a precondition. |
| `MoveProfileProject` | `profile projects move ID JSON` | Moves a project using its observed position and neighbor. |
| `DeleteProfile` | `profile delete ID` | Deletes the profile, memberships, and saved tabs. |
| `SetProfileFileFilter` | `profile file-filter ID FILTER` | Selects `profile_projects` or `all_files`. |
| `DeleteProfileProject` | `profile projects remove ID PROJECT` | Removes one membership and its tabs in that profile. |
| `AddProfileProjects` | `profile projects add ID PROJECT...` | Appends memberships atomically. |
| `SetActiveProfile` | `profile activate ID` | Selects the shared active profile. |
| `UpdateProfileAppearance` | `profile appearance ID JSON` | Changes the icon/color pair with an observed-pair precondition. |
| `UpdateProfileTerminalLayout` | `profile layout ID JSON` | Changes layout selection with an observed-selection precondition. |
| `OpenProfileTerminalTab` | `profile tabs open ID SESSION` | Saves open-tab intent for a session managed by the profile. |
| `CloseProfileTerminalTabs` | `profile tabs close ID SESSION...` | Removes saved-tab intent while preserving session processes. |

`ReorderProjectTerminalTabs` has no CLI action; [Terminal](agents/terminal/tabs.md#tab-intent-and-navigation) describes the saved tab order.

Inspect with `profile list --json`, `profile get ID`, `profile active`, and `profile tabs list ID`.
`profile active` is a read; `ensure-active` can write.
The tabs list command reads the initial authenticated WebTransport snapshot and closes the stream.

```sh
mimux profile add '{"name":"Work"}' --json
mimux profile projects add 1 MUX APP
mimux profile edit 1 '{"name":"Job","name_observed":"Work"}'
mimux profile edit 1 '{"projects":["MUX"],"projects_observed":["MUX","APP"]}'
mimux profile projects move 1 '{"project_id":"APP","position":1,"direction":"up","adjacent_project_id":"MUX"}'
mimux profile layout 1 '{"terminal_layout":{"terminal_layout_id":2},"terminal_layout_observed":{"terminal_layout_id":null}}'
mimux profile appearance 1 '{"appearance":{"icon":"terminal","color":"#f47700"},"appearance_observed":{"icon":"folder-git-2","color":"#f47700"}}'
mimux profile tabs open 1 mimux
```

Positions start at zero.
Use the name, project order, appearance, and nullable layout ID from `profile get` when constructing preconditions.
The [profile model](../crates/mimux-models/src/profiles.rs) and [appearance model](../crates/mimux-models/src/profiles/appearance.rs) own accepted values.

## Terminal configuration: eighteen database mutations

[Browser actions](../crates/mimux-browser/src/views/terminal/terminal_actions/api.rs), [browser layouts](../crates/mimux-browser/src/views/terminal/terminal_layouts/api.rs), [browser controls](../crates/mimux-browser/src/views/terminal/terminal_layouts/controls/api.rs), [RPC contract](../crates/mimux-wire/proto/mimux/v1/terminal_action_service.proto), [CLI resource modules](../crates/mimux-cli/src/terminal.rs).

| RPC | CLI action |
| -- | -- |
| `CreateTerminalAction` | `terminal action add JSON` |
| `UpdateTerminalAction` | `terminal action edit ID JSON` |
| `DeleteTerminalAction` | `terminal action delete ID` |
| `ReplaceTerminalActionPlacements` | `terminal action place ID JSON` |
| `CreateTerminalLayout` | `terminal layout add JSON` |
| `UpdateTerminalLayout` | `terminal layout edit ID JSON` |
| `DeleteTerminalLayout` | `terminal layout delete ID` |
| `SetDefaultTerminalLayout` | `terminal layout default ID` |
| `CreateTerminalKeybar` | `terminal keybar add JSON` |
| `ReplaceTerminalKeybar` | `terminal keybar edit ID JSON` |
| `DeleteTerminalKeybar` | `terminal keybar delete ID` |
| `CreateCommandPaletteMenuGraph` | `terminal menu add JSON` |
| `ReplaceCommandPaletteMenuGraph` | `terminal menu edit ID JSON` |
| `DeleteCommandPaletteMenuGraph` | `terminal menu delete ID` |
| `CreateTerminalControls` | `terminal controls add JSON` |
| `UpdateTerminalControls` | `terminal controls edit ID JSON` |
| `DeleteTerminalControls` | `terminal controls delete ID --expected-revision REVISION` |
| `UpdateTerminalControlAppearance` | `terminal controls appearance JSON` |

Each resource supports `list --json` and `get ID`.
`terminal action placements ID` returns current placements and selectable menus/keybars.
`terminal controls appearances` returns widget/action opacity settings and their revisions.
The default layout is marked in layout records.
Keybar titles come from `keybar list`; `keybar get` returns the ordered action IDs.

```sh
mimux terminal action add '{"definition":{"kind":"text","text":"ls","submit":true}}' --json
mimux terminal action add '{"definition":{"kind":"key_combination","key":"c","modifier":"control"}}'
mimux terminal action place 25 '{"command_palette_menu_ids":[1],"terminal_keybar_ids":[1]}'
mimux terminal keybar add '{"title":"Work","actions":[1,25]}'
mimux terminal keybar edit 2 '{"actions":[25,1],"title":"Work updated"}'
mimux terminal menu add '{"root_menu_id":1,"menus":[{"id":1,"label":"Work","icon":"terminal","entries":[{"action_id":25}]}]}'
mimux terminal layout add '{"title":"Work","icon":"terminal","color":"#f47700","cmd_palette_menu_id":2,"terminal_keybar_id":2,"terminal_controls_id":1}'
mimux terminal controls edit 1 '{"expected_revision":1,"changes":{"title":"Work controls"}}'
mimux terminal controls appearance '{"target":{"widget":"command_menu"},"expected_revision":1,"opacity_behavior":"translucent"}'
```

Action configurations contain `definition` and optional `appearance` (`icon`, optional `label`, optional `color`).
Definitions use `kind:text`, `kind:key_combination`, or `kind:built_in` with an `action` string for an existing built-in action.
`action list` and `action get` report unrecognized actions, such as built-ins added by a newer server, as `kind:unsupported`. They include the appearance if they can read it.
A key combination's `key` is one printable ASCII character or a [named key](../crates/mimux-models/src/terminal_action.rs), and its optional `modifier` is `control` or `alt` where that key supports it.
Built-in definitions are supplied by the application; creation accepts custom text/key actions.
Action edits require both `configuration` and `configuration_observed`, using the configuration returned by `action get`.

Menu graphs use `root_menu_id` and `menus`, with each menu carrying `id`, `label`, `icon`, and `entries`.
An entry contains exactly one of `action_id` or `menu_id`.
Creation maps graph-local menu identities to stored identities; get the stored graph before editing.
Edit accepts the graph object after removing the outer resource `id` returned by get.
[The graph model](../crates/mimux-models/src/cmd_palette.rs) validates references, uniqueness, reachability, and cycles.

Control creation requires `title` and `variants` with both `keyboard_hidden` and `keyboard_shown`.
Each variant contains `viewport` and `screen` frames (`width`, `height`) and a `placements` array.
Each placement contains `target` (exactly one of `widget` or `action_id`), `x`, and `y`.
Control edits require `expected_revision` and `changes`; omitted title/variants retain their values.
[Control models](../crates/mimux-models/src/terminal_controls.rs) own widgets, geometry, opacity options, and revisions.
Layouts reject deletion of the default, and referenced menus/keybars/controls or actions can return an in-use conflict.
Placement changes must leave each menu and keybar valid; removing its only entry is rejected by the [placement operation](../crates/mimux-application/src/terminal_actions/replace_terminal_action_placements.rs).

## System settings: six database mutations

[Browser owner](../crates/mimux-browser/src/views/settings/system_settings.rs), [RPC contract](../crates/mimux-wire/proto/mimux/v1/system_settings_service.proto), [CLI owner](../crates/mimux-cli/src/settings.rs).

| RPC | CLI action | Effect |
| -- | -- | -- |
| `SetTerminalShellLifecycle` | `settings shell-lifecycle VALUE` | Persists the lifecycle for the next server start. |
| `SetFileIconTheme` | `settings file-icon-theme VALUE` | Persists the file-icon catalog selection. |
| `SetTerminalTabTitleMode` | `settings terminal-tab-title VALUE` | Persists what every client's terminal tabs show. |
| `SetKeepAwake` | `settings keep-awake VALUE` or `settings keep-awake-on-battery VALUE` | Changes the [Linux sleep policy](waking-computers.md#keep-a-linux-computer-awake) for one power source. |
| `EnableAutostart` | `settings autostart enable` | Enables native login startup and persists the preference. |
| `DisableAutostart` | `settings autostart disable` | Disables native login startup and persists the preference. |

`settings get` reports both configured and active terminal lifecycles, icon theme, terminal tab title mode, `keep_awake`, `keep_awake_on_battery`, and autostart.
[System-setting models](../crates/mimux-models/src/system_settings.rs) own accepted selections.
The existing top-level `autostart enable/disable` commands also work when the server is stopped; `settings autostart` calls the PWA's RPCs through the running server.

## Push: three database mutations

[Browser owner](../crates/mimux-browser/src/views/settings/push_device.rs), [RPC contract](../crates/mimux-wire/proto/mimux/v1/push_notification_service.proto), [CLI owner](../crates/mimux-cli/src/push.rs).

| RPC | CLI action | Effect |
| -- | -- | -- |
| `GetPushNotificationServerKey` | `push key` | Creates the persisted VAPID key pair on first use and returns the public key. |
| `RegisterPushSubscription` | `push register JSON` | Saves or updates a subscription. |
| `UnregisterPushSubscription` | `push unregister ENDPOINT` | Removes a subscription; an absent endpoint succeeds. |

Register payloads contain `endpoint`, `app_origin`, `p256dh`, and `auth`.
Key material uses JSON byte arrays.
[Push models](../crates/mimux-models/src/push_notifications.rs) validate endpoints, origins, and key shapes.
The CLI manages server subscription records; browser permission and service-worker registration belong to the browser.

## Connections: five database mutations

[Browser owner](../crates/mimux-browser/src/views/connections/connections_view.rs), [pairing browser owner](../crates/mimux-browser/src/views/connections/authentication_gate.rs), [RPC contract](../crates/mimux-wire/proto/mimux/v1/connection_service.proto), [CLI owner](../crates/mimux-cli/src/connections.rs).

| RPC | CLI action | Persisted effect |
| -- | -- | -- |
| `IssuePairingCredential` | `pair [--via local/tailscale] [--origin ORIGIN] [--passcode-stdin]` | Creates an expiring grant and replaces unused grants for the same origin; with a passcode, the grant keeps its hash for the device it pairs. |
| `PairDevice` | `devices pair JSON [--origin ORIGIN]` | Consumes the grant and creates a paired-device record, with its passcode when the grant has one. |
| `RevokePairedDevice` | `devices revoke ID` | Removes the device and closes its active connections. |
| `SetPairedDevicePasscode` | `devices passcode set ID` | Stores a hash of the device's new passcode and a fresh unlock key, which replicate with the device, and closes its active connections. |
| `ClearPairedDevicePasscode` | `devices passcode clear ID` | Records when the device's passcode was cleared, which replicates with the device, and closes its active connections. |

Use `devices list --json` and `pair --json` for the existing connection reports; `devices list --json` marks a device that needs a passcode with `passcode_required`.
Only this computer's own clients may call `pair --passcode-stdin` and `devices passcode`; [Devices with a passcode](connections.md#devices-with-a-passcode) describes how they take the passcode and what it locks.
For native loopback pairing, issue a local grant, extract its credential from the URL fragment, then exchange it:

```sh
mimux pair --via local --json
mimux devices pair '{"credential":"123456","label":"CLI"}'
```

The exchange returns `id` and the `cookie` response header as JSON.
The cookie authenticates that device's later API requests.
The grant must match the contacted loopback server; an explicit device origin must satisfy the server's site checks.
[Connection security](../crates/mimux-server/src/connections.rs) and [pairing operations](../crates/mimux-application/src/connections) own those checks.

## Other browser actions and reads

| RPC or action | State boundary | CLI access |
| -- | -- | -- |
| `CreateProjectTerminalSessions` | Creates session processes or logical sessions through the selected terminal lifecycle; no database write. A machine without the project's directory refuses with `PROJECT_CHECKOUT_MISSING`, naming itself, which the CLI exits as not found. | `project sessions ID SESSION...` |
| `StartScratchTerminalSession` | Starts a session outside every project, on this machine or a configured host, in a directory the request names there or else the home directory there, through the selected multiplexer; no database write. A host whose Mimux predates `--dir` refuses a directory rather than starting in its home directory. | `terminal scratch BASE [--dir DIRECTORY] [--host HOST]`; with `-- COMMAND...`, it starts the session through `RunTerminalCommand` and types the command once the shell answers |
| `DeleteTerminalSession` | Terminates the session process and clears in-memory recent-file state; no database write. | `terminal delete SESSION [--host HOST]` |
| `WakeRemoteHost` | Sends a configured host's Wake-on-LAN packet on this machine's network when it is the host's home network, as [Wake a computer](waking-computers.md#wake-a-computer) describes; no database write. | `wake HOST [--wait]` |
| `UploadFile` | Creates a filesystem file without overwriting. | `file upload SOURCE --to DIRECTORY [--name NAME]` |
| `UploadProjectFile` | Writes to the project upload destination on this machine or a configured host, creates it if needed, handles collisions, and maintains `.mimux/.gitignore`. | `project upload ID SOURCE [--to DIRECTORY] [--name NAME]` |
| `EnableTailscaleAccess`, `DisableTailscaleAccess` | Changes the external Tailscale Serve mapping; no Mimux database write. | `tailscale enable/disable` |
| `ListTerminalSessions`, `CheckTerminalSession` | Reads the selected terminal lifecycle, or a configured host's latest listing. | `terminal list [--host HOST] --json`, `terminal check SESSION [--host HOST]` |
| `GetUploadFileConstraints` | Reads upload constraints. | `file constraints` |
| `ListApps` | Reads the configured local apps and connects to each socket without starting it. | `apps list [--json]` |
| `ListTrackedTasks`, `GetTaskSessionOptions`, `DraftTrackedTask` | Reads this machine's pwf through its `pwf` command, as [Backend](agents/backend.md#pwf-tasks) describes; no database write. | mimux-gui, and the browser's session panel for `GetTaskSessionOptions`; no CLI command, since `pwf task list`, `pwf session-options`, and `pwf task add --dry-run` answer directly. |
| `AddTrackedTask` | Adds a pwf task through this machine's `pwf` command at most once per request ID; no database write. | mimux-gui; no CLI command, since `pwf task add` adds directly. |
| `MountApp` | Creates an in-memory grant for the calling device, or reuses its live one for the same app and project, and may run the app's start command; no database write. | Browser app frames; no CLI command, since a grant serves one frame. |
| `GetProfileFileScope`, `ListDirectory`, `SearchFiles`, `ReadFile` | Reads file scope or the filesystem. | PWA RPCs; this mutation API does not add file browsing commands. |
| `GetPairingStatus`, `GetConnectionAuthentication`, `OpenStreamConnection` | Reads pairing/authentication state or creates transient stream connection state. | Existing client/connection flows; tabs list uses stream bootstrap. |
| `UnlockDevice` | Checks a passcode device's passcode against this box's attempt limit and answers an unlock token; no database write. | The browser's lock screen; no CLI command, since this computer's own clients are never locked. |
| `GetWorkspaceReplication`, `SyncWorkspacePeers` | Reads this box's workspace store and how it replicates each joined host, or reconnects them; this computer's own clients only. | `workspace status [--json]` |
| `JoinWorkspace` | Makes a configured host a copy of this box's workspace, keeping only the host's paired devices and their passcodes, which this box takes too, after both boxes rehearse their writes and both databases are backed up, then joins it; a dry run only reports; this computer's own clients only. | `workspace join HOST [--dry-run] [--json]` |
| `AdoptWorkspace`, `BackUpDatabase` | Makes this box a copy of a host's workspace, keeping its paired devices and their passcodes, and joins the host, or only rehearses that; or copies the database into `backups`; this computer's own clients only. | `workspace adopt HOST [--rehearse]`, run by `join` on the other box; `workspace backup [--label LABEL] [--json]` |
| `LeaveWorkspace` | Stops replicating a host on this box only, keeping the workspace; this computer's own clients only. | `workspace leave HOST` |
| Theme, hidden-files visibility, device push permission, keyboard state, terminal selection, tours, navigation | Browser storage, browser APIs, or transient UI state. | No server database mutation to expose. |
| Terminal input, resize, activity, quick-read streams | PTY or in-memory stream state; terminal input can have shell-defined effects. | `terminal attach SESSION` on supported native platforms. |

`apps list --json` returns [a report](../crates/mimux-cli/src/apps.rs) with `schema_version: 1` and an `apps` array. Each entry has an `id`, `name`, `state` and `start_command`.
The state is `ready`, `stopped`, `starting`, `start_failed` or `unreachable`. The start command is an array of arguments or `null`.

A project upload given `--to` fails with a conflict when the project's destination no longer matches it; without `--to`, it uses the current destination.
An upload `SOURCE` of `-` reads standard input and requires `--name`.
The CLI uploads through its own server; the RPC's `host` reaches another host by running this command there, as [the Files guide](agents/files.md#browsing-and-uploads) describes.
Session creation can partially succeed and reports already-created session names on failure.
[File commands](../crates/mimux-cli/src/file.rs) bound upload reads, and [terminal commands](../crates/mimux-cli/src/terminal.rs) preserve session-process semantics.

## Terminal panes

Agents and scripts use these RPCs through the [pane commands](../crates/mimux-cli/src/terminal/panes.rs). The web app doesn't call them.
The commands leave the database unchanged. Pass `--host HOST` to send a request to Mimux on a configured host. See [Terminal](agents/terminal/panes.md#reading-and-typing-into-panes) for details.

| RPC | CLI action | Effect |
| -- | -- | -- |
| `ListTerminalPanes` | `terminal panes [--json]` | Reads every tmux pane: session and attached clients, pane ID, window, active pane, process, foreground command and whether it is a shell, directory, and title. |
| `CaptureTerminalSession` | `terminal capture SESSION [--pane %N] [--lines N] [--json]` | Reads a pane's screen, or its last lines of history and screen, as plain text. |
| `SendTerminalInput` | `terminal send SESSION [TEXT] [--key KEY]... [--enter] [--pane %N]` | Types literal text, then tmux-named keys such as `C-c` or `Escape`, then Enter, into a pane, whatever it runs. |
| `RunTerminalCommand` | `terminal run (--project ID \| --scratch BASE \| --session SESSION) [--dir DIRECTORY] [--allow-busy] [--json] -- COMMAND...` | Types one command line and Enter into a new project or scratch session's shell, or a running session's pane when it runs a shell or `--allow-busy` is given. |

`terminal capture` prints the text and reports dropped lines on stderr; its `--json` report holds `session_name`, `pane_id`, `text`, and `truncated`.
`terminal run` joins the words after `--` with spaces and types them into the shell as written, so the shell expands and splits them again; quote for the shell, not only for the calling one.
Its `--json` report holds `session_name`, `pane_id`, and `created`; pane IDs print as tmux's `%N`.
Without `--allow-busy`, a session whose pane runs something other than a shell refuses the command as a conflict, with the reason `TERMINAL_SESSION_BUSY`.
[Input values](../crates/mimux-models/src/terminal/pane_input.rs) own the key names and text and command bounds, and [the capture operation](../crates/mimux-application/src/terminal/capture_terminal_session.rs) its byte bound.

## Resource monitors

[RPC contract](../crates/mimux-wire/proto/mimux/v1/resource_monitor_service.proto), [CLI owner](../crates/mimux-cli/src/monitor.rs).
Recordings live in the server's state files rather than its database, and the PWA does not show them; [Backend](agents/backend.md#resource-monitors) owns sampling, storage, limits, and report thresholds.

| RPC | CLI action | Effect |
| -- | -- | -- |
| `StartResourceMonitor` | `monitor start [--for DURATION] [--every INTERVAL] [--label LABEL]` | Starts a recording and prints it, read back through `GetResourceMonitor`. |
| `ListResourceMonitors` | `monitor list` | Reads the kept recordings, newest first. |
| `GetResourceMonitorReport` | `monitor report ID [--top N]` | Reads the server's text report of the samples so far, running or ended, with each client's traffic over them. |
| `StopResourceMonitor` | `monitor stop ID` | Ends a running recording as stopped; its samples stay readable. |
| `GetResourceMonitor` | `monitor wait ID` | Polls until the recording ends and prints it. |
| `GetResourceSnapshot` | `monitor snapshot [--top N]` | Samples now, measuring CPU over about a second, with each client's traffic since the server started, without recording. |
| `ListClientEvents` | `monitor clients [--since DURATION] [--device ID]` | Reads what paired browsers reported in that stretch, 24 hours unless `--since` says otherwise, by device with each one's tally, earliest first. |

Specify durations in whole seconds, minutes, hours or combinations such as `30s`, `90m`, `2h` or `1h30m`. The `clients` command also accepts days, as in `14d`. See the [monitor commands](../crates/mimux-cli/src/monitor.rs) for defaults.
The server stores client events in its database. Each device can see its own events in Connections. [Backend](agents/backend.md#diagnostics) describes the event fields and retention period.
`wait` exits 0 when the recording finished and 3 when it was stopped or interrupted, continues polling across server restarts, and fails as unavailable if the recording runs well past its deadline. If the server could not answer, the failure includes its last error.
Agents run it as a background process and read the report once it returns.
`--json` returns a versioned report, `schema_version: 2`, holding `monitor`, `monitors`, `report`, or `snapshot` records, or for `clients` `devices` with each one's `tally` and `events`, whose `fields` hold [the kind's own fields](../crates/mimux-wire/src/client_event_fields.rs), with RFC 3339 times, while `stop --json` returns the acknowledged `id`.

```sh
mimux monitor start --for 2h --every 30s --label tmux-audit
mimux monitor wait a1b2c3d4
mimux monitor report a1b2c3d4 --top 5
```

## Phone card

[Browser owner](../crates/mimux-browser/src/views/phone_card/phone_card_switch.rs), [RPC contract](../crates/mimux-wire/proto/mimux/v1/phone_card_service.proto), [CLI owner](../crates/mimux-cli/src/phone_card.rs).
None writes the database, and they act on the machine whose server answers; [the phone card guide](phone-card.md) sets up its optional PushWard key, and [Backend](agents/backend.md#phone-card) owns what the card shows, when it ends, and its key file.

| RPC | CLI action | Effect |
| -- | -- | -- |
| `TurnOnPhoneCard` | `phone-card on [--json]` | Shows the card on the owner's phone, answering once the card service took it or refused; a card that shows stays as it is. |
| `TurnOffPhoneCard` | `phone-card off [--json]` | Takes the card off the phone, answering after the first attempt; the server retries one that failed, and `status` keeps the failure until the card is off. |
| `GetPhoneCard` | `phone-card status [--json]` | Reads whether the card shows and until when, the updates left this month, and the last failure. |

`on` exits as unavailable when the card stays off, printing the state and the reason, and fails as unavailable on a machine without a key.
`--json` returns a report with `schema_version: 1`, `state` (`unconfigured`, `off`, or `on`), `until`, `updates` (`left` and `resets_at`), and `last_failure` (`kind` and `message`). Timestamps use RFC 3339. The report uses `null` for missing `until`, `updates`, or `last_failure` values and for `left` when the card service has no update limit.

## Concurrency and verification

The CLI forwards observed profile names, membership, appearance/layout selections, action configurations, and control revisions.
It does not fetch a newer precondition to overwrite concurrent edits or retry mutations automatically.
The existing RPCs decide whether a retry that already reached the requested state succeeds.
Fetch current state after ambiguous transport failure before preparing a different edit.

[Executable parser tests](../crates/mimux-cli/tests/cli.rs) cover malformed payloads, nested unknown fields, required preconditions, IDs, help, and rejection before configuration/network effects.
[Distribution integration tests](../crates/mimux/tests/installation.rs) drive the actual CLI and server with a migrated disposable database and native-service fixtures.
They verify mutation readback, stale-write conflicts, selected idempotent retries, restart persistence, saved-tab snapshots, pairing/revocation, VAPID-key persistence, subscriptions, and upload outcomes.
The repository's finishing gates remain `just fmt`, `just check`, and `just test`.
