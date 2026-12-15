# Backend work

Use [Architecture](architecture.md) for crate ownership and operation boundaries.
This guide covers adapters and shared runtime contracts.

## Server and adapter boundaries

[Server instructions](../../crates/mimux-server/AGENTS.md) own endpoint, event, and lifecycle rules; [infrastructure instructions](../../crates/mimux-infra/AGENTS.md) own adapters and store coordination.
[Outbound traffic](../outbound-traffic.md) lists each flow that leaves the machine, what it carries, and its switch; update it with a change that adds a flow or changes one's payload, destination, or switch.
[The client build](../../xtask/src/verbs/client.rs) precompresses [eligible files](../../xtask/src/verbs/client/precompress.rs) to brotli and zstd; [the asset handler](../../crates/mimux-server/src/http/assets.rs) serves and negotiates them without runtime compression.
An optimized server binary embeds them, and a debug one reads its checkout's client build at each request, from the directory its `main` names with [`embedded_client!`](../../crates/mimux-server/src/lib.rs).

## Local socket

mimux-server serves gRPC on two listeners: the loopback TCP listener, behind bearer authentication and with gRPC-Web, for the browser and paired devices, and [the local socket](../../crates/mimux-server/src/local_socket.rs) for this user's own clients: the `mimux` CLI, the MCP server, mimux-gui, mimux-pet, and the modules' clients, such as `pwf`, `pwf-nvim`, `pwf-mcp`, `gtl` and gtl's terminal UI.
The socket serves core's services and those of every module that started, with health and reflection; its private directory and socket permissions admit only this user, so its requests act as this computer's own, without a credential.
On the TCP listeners, [connection security](../../crates/mimux-server/src/connections.rs) requires a credential by default, including for module services. File preview and app paths carry grants as their credentials.
Requests without a credential can reach the listed pre-pairing RPCs, the client asset fallback (`GET`, `HEAD` and `OPTIONS`) and [Android app releases](#android-app-releases).
A device with a [passcode](../connections.md#devices-with-a-passcode) is locked unless its request carries an unlock token for it in the `Mimux-Unlock` header; a locked device reaches only the routes connection security lists for it, and every other route refuses it with `DEVICE_LOCKED`, or with HTTP 403 and `Mimux-Error-Reason: device_locked` outside gRPC. An unlocked device's access ends when its token expires, and with it the streams, app pages, and file previews opened under it.
[The passcode adapter](../../crates/mimux-infra/src/connections.rs) owns the passcode hash and the unlock token's encoding, [the attempt limiter](../../crates/mimux-server/src/connections/unlock_attempts.rs) the wrong passcodes each box allows, [the pairing limiter](../../crates/mimux-server/src/connections/pairing_attempts.rs) the pairing attempts each client and every client together may make, [the loopback host check](../../crates/mimux-server/src/connections/loopback_hosts.rs) the hosts the loopback listener answers and how it learns this box's Tailscale name, [the LAN host check](../../crates/mimux-server/src/connections/lan_hosts.rs) the hosts the LAN listener answers and how often it reads this computer's LAN addresses, and [the wake relay certificate reader](../../crates/mimux-server/src/wake_relay_certificates.rs) how often the server reads the configured wake relay's certificates, which it passes on with the relay's address.
A port names one whole server instance, so the socket follows the port as the loopback listener does.
[The local transport](../../crates/mimux-local-transport/src/lib.rs) owns the endpoint: `<port>/mimux.sock` in `MIMUX_RUNTIME_DIR`, else in `mimux` under the user's runtime directory, such as `$XDG_RUNTIME_DIR/mimux/7681/mimux.sock`, or on Windows a per-user named pipe whose name carries the port. Hermetic servers bind the same per-port endpoint, so `xtask up`'s server is the instance on its port.
[Its instance selection](../../crates/mimux-local-transport/src/instance.rs) applies the [port precedence](../connections.md) for every client of the socket, and [mimux's local server connection](../../crates/mimux-client/src/local_server.rs) connects mimux's own clients to the socket of the port it selects; `pwf` and `gtl` take a global `--port`, which their terminal UIs follow and which they hand to the processes they start, such as editors and agents, as `MIMUX_PORT`.
A server hands its own port the same way to the terminals it starts on tmux, herdr-core, or direct shells, including those its session picker starts, when [the clients in them](../../crates/mimux-models/src/terminal/instance_port.rs) would otherwise select another: the port the [precedence](../connections.md) yields without `--port` and `MIMUX_PORT`, from the configuration the server reads. A server on that port sets nothing, so the installed server's long-lived terminals follow a later `mimux setup` to another port.
A client whose instance has no socket fails with an error naming the port rather than reaching another instance; pwf's [`socket_path`](tasks/settings.md#box-local-client-configuration) overrides the endpoint.
Test harnesses that start servers point `MIMUX_RUNTIME_DIR` into their own directory, so their instances stay off the user's runtime directory.
[The gRPC composition](../../crates/mimux-server/src/grpc.rs) builds each listener's routes with admission limits of their own, so the modules' long-lived streams on one listener leave the other its own, and stamps the socket's health answers with pwf's release, which pwf's clients require.
When the socket cannot be bound, such as while another server holds it, the server serves on the loopback listener alone and logs why.
Terminal and other WebTransport streams stay on the loopback side: a client that opened its stream connection over the socket presents its instance's loopback origin, `http://127.0.0.1:<port>`, to the stream listener. Pairing a device through `mimux devices pair` uses the loopback listener with the host credential, since pairing reads the browser origin only that listener carries.

## Android app releases

[The HTTP router](../../crates/mimux-server/src/http.rs) serves two [read-only routes](../../crates/mimux-server/src/http/android_app.rs). Connection security exempts `GET` and `HEAD` on these two matched routes from pairing and unlocking. This applies on loopback (including Tailscale Serve) and the optional LAN listener. The listeners still check the host.
Keep private data out of these routes. The phone gets [its computer list](android.md#the-computer-list) separately, and Android checks the [release signature](android.md#release-key) before replacing the app.

- `/android-app/release` returns [JSON](../../crates/mimux-wire/src/android_app.rs) with the current version name, version code and APK sizes by CPU architecture (ABI).
- `/android-app/releases/{version_code}/{abi}` streams that release's APK for the requested ABI.

Both send `Cache-Control: no-store`. Missing releases and APKs return 404, including when a newer release has replaced the one a phone requested. A store error returns 500.
[The local `mimux-server android-app publish` command](../../crates/mimux-server/src/android_app.rs) [refuses an older version code](../../crates/mimux-application/src/android_app/publish_android_app_release.rs) and accepts a retry of the current code when the version name, ABIs and APK contents match. A competing publisher that finds the store busy or changed must retry.
[The store](../../crates/mimux-infra/src/android_app_releases.rs) writes the APKs under [the data root](../../crates/mimux-server/src/paths.rs) in `mimux/android-app/`, replaces `release.json` by rename and removes superseded APKs. The server reads the file on request, so publishing needs no restart.

## Diagnostics

[Observability](../../crates/mimux-server/src/observability.rs) owns the server subscriber, JSONL output, stderr routing, and `MIMUX_LOG` filter.
[Path resolution](../../crates/mimux-server/src/paths.rs) owns installed and hermetic log locations.
For `just up`, inspect `.run/dev-state/logs/mimux-server.jsonl`; set `MIMUX_LOG=debug` before startup to include routine scans.

[Child-process logging](../../crates/mimux-infra/src/child_process_log.rs) records commands, pids, signals, and exit status at adapter boundaries.

Each paired browser page reports how it started, and the server logs a `client page started` event with its device.
[Page starts](../../crates/mimux-browser/src/views/connections/page_start.rs) own the session-storage marker that separates a page that ended without unloading, as when iOS ends its process, from one the app or the user replaced, with the app's reason.

Each page also keeps [a client event log](../../crates/mimux-browser/src/shared/client_events.rs): its starts, hides, and returns, its stream session opens with their bootstrap and handshake times, failed opens by stage, opens it gave up or left pending as it hid with their stage and time, closes with their code and reason or the browser's words for a lost connection, sessions it gave up as unresponsive with why, terminal stream opens that failed with their stage and time, terminals that stopped connecting with why, moves to another box with their cause, boxes that said they go down, service-worker fallbacks, logged errors, and panics, each with whether the page was in the foreground and the box it concerns.
A connection lost, or given up as unresponsive, carries where [the page was when it was dropped](../../crates/mimux-browser/src/shared/client_events/page_presence.rs), since a page frozen while hidden hears of the drop around its return.
Logs of pages that recorded such a drop as in the foreground stay as sent; [the tally](../../crates/mimux-models/src/connections/client_event/summary.rs) of the CLI, the MCP tool, and the connection log counts it as hidden from the return beside it, while each listed event shows what the page sent.
The log stays in browser storage, within [its bound](../../crates/mimux-browser/src/shared/client_events/pending_log.rs), until the box the app calls receives it through `ReportClientEvents`, which [the uploader](../../crates/mimux-browser/src/views/connections/client_event_upload.rs) calls while the device is paired; so each box keeps the events sent while the app called it.
[Recording](../../crates/mimux-application/src/connections/record_client_events.rs) keeps them once per event key in core's `client_event` table, with [the fields of each kind](../../crates/mimux-wire/src/client_event_fields.rs) as JSON, and prunes them by [the age and count bounds](../../crates/mimux-models/src/connections/client_event.rs) as reports arrive; the table is machine state, left out of replication and portable snapshots.
`ListClientEvents` reads them for [`mimux monitor clients`](../cli-api.md#resource-monitors), the MCP `monitor` tool's `clients` action, and the connection log in Connections.
A panic records itself, quoted text left out of its message, and shows [a reload notice](../../crates/mimux-browser/src/shared/panic_notice.rs) built from plain document nodes, since the panic ended the application's rendering; the next page sends the event, and the server also logs a `client page panicked` warning.
`just e2e-client-events` checks the log, the notice, the connection log, and where losses around a return were lost in headless Chromium.

## Claude and Codex usage

[The usage monitor](../../crates/mimux-server/src/claude_usage.rs) keeps each Claude and Codex account's plan usage in [its ledger](../../crates/mimux-models/src/claude_usage/ledger.rs) and streams it as `WatchUsage`.
Status lines report usage through `ReportClaudeUsage` from any session on the machine.
The fetcher runs one worker per account [`usage.accounts`](../../crates/mimux-infra/src/claude_usage/accounts.rs) lists, and none without a list, because each refresh starts the account's own harness program.
[The refresh operation](../../crates/mimux-application/src/claude_usage/refresh_claude_usage.rs) owns refresh and backoff; the ledger owns staleness, and the monitor republishes when a sample or failure turns out of date or a window resets.
[The adapter](../../crates/mimux-infra/src/claude_usage.rs) reads no login: a Claude account reads through [its own `claude`](../../crates/mimux-infra/src/claude_usage/claude_code.rs), sent the Agent SDK's `get_usage` control request with hooks disabled and the OAuth and API key variables removed, so it answers with the account's own login.
A Codex account, which `harness = "codex"` lists, reads through [its own `codex app-server`](../../crates/mimux-infra/src/claude_usage/codex_app_server.rs) with `CODEX_HOME` set to the account's home and the API key variables removed; it places each rate-limit window by its length, since a plan with only a weekly limit reports it first.
Hermetic mode uses [the null adapter](../../crates/mimux-infra/src/hermetic.rs).

## Phone card

The phone card is an iPhone Live Activity, a Lock Screen card that updates in place, with the threads to review, waiting, and failed on every box; [the card model](../../crates/mimux-models/src/phone_card.rs) orders its tiles, puts those that need the owner first, and holds counts alone, with no names or agent text.
An agent [whose failed turn mimux continues](terminal/agents.md#agent-status) does not count as failed.
[The server's worker](../../crates/mimux-server/src/phone_card/worker.rs) shows the card while [the phone card service](../../crates/mimux-wire/proto/mimux/v1/phone_card_service.proto) has it on, and the stream `WatchPhoneCard` carries its state; the card is off when the server starts, and ends as it stops.
While the card shows, the worker follows every host's agents, [holding a lost host's last ones](../../crates/mimux-application/src/phone_card/remote_agents_hold.rs) for a while so a restart of either server does not move the counts.

[The send policy](../../crates/mimux-application/src/phone_card/send_policy.rs) decides when to send, end, or stop, and owns the spacing, the sends an hour, the card's duration and idle end, and the updates kept in reserve to end it.
Turning the card on reads the updates left this month from the card service, and each request since counts as one, including those that may have arrived; the lower of the two counts holds within a month.
Turning it on is refused while a rate limit's wait lasts or the hour's sends, starts and ends included, are used up; both span cards, until the server stops.
A failure that may pass is retried with growing waits, any other ends the card, and both keep their reason in the state clients read; agent tracking does not depend on either.
An end that did not arrive, or that of a start that may have, stays pending after its request is answered: the worker retries it, whatever the hour's sends, until it arrives, cannot arrive, or the card goes stale, and a card turned on meanwhile replaces it.

[The port](../../crates/mimux-application/src/ports/phone_card_publisher.rs) takes a provider-neutral card, and [its adapter](../../crates/mimux-infra/src/pushward.rs) publishes through PushWard, an optional integration [the phone card guide](../phone-card.md) sets up, with [the key](../../crates/mimux-infra/src/pushward/key.rs) in the file [`[phone_card] key_file`](../../crates/mimux-infra/src/pushward/key_file.rs) names, which each request reads again and which must be readable by its owner alone.
PushWard ends a card that its server stopped updating.
Without the key file the state is unconfigured, clients hide the card, and nothing is contacted; opening the stream or reading the state looks for the file again.
Hermetic servers have no publisher, and tests use a stand-in HTTP server.

## pwf tasks

[The task tracker](../../crates/mimux-server/src/tasks_module/tracker.rs) answers [the task tracker port](../../crates/mimux-application/src/ports/task_tracker.rs) through the tasks module in process: one instance on [the server's state](../../crates/mimux-server/src/state.rs), shared by the agent monitor, which names agents' linked tasks, and by [the task tracker service](../../crates/mimux-wire/proto/mimux/v1/task_tracker_service.proto).
Each call goes through the module's own handler for the matching pwf request, so adds keep pwf's mutation guard, request replay, and change log: the active tasks of every project come from `ListTasks` a bounded number of pages at a time, the choices `pwf session` accepts from pwf's session settings through the [session options](../../crates/pwf-models/src/session/options.rs) `pwf session-options` lists, an add from `CreateTask` with the client's request ID, so a retry returns the first task instead of adding another, and a draft from `RenderTaskShorthand`, which adds nothing.
[The task model](../../crates/mimux-models/src/task_tracker.rs) owns the shorthand and request ID rules the server checks first, and cuts each body, a draft's included, to its preview bound on a character boundary.
A listed task whose fields do not parse is left out and counted, and the options leave out agents and efforts mimux does not know.
While the tasks module has not started, every call fails as unreachable; an added task the module cannot read back fails as unconfirmed, and a retry with the same request ID returns it.

## Resource monitors

Resource monitors record what this machine's multiplexer, each session's processes, mimux-server, mimux-gui, and the system use, and what the server exchanges with each client, so an agent can look for optimization chances over a stretch of work.
The multiplexer is the lifecycle's: the tmux server with its clients, or herdr-core's core with its holders, the processes that run its terminals' programs.
[The service contract](../../crates/mimux-wire/proto/mimux/v1/resource_monitor_service.proto) and [`mimux monitor`](../cli-api.md#resource-monitors) expose them on this machine only.

[The reader](../../crates/mimux-infra/src/resource_monitors.rs) scans every process's `/proc/<pid>/stat` with the system's load and memory, and the multiplexer's layout: under the tmux lifecycle, [one tmux client run](../../crates/mimux-infra/src/tmux/resource_layout.rs) that lists the server's panes and clients, and under the herdr-core lifecycle, [one connection to the core's socket](../../crates/mimux-infra/src/herdr_core/resource_layout.rs) that asks for the core, its holders, and its terminals and, unlike `hc`, starts no core when none runs.
The direct-shell lifecycle and hermetic servers record no multiplexer figures, and servers on other platforms report monitors as unavailable.
When the multiplexer fails or does not answer in time, the sample keeps its system and process figures and marks its multiplexer server and session figures missing, which reports and snapshots note.
herdr-core does not count a terminal's viewers, so its samples and reports hold no client counts, and the observation of sessions without clients leaves its sessions out.
[Sampling](../../crates/mimux-models/src/resource_monitors/sample.rs) gives each process to its nearest owning ancestor: a pane's process or herdr-core terminal's program for that session, mimux-server, or a mimux-gui process; the multiplexer's server and holders count only as themselves, even when mimux-server started them.
A group's CPU share sums what each process it holds now used since the previous sample, with the children it reaped meanwhile less what they had used by then, so builds of short-lived processes count and a pane that moves to another session brings only its time since; a process's share counts its own time, and resident memory sums count shared pages once per process.
The same module bounds the sessions and top processes one sample keeps.

[The traffic tally](../../crates/mimux-server/src/traffic.rs) counts what the server exchanges with each client: each WebTransport stream's frames, headers included, under the kind its `StreamOpen` request names; each HTTP request's and response's body bytes under its gRPC method, or as other HTTP, including requests connection authentication rejects; and each WebTransport connection's own QUIC statistics: UDP datagrams and bytes each way, ACK frames, and lost packets.
A client is the paired device whose credential it sent, otherwise its address, which `X-Forwarded-For` names when a proxy on this machine such as Tailscale Serve forwards the request, with this machine's own peers counted as local.
What closed connections, streams, and calls exchanged stays in the running totals.
[The traffic model](../../crates/mimux-models/src/resource_monitors/traffic.rs) bounds the clients and routes the tally keeps apart, counting later ones together, and gives each sample the change since the previous one, none in the first after a start or resume; a report sums the intervals and names each client's busiest, and a snapshot shows the totals since the server started.

[The server runtime](../../crates/mimux-server/src/resource_monitors.rs) runs one sampling task per running recording on the recording's interval grid, timed by the monotonic clock so a step of the system clock neither stretches nor shortens it, serializes starts, and stops the tasks as soon as serving ends without ending their recordings, refusing starts from then on.
[The store](../../crates/mimux-infra/src/resource_monitors/recording_files.rs) holds [an advisory lock](../../crates/mimux-infra/src/resource_monitors/directory_lock.rs) on the monitors directory for the server's life, so a second server sharing the state directory keeps no recordings and reports monitors as unavailable, naming the holder's process.
When the server starts, [the resume operation](../../crates/mimux-application/src/resource_monitors/resume_resource_monitors.rs) resumes a recording without an ending while its deadline is ahead, leaving a gap the report notes, and otherwise ends it as interrupted at its last sample.
[The schedule model](../../crates/mimux-models/src/resource_monitors.rs) owns duration, interval, interval-count, running, and retention limits; [the start operation](../../crates/mimux-application/src/resource_monitors/start_resource_monitor.rs) enforces the running limit and deletes the oldest ended recordings beyond those kept, along with every recording the store cannot read.

[Recording files](../../crates/mimux-infra/src/resource_monitors/recording_files.rs) keep one `<id>.jsonl` per recording in the `monitors` directory beside the server log, as [path resolution](../../crates/mimux-server/src/paths.rs) places it: a `monitor` line with the plan, a `sample` line per sample, and an `ended` line.
The store reads each recording's summary from its file once and keeps it in memory through its own writes, so getting, listing, and `mimux monitor wait` read no files; reports read the recording's file.
A sample line that a crash cut short costs only itself, while a recording whose `monitor` line it cut short is unreadable and waits for the next start to delete it; reading a recording restores the sample bounds.
A recording stops taking samples short of the file size bound and ends as interrupted.
[Reports](../../crates/mimux-models/src/resource_monitors/report.rs) are a pure function of the samples and own the observation thresholds; the server renders their compact text, which `mimux monitor report` prints for agents, and [snapshots](../../crates/mimux-models/src/resource_monitors/snapshot.rs) render one instant the same way.

## Database lifecycle

Each module keeps its own migration catalog and ledger table in the one database: core's [catalog](../../crates/mimux-migrator/migrations) records in `_sqlx_migrations`, the git module's [catalog](../../crates/mimux-migrator/migrations_git) in `_sqlx_migrations_git`, and the tasks module's [catalog](../../crates/mimux-migrator/migrations_tasks) in `_sqlx_migrations_tasks`; [the migrator](../../crates/mimux-migrator/src/lib.rs) applies them in that order.
Each catalog owns its gapless version sequence and schema changes, and a module's tables carry its prefix, such as `git_` or `tasks_`.
`just check` lints SQL with Sqruff under [its SQLite configuration](../../.sqruff), and `just fmt` formats it, reformatting a migration only while it is new or changed against HEAD so that committed migrations keep their checksums.
[`.sqruffignore`](../../.sqruffignore) leaves byte-identical the migrations from before Sqruff and the schema snapshots `just infra schema` generates.
[Infrastructure instructions](../../crates/mimux-infra/AGENTS.md) own schema refresh and online query-check commands.

SQLx checks queries online against the disposable database prepared by [database setup](../../xtask/src/verbs/database.rs).

Infrastructure applies the embedded catalog while constructing the runtime pool, before binding listeners or reading application state; the server then records its machine name in the database, as [Terminal](terminal/tabs.md#tab-intent-and-navigation) describes.
A database lock serializes startup; each SQLx migration is transactional, and ledger validation rejects dirty, unknown, or changed entries in either ledger.
The installed server migrates its database on startup; there is no separate installed migrator.
When [setup](cli.md#configuration-and-lifecycle) left first-run choices and no database exists, [first start](../../crates/mimux-server/src/process_root/first_run.rs) migrates a temporary database beside the destination, applies the choices through the settings, profile and project operations, and installs the completed database without replacing an existing one.

Core's projects are the one project list, which the tasks and git modules read through their project catalogue ports and keep only their project settings beside.
On each start, each module registers in core the projects only it knew, from its `<module>_legacy_projects` table, through [the tasks catalogue](../../crates/mimux-server/src/tasks_module/catalogue.rs) and [the git catalogue](../../crates/mimux-server/src/git_module/catalogue.rs).

## Application database stores

The process shares one [SqliteAppDb](../../crates/mimux-infra/src/app_db.rs) per database.
[AppDb](../../crates/mimux-application/src/ports/app_db.rs) composes feature capabilities, explicit write transactions, and read transactions that see one state of the database without waiting for writers; [project store contracts](../../crates/mimux-application/src/projects/project_store.rs) define the project projections and persistence operations.
[ProjectCache](../../crates/mimux-infra/src/projects/project_cache.rs) shares an immutable, sorted committed snapshot for `get` and `list`.
Mutation preconditions use the supplied write transaction so they see earlier writes in that transaction.
All runtime project changes, including foreign-key effects from layout deletion, go through the shared stores.
Projects hold the catalogue fields boxes and agents read beside their terminal and file settings: a git remote, a personal or work affiliation, groups in `project_group`, whether full exports include them, how a pause selected them (`paused_by`), and when they left management (`unmanaged_at`).
[ProjectStatus](../../crates/mimux-models/src/project.rs) combines pause and management, reads that show projects exclude both, and [one visibility owner](../../crates/mimux-application/src/projects/project_visibility.rs) hides and restores profile positions and saved tabs for pausing, resuming, and management changes alike.
[Deleting a project](../../crates/mimux-application/src/projects/delete_project.rs) drops, in the same write, the rows the hosted modules keep for it, through [ProjectModuleRows](../../crates/mimux-application/src/ports/project_module_rows.rs), which [the server implements](../../crates/mimux-server/src/project_module_rows.rs) with the tasks and git modules' own deletions; an ID only a module still holds counts as found, so its rows can go too.
Files on disk stay: a deleted project's checkout, task files, and notes remain where they were.
Direct database edits and multiple server processes are outside the cache contract.

[The cache reference](../project-catalog-cache.md) describes invalidation, generation checks, cancellation-safe commit completion, coalesced refetches, and bounded cache loads.

[Agent threads](../../crates/mimux-application/src/agents/agent_thread_store.rs) are written behind the agent registry by [one writer](../../crates/mimux-server/src/agents/persistence.rs) per process, one transaction per drained batch; it publishes each commit's last sync revision for replication watchers and stores what is left before the database worker stops.
A save leaves a thread as the store holds it when another host's claim of its row outranks the registry's, and the registry yields the thread.
Replication watchers read a host's own rows by sync revision up to the last revision a commit published, so the thread and review reads of a page see every row in that range whatever commits meanwhile; reviews take revisions from the same series in their own transactions.
A merge writes only the rows it takes that differ from those held, with each thread's settling instant, and stores the peer's cursor; the agent thread view rereads after commits and merges rather than per stream frame, its closed-history pages read the settling index after a cursor, filtering by a search's words in the same query, and whether a host holds closed threads older than the history lists reads that host's settling index once past it.

The agent transcript index keeps its own cache database outside `AppDb`; [Agent transcripts](terminal/transcripts.md) owns it.

The process root drains requests before stopping and joining the database worker.
Abort-on-drop handles interrupted startup or owners without orderly shutdown.

## Replication

Joined boxes replicate every module's records both ways through the replica module: [its models](../../crates/mimux-replica-models/src/lib.rs) hold versions, record envelopes, cursors, and parking reasons; [its operations](../../crates/mimux-replica-application/src/lib.rs) apply, park, retry, list the change sequence, and plan and adopt joins; [its store](../../crates/mimux-replica-infra/src/store.rs) keeps the `replica_` tables.
A module takes part by registering record kinds named `<module>.<kind>` through [the record kind port](../../crates/mimux-replica-application/src/ports.rs), `RecordKinds`: their apply order and merge rule, reading a record's value as its wire contract's bytes, applying a value or a tombstone inside the page's transaction, and matching records by name for a join.
Core registers [its kinds](../../crates/mimux-application/src/workspace/kinds.rs), and the tasks module [its kinds](../../crates/pwf-infra/src/record_kinds.rs), which apply after core's and whose rules [Tasks replication](tasks/replication.md) owns; [the records model](../../crates/mimux-models/src/workspace/record.rs) lists each replicated aggregate, its key, and its value, and what stays with each box.
Core's records name one another by shared IDs every box gives them, since each database numbers its rows on its own; [migration 0017](../../crates/mimux-migrator/migrations/0017_workspace_replication.sql) adds `shared_id` to the roots without a natural key and mints one for every row inserted without it.

- **Capture.** Each replicated table carries triggers, named as [the capture convention](../../crates/mimux-replica-infra/src/capture.rs) reads them, that stamp a record's version, a [hybrid logical clock reading](../../crates/mimux-replica-models/src/clock.rs) with this machine's name, and its place in the change sequence on every write, whichever connection makes it, foreign-key cascades included; machine-local columns stamp nothing.
  They stay inert until [opening the store](../../crates/mimux-replica-application/src/open_replica_store.rs) at startup, which versions what they missed and tombstones recorded keys of registered kinds whose aggregate is gone, and while a peer's page applies.
  A table or trigger added without stamping fails [core's capture tests](../../crates/mimux-infra/tests/workspace_capture.rs).
- **Stream.** `mimux workspace watch`, run by a peer over SSH, opens [the record stream](../../crates/mimux-server/src/webtransport/workspace.rs): an announcement with the [format](../../crates/mimux-replica-models/src/sequence.rs) its records take, then the records after the peer's cursor in change order, a page at a time, then each change as it commits; [the store follower](../../crates/mimux-server/src/workspace_replication.rs) wakes it on committed changes and on pairing changes, so a revocation leaves at once, and polls for writes from other processes; a page marks when more records committed before it follow at once.
  A box reads only streams of its own format, and reports a peer that streams another as unsupported until both run one build.
  An observer retries a failed stream with a growing delay; a peer opening a stream here ends the delay of every observer waiting one out, since the boxes reach each other again, as when a box that wakes pulls its peers' records while they wait to retry it.
- **Presence.** The stream also carries each module's [presence list](../../crates/mimux-server/src/workspace_replication/presence.rs), such as the tasks module's live claims, whenever it changes; the observing box keeps a peer's lists only while its stream lasts, stores none, and `mimux workspace status` reports them. A peer that says it acknowledges presence, through [the watch environment](../../crates/mimux-wire/src/workspace/watch_environment.rs), sends an acknowledgement back through its `ssh` once it took each change, so a stream reports which revision of this box's lists its peer holds; a peer whose build predates acknowledgements sends nothing, and its stream reports only that everything left this server as the stream ended. As the box goes down, each stream ends after the parting list; the observing box ends one that stays open, since the box can suspend before the end leaves it, shortly after the list that says so. The `power` list carries the box's [power announcement](../../crates/mimux-wire/src/host_power.rs), which the observing box's host monitor keeps after the stream ends. The `host_wake` list names [the hosts the box can wake now](../../crates/mimux-wire/src/host_wake.rs), which the observing box lists on that host's listing while the stream lasts.
- **Gateways.** The announcement carries the Tailscale HTTPS origin the box serves the app at, which [replication](../../crates/mimux-server/src/workspace_replication.rs) takes from [each read of the Serve mapping](../tailscale-access.md#how-the-server-follows-the-mapping) and asks to be read when it gains its first peer; the observing box keeps each peer's announced origin and lists its peers with them in the authentication answer to an authenticated caller, from which [the PWA](client.md#connections-and-shared-state) learns the boxes it may call.
- **Applier.** [Applying a page](../../crates/mimux-replica-application/src/apply_replica_records.rs) keeps the newer version of each record, values before tombstones and each kind after the kinds it references, through the kinds' modules in one transaction with the peer's cursor; core applies through [the workspace store](../../crates/mimux-infra/src/workspace/store.rs), whose projects and layout deletions go through the shared stores, so `ProjectCache` stays coherent.
  A record whose reference has not arrived, that clashes with another, whose version runs further ahead of this box's clock than [the lead bound](../../crates/mimux-replica-models/src/clock.rs), or whose kind or value this build cannot read waits parked alone while the rest of its page applies; parked records [retry](../../crates/mimux-replica-application/src/retry_parked_replica_records.rs) after each page, at startup, after each change here, and periodically while any wait, so an upgrade reads what an older build parked. A tombstone of a record something here references waits parked while the stream marks that more records follow, then loses once caught up, and the record is stamped again.
  Profiles that swapped names on one box while the boxes were apart park each other on the other box, whose own names they clash with, until one of them is renamed to a name neither holds.
  A deletion that changes other records here, such as a layout cleared from profiles, stamps them at the deletion's version unless they hold a later one, so the peer's later edits to them still apply; tombstones of a project's tabs or a profile's projects empty an owner that lives on.
  Whether a project is active here, neither paused nor unmanaged, decides its position in each profile, whatever the peer's record held.
  The server then publishes the committed changes the page made and ends the sessions of devices it removed or whose passcode it set or cleared; a stop or sync request interrupts an observer only while it waits for the peer, never between applying a page and publishing it. A page that fails to apply leaves the peer refused with the reason and a warning.
  The last writer wins per record, so two boxes changing one record at once, such as opening tabs in one project, keep one box's change.
- **Joining.** Replication runs only with peers this box joined. [Joining](../../crates/mimux-server/src/workspace_replication/joining.rs) makes the other box a copy of this one: [the plan](../../crates/mimux-replica-application/src/plan_replica_join.rs) takes each module's matching of the records both hold, by key or by what names them (core's is [its replacement](../../crates/mimux-models/src/workspace/replacement.rs)), so the other box keeps their row IDs, and reports by kind what the other box deletes, replaces, and keeps. Each kind's merge rule decides what the copy deletes: replaced kinds go when this box lacks them, fixed kinds such as settings stay, and union kinds, core's paired devices and their passcodes, are kept by both: this box [adds](../../crates/mimux-replica-application/src/add_union_records.rs) the other box's, and the other box [adopts](../../crates/mimux-replica-application/src/adopt_replica_records.rs) this box's records at their versions and deletes what this box lacks of the replaced kinds. Both boxes first rehearse their writes in transactions they roll back, and the join stops when either refuses any; otherwise it backs up both databases and each commits all or nothing. Leaving removes the peer on one box only.
- **Snapshots.** The replica store is machine state in snapshots. [Importing](../../crates/mimux-server/src/data.rs) refuses a box with joined peers unless forced, gives the imported records that [match](../../crates/mimux-application/src/workspace/keep_workspace_shared_ids.rs) the replaced ones their shared IDs, and restamps every record but those of union kinds, the target's paired devices and their passcodes, so it replaces the workspace on the joined boxes.

## Verification

[Verification](verification.md) owns test boundaries and disposable runtime checks.
[The two-server tests](../../crates/mimux-server/tests/workspace/replication.rs) run joined hermetic servers whose `ssh` relays to each other's record stream.
[Terminal](terminal/streams.md#stream-and-resume-contracts) owns terminal backpressure and recovery behavior.
