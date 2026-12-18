# Task behavior

Task IDs are immutable, typed references.
User input accepts canonical IDs such as `PWF-0109`, compact forms such as `pwf109`, and pasted wikilinks such as `[[PWF-0109]]` where the CLI documents task-ID input.
Persisted IDs are canonical.
Tags hold ASCII letters, digits, and single `_` between words.
CLI flags, frontmatter, and wire requests trim tag input, lowercase it, and store `-` as `_`, so `gnome-shell` becomes `gnome_shell`.

## Owners

| Concern | Authority |
| -- | -- |
| Task values and invariants | `crates/pwf-models/src/task.rs` and `crates/pwf-models/src/task/` |
| Task operations and dependency validation | `crates/pwf-application/src/task/` |
| Task records and guarded writes | `crates/pwf-application/src/ports/task_vault.rs` and `crates/pwf-infra/src/obsidian/` |
| Task-ID allocation | `crates/pwf-infra/src/project_store/task_sequence.rs` |
| List snapshots and folding | `crates/pwf-application/src/task/list_tasks/` |
| Watched metadata and prepared search text | `crates/pwf-infra/src/obsidian/task_index.rs` and `crates/pwf-infra/src/obsidian/store/task_search.rs` |
| Change recording and watching | `crates/pwf-server/src/task_changes.rs` and `crates/pwf-server/src/task_file_changes.rs` |
| Transport contract and handlers | `crates/pwf-wire/proto/pwf/v1/task_service.proto` and `crates/pwf-server/src/services/task.rs` |
| Landing a task from its worktree | `crates/pwf-land/src/` |

## Dependency DAG

`blocked_by` is the only relationship between tasks.
Group membership and fold choices are per-task rows in SQLite that [`group.md`](group.md) owns; they place tasks in containers and change list folding but link no tasks.
An edge `A blocked_by B` means that B directly caused, supplies, or must precede A.
Store direct causal edges; derive transitive ancestors and keep topical associations in groups.
The relationship is directional; derive dependents by scanning reverse edges when a use case needs them.

The edge remains after B closes.
B's status determines how the edge affects A.

- active, backlogged, or cancelled B is unresolved;
- done B remains recorded as a dependency and no longer blocks A;
- a missing B is reported but does not block A;
- malformed `blocked_by` metadata is reported and may reject graph mutations.

The graph is acyclic.
Add and edit obtain the target ID before writing, validate newly supplied references, reject self-links, and traverse only reachable stored edges.
Missing stored targets terminate traversal.
Traversal follows edges regardless of task status.
Failed validation must leave task files unchanged.

Removing a task with direct dependents fails and lists every dependent ID.
No reverse edge is persisted.
A rename that changes the project ID is refused before staging files, since IDs are the project catalogue's.
A rename that keeps the ID and title relocates the task directory: task files keep their exact bytes, only the generated snapshot follows the new directory name, and the registry keeps the task sequence.
The destination must be missing or an empty directory, outside the current task directory, and not inside another registered project's task directory.
Staging copies into a sibling of the destination, creating missing parents, so the final install is a same-filesystem rename even when the source lies on another filesystem.
Renaming only the title or directory remains allowed because task IDs do not change.
Rename stages a directory snapshot of file content and membership, rejects intervening changes, and retains the original backup if it changes during publication.

`pwf task dag` reads this relationship as a typed graph.
`blocked-by` mode walks only blockers, `blocks` walks only reverse-scanned dependents, and `full` combines both traversals from the selected task. Each traversal follows edges in one direction.
The selected task is always present.
A status filter hides non-root mismatches and stops traversal at them.
A depth boundary is rendered only when it hides a visible adjacent node.
Missing and unreadable references are terminal diagnostic nodes, while malformed `blocked_by` metadata leaves its task visible and stops that upstream branch.

Graph responses preserve blocker-to-dependent edge direction and include paused projects.
They contain at most 512 nodes and 2,048 edges after filtering, including synthetic depth-boundary nodes.
Exceeding either cap rejects the request without a partial graph.
Missing or unreadable roots reject the request; cycles are data loss.
Reverse-scan failures reject `blocks` and `full`, while `blocked-by` does not scan unrelated task collections.

Dependency mutations read fresh metadata once per reached project, including paused projects, and validate the reachable graph in memory.
Unrelated malformed fields do not reject dependency validation.
DAG reads share immutable metadata-cache entries with task lists; reverse traversal derives dependents from those entries.
An operation captures projects as needed, without promising an atomic cross-project snapshot.
Graph output caps do not bound the metadata held by active project snapshots.
See `read_task_dependencies`, `get_task_dag`, and the watched task index for traversal, cache bounds, and refresh policy.

## Ownership and persistence

`pwf-models::task::BlockedBy` owns a non-empty, ordered, deduplicated collection of `TaskId` values.
It does not parse CLI transport syntax, render YAML, query repositories, or validate graph-wide invariants.

The CLI boundary parses repeatable and comma-separated values.
Application add and edit interactors own existence, self-link, and reachable-cycle validation through `TaskVault`.
Obsidian infrastructure parses typed frontmatter and preserves malformed relationship state so each application boundary can choose an error or warning.

Task files alone define task existence and status.
Task discovery reads the task directory's top level and its `done/` folder, as [Task folders](#task-folders) describes, uses frontmatter IDs, and excludes the generated `<task-directory-name>.md` snapshot and its one-off migration backup `<task-directory-name>.backup.md`.
Task, note, search, and change-log scans also skip Syncthing artifacts: conflict copies named `*.sync-conflict-YYYYMMDD-HHMMSS-DEVICE.*` and in-progress downloads named `.syncthing.*.tmp` or `~syncthing~*.tmp`, so they never make a task ID [duplicated](#duplicated-task-ids).
[`replication.md`](replication.md) describes how conflict copies are resolved.
Checkboxes, link aliases, headings, and missing links in those files have no task semantics.
A link without a task file is not a task.

Task titles retain authored case and punctuation.
Whitespace is trimmed and collapsed to keep titles on one line, and the normalized title is limited to 200 Unicode characters.
Obsidian writers serialize titles and project names as quoted YAML strings, escaping quotes and backslashes without changing the decoded text.
Title edits replace only the frontmatter property and preserve unrelated file bytes.

`CreateTaskFromFile` imports the file's complete authored body and accepts an optional explicit title.
Omitting the title derives it from the filename stem; supplied titles use the same normalization and length limit as other task titles, including the `n/a` fallback for blank text.
The source filename imposes no restrictions on an explicitly supplied title.
Source imports accept regular UTF-8 files up to 1 MiB, leaving room for both body and source in a task-record response.
The server prepares immutable import content before taking its mutation guard, with at most four source readers and a five-second read deadline; cancelled preparations cannot create tasks.

`pwf task add PROJECT "Title" --body MARKDOWN` uses the supplied title and complete authored Markdown body.
`pwf task edit ID --body MARKDOWN` replaces that body without changing the title unless `--title` is also supplied.
An explicitly empty Markdown body creates an empty draft or clears an existing body; omission on edit leaves it unchanged.
These operations bypass marker-section parsing and task-body preset loading, retain every supplied body byte, and keep metadata under the usual task mutation rules.
`TaskBodyWrite` distinguishes rendered content that receives file framing from verbatim content that retains its exact bytes for creation and guarded patches.
See [task bodies](../../tasks/task-bodies.md) for command examples, shorthand conflicts, and shell quoting.

Every task record carries an opaque `ContentRevision` issued by its persistence adapter.
Obsidian uses BLAKE3 over every exact byte of the complete task file, including formatting, whitespace, byte-order marks, line endings, and comments.
Application and transport code may validate and compare revisions but must not derive them or depend on the digest algorithm.

`TaskVault` owns task records, creation, and guarded mutation.
Read-dependent mutations submit one validated `TaskWriteSet` containing expected revisions and task-file patches or deletions.
The Obsidian adapter resolves those values to task files, stages replacements, and rechecks every observed path before its first mutation.
Individual file replacement is atomic; a multi-file operation can partially complete after a filesystem failure or process crash.
Repair such failures manually; do not add a recovery journal or couple mutations to project snapshots.
Keep reusable file validation and publication in infrastructure.

Projects may register an optional `obsidian_vault` root.
Task removal resolves that configured path and previews the vault and its `.trash` folder.
The folder must already exist; a missing or non-directory trash destination rejects removal before changing the file.
Unregistered projects permanently delete task files, and the confirmation identifies that choice as `Deletion: hard delete`.
Runtime removal does not discover vaults from task ancestors.
Existing trash entries are preserved with numbered names such as `PWF-0208 (1).md`.

Canonical frontmatter is an inline YAML sequence of quoted Obsidian wikilinks:

```yaml
blocked_by: ["[[PWF-0124]]", "[[AUX-0097]]"]
```

Readers also accept a valid YAML block sequence.
An empty sequence is absence; writers omit the property.
Scalar and non-wikilink forms are malformed and have no compatibility fallback.

Task shorthand is the only CLI input that maps body content to sections.
A task-body preset from user settings, described in [`settings.md`](settings.md), orders the sections.
Each section owns one unique `/` plus ASCII-letter marker, one unique single-line header, an ATX heading level from 1 through 6, and a `bullet`, `numbered`, or `paragraph` item style; paragraph items are separated by a blank line.
`pwf-marker-sections` contains no PWF defaults.
Application content operations resolve the task project's preset at execution time, and the CLI and wire layers do not parse shorthand.
`pwf task sections [PROJECT]` describes the effective preset through `GetTaskBodySections`.
`RenderTaskShorthand` returns the title and body `CreateTask` would write for shorthand in an active project, sharing creation's rendering, without creating, numbering, or recording anything.

Text before the first marker is the title.
Bare `/` starts another item in the selected section; items before any configured marker render as a heading-less bullet list above the sections.
A section renders only when its marker is supplied or it has items, so a title alone produces an empty body.
During task creation, an explicitly supplied configured marker renders its section even when no text follows it.
Repeated markers render one section and retain every non-empty item; empty sections contain no item.

`pwf task edit --replace-body` renders a new title and body from shorthand and omits explicitly empty sections.
`--append-body` finds each section by its preset header at any ATX heading level; leading text joins the content above the first heading as bullets.
Appended items continue the section's last top-level list, including its bullet character, ordered delimiter, and next number, or its last paragraph.
Sections without either use the preset style, and missing sections are appended at the end of the body.
Task files do not record the preset that wrote them, so renaming a header makes later appends create a new section.

Task lifecycle timestamps use optional `created_at` and `completed_at` frontmatter properties in canonical second-precision RFC 3339 form.
Writers capture the machine's numeric offset when each lifecycle event occurs, for example `2026-09-11T01:16:00-03:00`; readers also accept `Z` for UTC.
The stored offset determines the task's projected creation or completion date.
New tasks always receive `created_at`.
Completing or cancelling a task sets `completed_at`, and activating a closed task removes `completed_at`.
Existing task files may omit either property; readers must not fail solely because a lifecycle timestamp is absent.

[`cli.md`](cli.md) owns task-read formats, rich rendering, output flags, and diagnostics.
[`settings.md`](settings.md) owns rich header selection, body excerpt limits, colors, and timestamp formatting.
Raw Markdown retains stored bytes; list projections can supply an effective default priority without persisting it.

## Task folders

A task directory files open tasks, active and backlogged, at its top level and done and cancelled tasks in its `done/` folder.
`pwf-infra::obsidian::task_folder` owns the layout and the moves.

- Every reader that finds tasks by ID reads both folders, and an ID held in both is [duplicated](#duplicated-task-ids) like two files at one level.
- A task's companions are the entries in its folder named `<ID>`, such as its documents directory, or `<ID>.<anything>`, such as its plan, and Syncthing conflict copies of its task file; they move with it.
- A committed status change that crosses folders moves the task file, then its companions, each with one rename that never replaces an existing entry, so the file stays readable in one folder; file names stay, so Obsidian wikilinks keep resolving.
  A move that fails after the status change committed leaves the task where it was.
- The task-file worker, under the mutation guard on each import, files every registered project's tasks, paused ones included: a task whose folder does not match its status moves, and companions left in the other folder rejoin their task.
  This handles external status edits, synced files, interrupted moves, and directories that predate the layout. Tasks with unreadable status stay where they are.
- Moves keep file bytes and revisions, so they record no task change.
- A watched read whose indexed path no longer holds the task rescans both folders before reporting it missing, since an external move reaches the index only after its debounce.
- Project notes and the generated snapshot stay at the top level.

## Duplicated task IDs

An ID that more than one task file holds, in either folder, is duplicated, as when a synchronizer brings back a stale copy of a task.
Either file could be the task, so the files of that ID are left out and the project's other tasks keep working:

- Lists, searches, dependency reads, and filing skip the ID; filing leaves its files where they are.
- A read or write of the ID itself fails with an error that names every file holding it.
- A task that lists the ID as a blocker reports that blocker unavailable with the same error.
- [Task-ID allocation](#task-id-allocation) still counts the ID.

`pwf doctor` lists duplicated IDs and their files ([`cli.md`](cli.md#server-diagnostics)); list and search responses carry no warning for them.

## Lifecycle

`active` tasks are eligible for sessions, completion, and cancellation.
`backlog` tasks remain open and editable but are omitted from default task lists.
`pwf task backlog ID` defers an active task without adding completion data; repeating it reports that the task is already backlogged without rewriting its file.
Closed tasks must be activated before backlogging so their completion data receives the usual confirmation.
`pwf task activate ID` activates backlogged tasks immediately and reports an informative no-op for active tasks.
For done or cancelled tasks, activation confirms removal of completion metadata and the appended report; `--yes` accepts that confirmation.
Backlogging and activation from backlog preserve the authored body, creation timestamp, and unrelated metadata.
`TaskStatus::is_closed` owns the open/closed distinction, and the activation decision maps every status to a tested action before effects.

Editing a done or cancelled task keeps its status, `completed_at`, and recorded commits.
It accepts title, tags, priority, and effort, and replaces the appended report or the commits only when supplied; body and `blocked_by` edits require activation.
Open tasks reject report and commit edits.
Completing or cancelling an already-closed task fails, pointing to the edit instead, and a backlogged task fails, pointing to activation.

## Landing

Landing takes a session's verified tasks from their Git worktree to `main` and closes them, through `pwf task land` ([`cli.md`](cli.md#task-landing)) or the MCP `task_land` tool ([`mcp.md`](mcp.md)).
It runs on the frontend's host, where the worktree is; the server only stores the project's landing and closes the tasks.

A project's landing replicates with its record and is one of:

- `off`, the default: land is refused with a message naming `pwf project edit <project> --land builtin`, so projects whose work merges through pull requests are never landed this way.
- `builtin`: pwf fast-forwards `main` and removes the worktree.
- A one-line shell command, such as `just land`, run in the worktree in place of both; pwf then requires `main` to contain the branch head.

Land accepts the IDs of one session, as [`session.md`](session.md#contracts) bounds them, and reads every task first: active tasks close, done tasks stay as they are, so a rerun after a stop finishes, and backlogged or cancelled tasks refuse the landing.
It lands the linked worktree whose branch is the tasks' session branch, as [`session.md`](session.md) names it, looking in the project's repository and then in the repository holding the caller's working directory, so work done in another project's repository lands into that repository; else it lands the linked worktree containing the caller's working directory.
It refuses the main checkout, a worktree on `main` or a detached `HEAD`, and a directory in no worktree.

Before anything moves, land refuses:

- a paused or unmanaged project, whose tasks only read;
- a worktree with changes, including untracked files that are not ignored;
- a main checkout that is not on `main`, or that has uncommitted changes, untracked files included, to files the branch changes; its other uncommitted changes stay through the landing;
- a branch that cannot fast-forward `main`, with a message to rebase onto `main` and verify again, since land does not rebase;
- worktree artifacts the main checkout already holds, as described below.

Landing proceeds regardless of the commit count. The command reports how many commits the branch adds to `main` so the caller can spot a branch that still needs squashing.
Built-in landing fast-forwards `main` in the main checkout to the branch head.
A landing command runs through `sh -c` (`cmd /C` on Windows) in the worktree with this process's environment, within 30 minutes; its output goes to standard error.
Then each active task closes as done with the report and the commit range `<main before>..<main after>`, in 12-character commit IDs, when `main` moved.

Land leaves the other box's checkout to [the git module's box sync](../git/project-status.md#box-sync), which fast-forwards it on that box's next fetch round.

Last, land removes the worktree, unless a landing command already did, and leaves an empty folder because the caller's shell is usually still in that directory.

1. It unlocks the worktree, which a Claude Code session may have locked.
2. When Git ignores the worktree's `.artifacts/`, its files move into the main checkout's `.artifacts/`; a file already there refuses the landing before anything moved.
3. It removes empty folders that earlier landings left beside the checkout, named `<checkout>.<anything>` or inside `<checkout>.worktrees/`.
4. It empties the worktree's folder and removes only that worktree's registration, since `git worktree prune` would also drop worktrees whose folders are absent for now.
5. It deletes the branch with `git branch -d`.

Land prints one line: the branch, `main`'s commit and the commit count, the closed tasks, and where to continue, such as `landed pwf253 on main at 1a2b3c4d5e6f (2 commits); PWF-0253 closed; worktree removed, continue in /home/someone/projects/pwf`.
A failure before `main` moved says that `main` did not move; a failure after says where `main` moved and to run land again to finish.

## Task API contract

The task transport is `pwf.v1.TaskService`.
It names operations by resource semantics and returns only feedback needed to continue the workflow:

| Operation | Success response |
| -- | -- |
| Get dependency DAG | Root ID, typed nodes, and directed edges |
| Create | New task ID and task summary |
| Update | Task summary |
| Complete or cancel | Task summary |
| Backlog | Backlogged or already-backlogged status and task summary |
| Delete | Deleted status and task summary, or aborted |
| Activate | Activated or already-active status and task summary, or aborted |

Task summaries contain the ID, title, and resulting lifecycle status.
Deletion retains the removed task's status; aborted operations have no summary.

Mutation requests carry operation inputs and optional task revision preconditions.
`CreateTask`, `CreateTaskFromFile`, `CloneTask`, and `UpdateTask` also accept an optional client-generated `request_id` of 1 to 64 ASCII letters, digits, `-`, `_`, or `.`.
The server fingerprints the operation and every other input, and stores the ID, fingerprint, and resulting task summary in `task_requests` with the change the request caused.
While the mutation guard is held, a request whose ID is already stored returns that original summary without writing; the same ID with other inputs returns `ALREADY_EXISTS`.
Request results expire after seven days.
The CLI generates an ID for each such command unless `--request-id` supplies one, and prints it when the outcome is unknown so that rerunning the command applies the change at most once.
Other repeats follow the current lifecycle and revision rules; after an uncertain failure of those operations, inspect current task state before retrying.
Clients do not retry ambiguous mutations automatically.

## Attachments

A task may keep a plan file `<ID>.plan.md` and a documents directory `<ID>/` beside its task file, in whichever [task folder](#task-folders) holds it, for material that belongs to the task rather than to the project repository.
The Obsidian adapter owns this naming in `pwf-infra::obsidian::task_attachments` and reports both paths, with whether each exists, on every task record and detailed or preview list entry.
Discovery ignores both because neither is a task file.

- Removal lists existing attachments in its confirmation and handles them with the task file: hard deletion removes them, and trashing moves them beside the task file with one shared numbered suffix, such as `FOO-0001 (2).md`, `FOO-0001 (2).plan.md`, and `FOO-0001 (2)/`.
  The plan file joins the guarded file transaction; the documents directory moves after it commits, and a failure at that point leaves the directory for manual cleanup.
- Rich task reads add `Plan` and `Docs` fields when they exist, and the TUI adds them to task metadata.
  `pwf-mcp` always reports both paths so agents write them in the right place.

## Claims

A claim shows that an agent is executing an active task right now.
`ClaimTask` grants an exclusive claim and keeps it for as long as the claimant holds the response stream open; dropping the stream, including when the claimant process exits, releases it.
Claims never touch task files and live only in the server's `pwf-application::task::task_claims::TaskClaims` registry, so a crashed agent cannot leave a task marked as running.
A server restart clears its registry; surviving MCP processes restore their claims after reconnecting, so the running marker can briefly disappear during recovery.
The registry also shows claims held on peer boxes while replication follows them; [`replication.md`](replication.md#live-claims) owns that sharing.

- Only active tasks can be claimed.
  Another holder is reported as `held` unless the request sets `takeover`, which notifies the replaced holder with a `released` event naming its successor.
- Server claim validation and acquisition share the task mutation guard, so completion or deletion cannot race a late claim grant.
- A holder from the same dispatched session is always reported and never replaced, so nested agents of one `pwf session` cannot steal its claims.
- Completing, cancelling, or removing a task through the server or by editing its file releases the claim with a `task_closed` event.
  Server shutdown releases every claim before streams drain.
- `GetTaskRecord`, `GetTaskInspection`, and every `ListTasks` page attach the live claim.
  `ListTasksRequest.claimed` restricts a listing to claimed tasks; the CLI exposes it as `pwf task list --running`.
- Rich task reads add a `Running` field, summary lists append `(running: agent@box)`, and the TUI shows the same marker in task rows and metadata.
- A claimant names its agent, optional box and dispatched session, and the agent conversation holding the claim when known.
  `--long=json` task gets and lists report it as a nullable `claim` object with `agent`, `box_name`, `session_id`, `conversation_id`, and `claimed_at`, the stable interface for linking an agent conversation to its running tasks.

## Change log

A committed task mutation appends one row to `task_changes` while the server's mutation guard is held, so sequence order matches write order.
A row records the task ID, `created`, `updated`, or `deleted`, the resulting status and file revision when readable, and its origin: `request` rows carry the client's `pwf-box-name` and request ID when sent, while `file` rows come from task-file edits the server detected.
Request results are written in the same transaction as their change.
Task files remain authoritative; if recording fails after a write, the server logs it, returns the successful result, and the file watcher later records the edit.
Each append prunes changes and request results older than seven days and keeps at most 100,000 changes.
`AUTOINCREMENT` keeps sequence numbers from being reused after pruning.

External editor and synchronizer changes enter the log through `task_file_changes` after conflict-copy resolution from [`replication.md`](replication.md).
The worker compares task files with its prior observation under the mutation guard and suppresses changes already recorded with the same revision or deletion.
On startup, the worker compares previously logged tasks with their files and records the initial state of other tasks without logging a change.
Directory relocation preserves observations and reports no task change by itself.
Incomplete or unreadable scans suppress deletions and retain prior observations for retry; project-registry changes are not task changes.
Keep directory identity checks, watch recovery, import limits, and blocking file work in that worker.

`TaskService.WatchTaskChanges(after_seq)` subscribes before replaying retained changes, then forwards live changes in sequence order without duplicates.
Replay reads retained bounds and each page from one SQLite snapshot so pruning cannot silently skip a successor.
A lagged or gapped live feed rereads the log; batches avoid exhausting the client's small-frame budget.
Omitting the cursor watches new changes without replay.
Heartbeats carry the last delivered sequence; a consumer can resume from its last processed sequence after a silence error.
`OUT_OF_RANGE` means the cursor is ahead of the log or its successors were pruned: reload current state and watch without a cursor.
Shutdown ends streams with `UNAVAILABLE`; stream capacity, batch sizes, and heartbeat deadlines live in `task_changes` and the client watch implementation.
Keep long-lived watches on their own client connection so a reset does not affect other requests.

`GetTask` accepts a task ID and returns a validated `pwf-models::task::Task` with typed metadata, full optional timestamps, authored body text, and the opaque backing revision.
The native model exposes independently validated fields for borrowing or moving; every field accepts only parsed values; it does not imply launch readiness or graph-wide validity.
Metadata rejected by the record-to-task conversion returns `DATA_LOSS`; a missing task file returns `NOT_FOUND`.
The wire decoder reconstructs the model before the client returns it; CLI JSON only formats values and fetches the project title through `GetProject`.

`GetTaskRecord` exposes the stored record, including exact Markdown, raw metadata, file path, and revision.
The `TaskVault::get_task_record` port names this raw lookup explicitly.
The application task-record loader accepts a task ID and resolves its project once; lifecycle writers retain both the record and project for guarded persistence.
Status changes do not require unrelated metadata to pass the full `Task` conversion.
CLI Markdown and path output use this operation.
Raw records also support partial edits and repairs, lifecycle changes, dependency diagnostics, and session source loading.
Clearing or replacing tags need not parse their old value; appending tags must parse it before merging.

`GetTaskInspection` reads one record and returns checked semantic metadata or a repair diagnostic with the raw title, plus identity, status, revision, file and attachment paths, group, fold choice, and the live claim.
It shares metadata parsing with strict `GetTask`, but semantic metadata errors are an explicit successful repair outcome; storage and lookup failures still fail the read.

The native and protobuf projections preserve body presence: omitted means the caller excluded it, while a present empty value means an empty authored body.
The response never contains complete raw source.
The task adapter loads and hashes the complete selected file before projection; omitting the body reduces transport content without promising less file I/O.
Setup waiting and blocker-DAG retrieval remain separate operations.

Lists retain their own projection because summary reads omit bodies and detailed reads retain exact file contents, full lifecycle timestamps, placeholder-body diagnostics, and relationship diagnostics.
Build `ListedTask` directly without intermediate field copies.
Session preparation retains the heading and creation date it needs alongside source and revision.

Update, complete, and cancel accept that revision as an optional precondition; when omitted, the operation guards its own read revision.
Backlog guards the revision read by its own operation without a caller-supplied revision parameter.
Delete and closed-task activation retain the adapter-issued revision from preflight and verify it after confirmation.
A changed task file returns `ABORTED` before the operation changes a task file or trash destination.
Snapshot edits do not change a task revision.

`SearchTasks` is a read-only stream of ranked results from one search.
It accepts an optional project, a required all/title/body field selection, optional status and limit, a result detail level, and an optional live-claim filter.
An omitted project searches every project, including paused ones; omitted status includes every lifecycle state; omitted limit uses the server's `default_query_limit`.
Queries contain 1 to 64 whitespace-separated words and at most 4096 UTF-8 bytes; limits range from 1 through 100000.
The application matches every eligible task, counts matches beyond the limit, and projects full content only for selected results.
Ordered transport batches contain at most 256 tasks and target 2 MiB, while individual messages retain the shared 4 MiB transport limit.
Only the final batch marks completion; clients discard incomplete results and may safely retry the read.
CLI and MCP use a 20-second total search deadline; optional Claude ranking has a 15-second timeout and runs on the server's host.
At most four Claude rankings run concurrently; overload or ranker failure falls back to lexical results.

Search caching checks retained directory identity and file metadata on each query, so freshness does not depend on watcher delivery or debounce.
Changed files reload prepared text; malformed files fail rather than returning stale cached answers, and [duplicated IDs](#duplicated-task-ids) are left out.
If a task file vanishes, moves to the other folder, or is replaced during a search read, the search scans the directory once more. This can happen during a sync, a move between task folders, or an editor's atomic save. The second scan skips vanished files and fails if a file changes during its read.
Retention budgets cover prepared payload and per-query evaluations separately; in-flight snapshots and other caches are outside them.
See `store/task_search.rs` for budgets, eviction, metadata-check concurrency, and query-evaluation invalidation.
The task-file worker prepares decoding and search caches on the blocking pool.

`ListTasks` accepts either one `project_id` or a `project_scope` of distinct project IDs; the scope restricts an all-project listing, ignores unregistered and paused IDs, and is bound into the continuation token.
`ListTasks` is cursor-paginated.
An omitted or zero page size selects 100 tasks; the maximum is 256.
Folded and tree listings cap and page top-level rows instead of tasks; [`group.md`](group.md) owns their shape, and the folding mode and group filter are bound into the continuation token.
A continuation token is opaque and bound to the normalized filters, ordering, configured default priority, detail level, and page size, so changing the effective query invalidates the token.
Each request without a token reflects completed server mutations.
External edits follow the metadata index refresh rules below.
Continuation pages retain the first page's membership, ordering, and task metadata; relationship-status enrichment reads current direct statuses only for the selected page.

List snapshots retain continuation membership and metadata within bounded count, payload, and lifetime limits in `list_tasks/snapshots.rs`.
Expired, evicted, or pre-restart tokens return `INVALID_ARGUMENT`; restart without a token.
A continuation too large to retain uses a stateless cursor and rereads task state under the same refresh rules.

Summary lists read task frontmatter without loading or hashing task bodies.
Summary responses include identity, heading, file path, lifecycle status, project, effort, priority, tags, and creation date.
Preview and detailed lists filter and sort summaries, fold rows, and apply the requested cap before reading selected task files.
Detailed responses retain both the authored body and complete source; preview responses omit the source.
Both paths recheck the requested metadata filters against each fresh record.
If a selected record is missing or no longer matches, the whole containing top-level row is omitted without replacement or reordering; the hidden count remains the number excluded by the original cap.
Selected content is loaded before pagination so continuation snapshots retain that content.
Body, launch diagnostics, and dependency data are present only in detailed or preview responses.
Summary frontmatter reads use the Markdown reader's 1 MiB limit.

The watched index retains parsed summaries and task locations, excluding bodies and raw source.
Its limits and debounce/reconciliation intervals live in `obsidian/task_index.rs`; oversized directories and failed watches use fresh scans.
Server writes invalidate before returning, including retained and current symlink targets.
Aliases share canonical watches but retain original paths for event routing and snapshot exclusions.
External events debounce before the next read rescans; unknown or overflow events bypass debounce, and age-based reconciliation covers missed events.
Visibility also depends on OS delivery, scheduling, and scan duration.
Generated snapshots and file-read events do not invalidate the index.

Full-file reads load the selected file and verify its current frontmatter ID.
Detailed and preview selection follows index freshness; selected content reads current files.
Dependency checks, initial sequence seeding, and mutation discovery read current files.
Seeding and discovery need only frontmatter; guarded writes still read and verify complete affected files.
The unwatched Obsidian adapter constructor always reads current files.
Neither constructor uses the generated project snapshot as task state.

Session preview and dispatch are separate `pwf.v1.SessionService` operations.
`PlanSession` is a side-effect-free unary read.
`DispatchSession` owns confirmation and launch, returns only the launch target needed by the CLI, and is never retried automatically after an ambiguous transport failure.

Every task RPC uses the current user's OS-protected local IPC endpoint; there is no per-task authorization layer.
Successful synchronous mutations are observable through the next `GetTask` or `ListTasks` call without a continuation token.
A successful delete makes `GetTask` and `GetTaskRecord` return `NOT_FOUND`; deleting an already-missing task also returns `NOT_FOUND`.
The transport uses `INVALID_ARGUMENT` for malformed requests and cursors, `FAILED_PRECONDITION` for lifecycle or dependency constraints, `ABORTED` for stale revisions, and `DATA_LOSS` for malformed persisted task state.
Unexpected database, filesystem, or process failures return `INTERNAL`.

## Task-ID allocation

`ProjectStore` durably reserves IDs with an atomic `tasks_project_settings.last_task_number = MAX(last_task_number, floor) + 1`.
The floor includes IDs naming task files, plan files, documents directories, and Syncthing conflict copies in either task folder, including files delivered before the watcher indexes them.
`TaskVault::highest_named_task_id` reads entry names rather than task contents.
The first allocation also scans authoritative frontmatter to seed an uninitialized sequence, regardless of gaps or filenames.
Later allocations read no task files; the sequence survives title and directory changes and is bounded by the four-digit ID range.
Deletion and failed creation leave reservations and can create gaps.
The sequence records allocation history; task files define existence and status.

External imports not named by their IDs need `TaskVault::highest_task_id` and `ProjectStore::advance_task_sequence` reconciliation before creation resumes; there is no CLI reconciliation command.
Advancing a sequence does not lower an existing reservation.
Task insertion consumes the interactor-prepared `TaskInsertion` without another identity scan or full-record readback.
Interactors own revalidation after confirmation or other intervening steps; the adapter owns atomic no-clobber publication and revision checks.

## Lists and project snapshots

Task lists default to running tasks first, other active tasks next, and remaining statuses last.
The configured order applies within each group; an explicit order replaces that precedence.
Ordering reuses summary reads and live claim IDs before the cap, without fetching additional tasks or bodies.
The default shows at most `default_list_page_size` active tasks (ten when unset); `--all` selects all statuses and removes that default cap.
Use `--status backlog` to select deferred tasks explicitly.
Explicit status, ordering, and count flags still apply.
Lists then fold groups and blocked tasks into rows as [`group.md`](group.md) describes.
Snapshot sections do not hide, group, or order tasks, and there is no completion queue.
Detailed entries point directly to their task-file paths.

Projects opt into a generated `<task-directory-name>.md` through `pwf project edit <project> --snapshot-enabled true`; for example, `/projects/pwf` produces `/projects/pwf/pwf.md`.
Snapshot generation defaults to disabled; omitting this setting during an update preserves its value.
Disabling refresh leaves the last snapshot file in place.
The snapshot contains task checkbox links and a `### Notes` list, ordered by descending ID with every authoritative record included.
Editing a snapshot never changes task or note state; a later refresh replaces those edits.
Project rename moves the snapshot and its migration backup to their new directory-derived filenames without reading or rewriting their bytes.

The tasks module refreshes enabled projects when it starts and waits 60 seconds after each pass before starting another.
Paused projects remain eligible when snapshot generation is enabled.
One managed worker reads current task summaries and project notes before publishing each file through atomic replacement.
The same task files and notes produce the same bytes. The worker writes the snapshot only when those bytes differ, so boxes sharing a synced task directory converge on one file.
Each refresh removes Syncthing conflict copies of the snapshot, which hold only derived content.
Refresh failures are logged, preserve the previous snapshot, and do not fail mutations or stop other projects from refreshing.
Shutdown stops scheduling and waits for the current file operation to finish.
Refresh is best effort: concurrent source edits can leave the snapshot stale until a later pass.
There are no RPC hooks, durable work queues, or recovery records.
