# Architecture

`pwf` uses feature-first application slices with a functional core and explicit effects.
The process roots assemble the program, application interactors own use-case policy, models own local validity, and infrastructure implements external capabilities.

## Crate ownership

| Crate | Responsibility | Product dependencies |
| -- | -- | -- |
| `crates/pwf-app` | Installation package and thin executable entrypoints; opt-in `nvim` and `mcp` features enable their children | `pwf-cli`, optional `pwf-nvim` and `pwf-mcp` |
| `crates/pwf-models` | Shared entities, identifiers, revisions, settings values, and local validation | None |
| `crates/pwf-wire` | Native operation contracts, protobuf source, generated bindings/descriptors, and mappings | `pwf-models` |
| `shared/pwf-marker-sections` | Reusable marked-section parsing and rendering without `pwf` defaults | None |
| `shared/pwf-text-query` | Reusable word queries with contiguous matches and single-typo tolerance | None |
| `crates/pwf-application` | Feature interactors, workflow policy, and external capability ports | `pwf-models`, `pwf-wire`, `pwf-marker-sections`, `pwf-search` |
| `crates/pwf-infra` | Persistence, migrations, exact-byte file transactions, clocks, ranking providers, and session filesystem/Git adapters | `pwf-application`, `pwf-models`, `pwf-wire` |
| `crates/pwf-client` | Local RPC clients, confirmations, box-local configuration/state, agent-session associations, and project inference | `mimux-local-transport`, `pwf-wire` |
| `crates/pwf-cli` | CLI parsing, requests, interaction, rendering, host-local session effects, inline exec, and exit behavior | `pwf-client`, `pwf-land`, `pwf-models`, `pwf-tui` |
| `crates/pwf-nvim` | Neovim plugin child process: MessagePack-RPC over stdio, request correlation, project inference, and picker entries | `pwf-client`, `pwf-models` |
| `crates/pwf-mcp` | Coding-agent child process: MCP tools over stdio with compact text results | `pwf-client`, `pwf-land`, `pwf-models`, `mimux-codex-locks` |
| `crates/pwf-land` | Task landing on the frontend's host, shared by the CLI and the MCP child: the worktree's Git and landing-command effects and the tasks' close | `pwf-client`, `pwf-models` |
| `crates/pwf-search` | Pure task text preparation, matching, and bounded ranking | `pwf-text-query` |
| `crates/pwf-tui` | Ratatui frontends, the task browser and `pwf session`'s dispatcher: keyboard decisions, browsing, drafts, terminal lifecycle, and client operations | `pwf-client`, `pwf-models` |
| `crates/pwf-server` | The tasks module mimux-server hosts: transport/status mapping, workers, release check, live claims, and in-process calls | `mimux-local-transport`, `pwf-application`, `pwf-infra`, `pwf-models`, `pwf-wire` |
| `crates/pwf-tests` | Integration tests, process suites, and the test server they run | Any |

`crates/pwf-tests/tests/binary.rs` owns CLI parsing, output, exit, confirmation, and subprocess integration contracts.
`crates/pwf-tests/tests/e2e.rs` owns the small set of user journeys that cross release process boundaries.

## Application interactors

An application feature owns verb-named interactor modules.
Keep the implementation error, `execute`, effect orchestration, and request-local support together.
Process-neutral operation values live under `pwf-wire::{note, project, task}` and remain distinct from generated protobuf messages.
A substantial nested feature, such as `task/session/`, may use the same structure below its parent.

Call interactors as `pwf_application::<feature>::<interactor>::execute(...)`.
An interactor may compose another application interactor when the enclosing use case owns the combined policy.
Do not add mediators, generated handlers, application-state bags, pass-through services, or generic repository facades.

Application interactors receive the `ProjectStore` capability for project reads and registry mutations.
`pwf-infra::project_store::SqliteProjectStore` owns every project query, row conversion, transaction, and result cache.
It composes the module's settings rows with the box's project catalogue, [a port](../../../crates/pwf-application/src/ports/project_catalogue.rs) over mimux's core project list: a pwf project is a catalogue project with a row of `tasks_project_settings`.
The catalogue owns titles, directories, status, creation times, and the active profile's projects, which are the default scope; the settings rows own task locations, vaults, snapshots, landings, and task-number counters, and reference no core table.
[mimux-server implements the catalogue](../../../crates/mimux-server/src/tasks_module/catalogue.rs) over core's project and profile operations, and the module's tests and test server use [a fake](../../../crates/pwf-infra/src/project_catalogue_fake.rs) kept in the test database.
Adding a project registers it in the catalogue, under the directory of its source or else of its tasks, or adopts the catalogue project with the same ID and title. Pausing, resuming, or changing a title or source updates the catalogue that mimux's views and other modules read. The catalogue controls project IDs.
Removal goes through the catalogue too, which deletes the core project with this module's and the git module's settings for it in one write.
A project's source is its catalogue directory, absent when that is its task directory.
A catalogue project is active, paused, or unmanaged, as core's status reads, and keeps that status through the port, the application, and the wire; `ProjectStatusFilter::IncludingPaused` admits paused and unmanaged projects alike, and [Projects](../../tasks/projects.md#pausing-and-removing) states what each status allows.
Its checked queries retain literal SQL and the batched `json_each(?)` ID lookup, which compile against the development database.
One shared store serves the process, with indexed project reads and ordered active/all lists bounded to 1024 projects and 1 MiB of accounted payload.
Oversized results bypass retention.
Registry writes clear the cache before issuing SQL, and cache access and SQL share one mutex and one dedicated SQLite connection.
This ordering prevents an older read from refilling the cache after a write and keeps cancelled transactions ahead of subsequent reads on the same SQLite worker.
Runtime registry writers use the shared store, and the cache clears after each catalogue change the port's subscription reports; it has no TTL or database polling.
Rename filesystem staging and compensation remain application orchestration, with each registry change passing through the store.
Task-body presets come from `TaskBodyPresetReader`, which the TOML settings adapter implements by reading the current settings file for each shorthand operation.
External filesystem, clock, task-file, project-note, and session behavior crosses capability-named ports under `crates/pwf-application/src/ports/`; `pwf-infra` supplies their concrete adapters.
Task interactors use the statically dispatched `TaskVault` capability, while project-note interactors use `ProjectNotes`.
A concrete adapter may implement both capabilities; each interactor depends on its feature's port.
The project snapshot interactor reads both capabilities and publishes through `ProjectSnapshotWriter`; the server owns its startup and periodic schedule.
These synchronous ports describe local persistence; remote persistence would need a boundary shaped around its operations.

Live task claims are process state rather than persistence: the server owns one `task_claims::TaskClaims` registry, `claim_task` validates and acquires through it, and server handlers attach claims to task reads and lists and release them when task changes close a task.
The server's `ReplicaHub` sends this box's claims to watching peers, and each peer follower replaces that peer's claims in the registry.
`pwf-client::agent_session` stores box-local dispatch associations for MCP process resumes.
These files identify which tasks a resumed conversation should claim; only a live claim stream marks a task running.

Task change history crosses the async `TaskChangeLog` port.
`pwf-infra::task_change_log::SqliteTaskChangeLog` stores changes and request results in the registry database through the process pool, appending each change and its request result in one `BEGIN IMMEDIATE` transaction.
The server serializes appends with its mutation guard.
SQLx cannot describe `sqlite_sequence`, so the head-sequence read is the adapter's only unchecked query.
The `TaskFileObserver` port reads every task file's revision and status in one project directory; `ObsidianStore` implements it, and `pwf-infra::obsidian::TaskDirectoryWatcher` reports which watched directories saw task-file events using the same filter as the task index.
`pwf-server::task_file_changes` owns the watched set and schedules `import_task_file_changes`, like the project snapshot worker.

Read-dependent task mutations cross the persistence boundary as one complete `TaskWriteSet`.
The set binds resource-specific writes to opaque adapter-issued revisions without exposing paths, hashes, temporary files, or publication mechanics to the application.
Obsidian infrastructure translates that set into a concrete exact-byte file transaction.
Reusable snapshot, validation, and atomic-replacement behavior remains in `pwf-infra::file_transaction` as ordinary functions and structs rather than repository traits.

Keep gather, decide, and act visible in the owning interactor.
Single-consumer support stays private in that interactor, including pure decisions.
A small pure rule shared by interactors belongs in the feature root.
Put substantial shared logic for one concept in a module private to the feature. Name the module after the concept and keep its functions together.
Shared behavior with its own request, effects, result, and error is another verb-named interactor.
Use specific module names in place of `logic.rs`, `helpers.rs`, `utils.rs`, `common.rs`, or `core.rs`.
Models validate individual values and local invariants; they do not coordinate records or use cases.

## Wire contracts

The `pwf-wire/proto/pwf/v1/` directory is the RPC-contract source.
Each service has its own `<resource>_service.proto` file holding its RPCs and the messages only it uses; a type shared by several services gets its own concept-named file, such as `confirmation.proto`.
Keep service files independent of each other.
`pwf-wire`'s build script generates the Rust and descriptors from them.
Generated Rust is exposed under `pwf_wire::pb`; regenerate it instead of editing it.
Generated services and clients use the private `pwf_wire::codec::PresizedProstCodec`, which reserves each message's encoded length before encoding.
Reserve enum zero for `UNSPECIFIED`.
Until the contract reaches production, coordinated breaking cleanups update `pwf.v1` and every owned consumer atomically.
Introduce another package version only after an independent compatibility boundary exists.

`pwf-wire::proto` owns handwritten mappings between generated messages and native values.
Use consuming `From` and `TryFrom` implementations for direct conversions so owned fields move across the boundary.
Keep named mappings when an operation requires additional inputs; do not introduce mapping frameworks, derives, registries, or macros.
Reuse a validated model or contract value directly when it completely and unambiguously represents an operation input or output.
Add a named struct or enum when an operation carries multiple values, an invariant, or a meaningful outcome; do not create wrappers solely to mirror an RPC name.

Native update requests use `SetField<T>` for `NoAction` or `Set(T)`, `PatchField<T>` when `Clear` is allowed, and `CollectionEdit<T>` for collection operations.
Carry those decisions through application and persistence patch consumers.
Protobuf fields retain explicit presence; request mappings parse supplied values and convert absence to `NoAction`.
Document omission semantics on the protobuf fields.

`pwf-server` handlers convert the owned wire request, invoke exactly one top-level application interactor per RPC, convert the owned response, and classify application failures as deliberate gRPC status codes.
Task mutation handlers additionally replay request IDs through `replay_task_request` before the operation and append the committed change through `record_task_change` while still holding the mutation guard; `pwf-server::task_changes` owns that composition and the box-name metadata parsing.
Transport environment checks and status mapping remain server-owned.
Transport errors retain their owning application error classification.

## Task feature adapters

Task groups and fold choices cross the async `TaskGroupStore` port, which `pwf-infra::task_group_store::SqliteTaskGroupStore` implements over the registry database; one change set applies in one `BEGIN IMMEDIATE` transaction.
The nested `task::group` feature owns the group tree and its interactors, and `task::list_tasks` folds rows through a pure feature-private module.
Grouping proposals cross the `TaskGroupingAdvisor` port; `pwf-infra::task_grouping_advisor` runs `claude -p` with its own instructions file.
`pwf.v1.TaskGroupService` exposes the group operations; [`group.md`](group.md) owns the contracts.

Task text queries execute through `task::search_tasks` on the server.
`pwf-search` prepares and ranks text without client, persistence, runtime, or subprocess dependencies.
Each search document prepares its ID, title, and body once as sections of one joined text; field and heading queries target section ranges instead of separately prepared copies.
The application owns scope, settings, limits, optional semantic ranking, heading-match retention and precedence, active-first ordering, fallback, and selected-result projection; infrastructure implements `TaskSearchReader` and `TaskSearchRanker`.
The configured ranker selects a Claude subprocess or a pooled OpenAI Decisions HTTP client; provider payloads, credentials, response bounds, and relevance-score decoding stay in infrastructure.
CLI and MCP frontends call `SearchTasks` and render its results; they must not depend on the search engine or text matcher.
The server's existing task-file worker prepares search text on project discovery and refreshes retained text after watched changes; synchronous metadata reconciliation preserves immediate query visibility without waiting for its debounce.

## Replication

`pwf-infra::record_kinds` registers the module's record kinds with mimux's replica layer: reading each value from the registry tables, and applying a peer's value or tombstone inside the layer's transaction, with the group repair `task::group::repair_group_tree` decides.
The project and task-group stores wake mimux-server after each write, so the replica layer serves it at once, and the module forgets its cached projects after the layer applies a page.
Live claims travel as the module's presence list.
[`replication.md`](replication.md) owns the contracts.

## Client boundary

`pwf-client` exposes one method per RPC.
Most methods use generated values re-exported under `pwf_client::pb`; semantic task and DAG retrieval decode their responses through `pwf-wire` and return validated native values.
The client reads the box-local `client.toml` described in [`settings.md`](settings.md). It resolves the endpoint in order from `MIMUX_RUNTIME_DIR`, the configured `socket_path`, or the platform default. With `MIMUX_RUNTIME_DIR` or the platform default, the port selects the instance.
The client applies message and deadline limits and sends its release version and any configured box name with each product request through generated Tonic clients.
A configured socket, such as a forward of another box's server socket, must sit in a directory owned by the current user with mode 0700.
Boxes normally run their own servers, which replicate as [`replication.md`](replication.md) describes.
`pwf server` lifecycle checks use the resident endpoint and ignore `socket_path`.
The client must not open a database, resolve data directories, compose application adapters, or depend on application/domain policy.

Connection uses a one-second connect timeout.
Unary calls and stream setup use a 20-second deadline; stream bodies are bounded by their own protocols.
A status without `pwf-server-version` and with an `UNAVAILABLE`, `UNKNOWN`, `CANCELLED`, or `DEADLINE_EXCEEDED` code means the server never answered: reads report `ClientError::Unanswered`, and mutations report `ClientError::OutcomeUnknown` with their request ID.

`pwf_client::confirmation` drives every confirmation stream.
`ConfirmedRequestError::Unanswered` means the stream was lost before a decision could have started a mutation; `OutcomeUnknown` means it was lost, closed cleanly, or stayed silent past the result wait after an accepted decision, or at any point for an RPC that may mutate on its start message; `Protocol` means the server sent a malformed exchange, such as a result that skips a required preflight; `Operation` carries a status the server answered.

Application responses carry `pwf-server-version`, including gRPC errors, initial streaming headers, and stream trailers, where a stream's failure status travels.
Health and reflection bypass the client-version gate.
Tonic transport errors produced before the application layer can lack version metadata and retain their original status.

Feature clients keep transport details private.
`ProjectClient` owns project RPCs, `NoteClient` owns note RPCs, and `TaskClient` owns task and session RPCs.
`DeleteTask`, `ActivateTask`, and `DispatchSession` use one bidirectional stream each: the server sends a preflight, the frontend callback decides, and the same stream returns the result.
Session dry runs use unary `PlanSession`; effectful launches use `DispatchSession`.
Do not add server-owned confirmation tickets.
`TaskClient::watch_task_changes` returns a `TaskChangeStream` of decoded change batches and heartbeats; [`task.md`](task.md) owns the stream contract.
`pwf-server::task_changes` owns the live-feed hub, the per-stream replay and catch-up loop, and its shutdown.

`pwf-cli` consumes generated messages through `pwf-client::pb` and decoded task and DAG values through the client methods.
It must not depend directly on `pwf-wire`, `mimux-local-transport`, `pwf-application`, `pwf-infra`, SQLx, or platform persistence discovery; the Cargo-metadata architecture gate enforces these boundaries.
`pwf-nvim` follows the same frontend boundary; [`nvim.md`](nvim.md) defines its plugin protocol.
`pwf-land` follows it too: it runs where the worktree is, in the CLI or the MCP child, and reaches the server only to read the tasks and project and to close the tasks; [`task.md`](task.md#landing) owns its behavior.

## Process roots

`pwf-cli` converts clap values into typed client requests, performs process-owned interaction, and renders typed outcomes.
Project arguments accept a `ProjectSelector`: an ID, else a title matched ignoring ASCII case.
`pwf scope show` reads the default scope through `GetDefaultScope`, which the catalogue answers from the active mimux profile.
`GetProject` resolves a selector through `project::select_project`, and its not-found error lists the eligible projects as `ID (title)`.
Task and note commands resolve the selector with `GetProject` before their operation and reuse the ID across pages.
On a missing eligible project, the CLI reads `ListProjects` once, lists the projects as possible values, and suggests the unique project whose ID or title is within one insertion, deletion, substitution, or adjacent transposition.
Present a unique suggestion without selecting it automatically.
The root form `pwf WORD` lists a project when `WORD` is ID-shaped, or a possible title for which clap suggests no subcommand.
Clap owns CLI diagnostic formatting, suggestions, usage, and terminal color at the process boundary.
Blocker warnings, detailed-list page enrichment, and upstream DAG traversal read only referenced projects; registry listing, global task listing, and reverse-dependency scans need the complete eligible registry.
Application requests carry `ProjectId`; project existence and status eligibility remain application concerns.
Persisted workflow defaults, task resolution, path policy, tags, lifecycle transitions, and cross-record decisions belong to application interactors.

Interactive confirmation may divide one CLI flow into a preflight operation and an effectful operation with the user's decision between them.
[`session.md`](session.md) defines that boundary for session dispatch.
`pwf task get --long=json`, and `pwf task add --json` after creating, fetch the validated task and its project title before building the CLI JSON projection.
Other CLI handlers should call one client operation unless an observable process interaction requires a split.

The server serializes its own task writers.
Activation acquires that guard before loading so immediate backlog activation is protected; closed-task confirmation releases it while waiting and reacquires it before the guarded write.
The streaming confirmation handler waits for frontend input without holding the mutation guard. After acceptance, the interactor waits up to 30 seconds for `ConfirmationClient::lock_task_writers` to acquire the guard, then revalidates the preflight revisions. The handler holds the guard through commit or dispatch and releases it before sending the result.
External editors do not participate in this mutex, so infrastructure rechecks every observed file immediately before its first authoritative mutation.

## Local transport and installation

pwf's clients reach the module on [mimux-server's local socket](../backend.md#local-socket), a Unix domain socket under `cfg(unix)` or a Windows named pipe under `cfg(windows)`, which `mimux-local-transport` owns.
Unix uses a deterministic `<port>/mimux.sock` inside a mode-0700 directory and a mode-0600 socket, with ownership checks, bounded stale-socket probing, and identity-guarded cleanup.
Windows scopes pipe names to the current user's SID, restricts the pipe DACL to that user, rejects remote clients, and reserves the first pipe instance before accepting connections.
`MIMUX_RUNTIME_DIR` selects an absolute isolated runtime namespace, holding each instance's endpoint, for the clients and the servers.
Unix defaults to `mimux` in the platform runtime directory, then in the user's own logind directory `/run/user/<uid>` when `XDG_RUNTIME_DIR` is unset, then a per-user temporary directory; Windows defaults to a per-user pipe name carrying the port.
Health, reflection, and product services share the OS access boundary.
Requests, responses, concurrency, deadlines, and shutdown are bounded.
Before draining, the server publishes `NOT_SERVING`.
mimux-server hosts the module and owns its installation and lifecycle.
`pwf-app` installs `pwf`, and `pwf-nvim` and `pwf-mcp` with their `nvim` and `mcp` features; mimux's `just update` installs all three.
`pwf doctor` owns read-only diagnostics, reading the module's own checks through `SettingsService.Diagnose`; the CLI does not open SQLite.
[CLI diagnostics](cli.md#server-diagnostics) owns report contents and recovery behavior.
Health and reflection accept callers from any release and report the server version.
Product requests require matching release metadata before handler execution.
Normal client connection makes no health RPC.

## Server runtime

mimux-server owns the process, its runtime, and its tracing; the module's handlers keep blocking work on blocking threads.
A handler whose interactor reaches task files, notes, settings, or project directories through the synchronous ports drives it on a blocking thread through [the services' `run_blocking_read` or `run_blocking_mutation`](../../../crates/pwf-server/src/services.rs), the latter taking the task-writer guard on the runtime first.

## Enforcement

mimux's [architecture gate](../../../xtask/src/verbs/check_structure.rs) classifies the module's crates and rejects forbidden dependency directions, such as storage or backend crates in `pwf-client`.
It does not enforce source layout or handler thickness; mimux's ast-grep rules enforce narrow syntax policies, and semantic ownership and locality remain review concerns.
