# Task groups and list folding

Related tasks take one row in task lists.
Groups are explicit per-project containers; blocker folding nests a blocked task under the task it waits on.
Follow [`task.md`](task.md) for task identity, the dependency DAG, and list pagination, and [`architecture.md`](architecture.md) for ownership rules.

## Owners

| Concern | Owner |
| -- | -- |
| Group names, paths, and fold choices | `crates/pwf-models/src/task/group.rs` |
| Group tree, path resolution, and group interactors | `crates/pwf-application/src/task/group.rs` and `group/` |
| Persistence port | `crates/pwf-application/src/ports/task_groups.rs` (`TaskGroupStore`) |
| Categorizer port | `crates/pwf-application/src/ports/task_grouping_advisor.rs` |
| Folding | `crates/pwf-application/src/task/list_tasks/folding.rs` |
| SQLite adapter | `crates/pwf-infra/src/task_group_store.rs` |
| Claude adapter and its instructions | `crates/pwf-infra/src/task_grouping_advisor.rs` and `.md` |
| RPC contract | `crates/pwf-wire/proto/pwf/v1/task_group_service.proto`, plus the folding and group fields in `task_service.proto` |
| Server handlers | `crates/pwf-server/src/services/task_group.rs` |

## Concepts

- A group name follows the tag rules: input is trimmed, lowercased, and `-` becomes `_`; the stored name is snake_case, at most 64 characters, and unique within its project.
- A group may have a parent group in the same project.
  Paths such as `release_prep/docs` name a group with its ancestry, at most eight levels deep.
  A bare name finds a group at any depth. A path must also match its ancestry.
- A task belongs to at most one group.
  Groups have no status.
- A task is blocked while at least one existing direct blocker is active, backlogged, or cancelled.
  Done and missing blockers do not block.
- A fold choice classifies a blocked task: `followup` folds under its blocker, and `independent` keeps its own row.
  Unclassified blocked tasks fold.
  Choices are stored for any task.

## Persistence

Migration `0006_task_groups.sql` adds `task_groups`, `task_group_members`, and `task_fold_choices`.
Members and fold choices are keyed by project ID and task number, and every project reference uses `ON UPDATE CASCADE`, so a project-ID rename carries grouping in its transaction.
Parent and member group references are composite with the project ID, so they cannot cross projects.
Rows for deleted tasks remain and are ignored; task numbers are never reused, so a restored task keeps its grouping.
`mimux data` snapshots carry the tables with mimux's database.

Grouping rows are authoritative for membership and fold choices; task files define existence, status, and `blocked_by`.

`TaskGroupStore::apply_task_group_changes` applies one ordered change set in a single `BEGIN IMMEDIATE` transaction.
Removing a group moves its subgroups to its parent and deletes its membership rows.

## Operations

- Assigning a path creates missing groups along it and reports each created path.
  Task add, edit, and clone resolve the path before writing the task file, so an invalid path changes nothing.
  Clone copies membership and fold choice.
- The task file and the grouping rows are separate stores.
  A grouping write that fails after the file write reports the task ID and whether the file changed; there is no recovery journal.
- A group edit renames, reparents, or both.
  Reparenting rejects cycles, unknown parents, and results deeper than eight levels.
  Removal ungroups members and lifts subgroups to the parent.
- Group mutations and accepted proposals run under the server mutation guard and append no task changes.
  `UpdateTask` appends its usual change even when only grouping changed.

## Folding

`ListTasks` folds after sorting and before the cap, so caps, `hidden`, and pages count rows.
Folding is a pure function over the sorted tasks, the group trees, and each task's unresolved blockers.

- Each group is a container, and a project's ungrouped tasks share its root container.
  Blocker folding links only tasks in the same container and project.
- A task folds under its first unresolved blocker, in `blocked_by` order, that is listed in the same container, unless it is `independent`.
  A fold that would close a cycle from hand-edited files is skipped.
  Dependents nested deeper than 32 levels attach to their ancestor at that depth.
- A group row nests subgroups and blocker rows.
  It carries its listed member count, including nested members, and a representative chosen regardless of list order: running members first, then active ones, then those without unresolved blockers, then higher priority, then the member the most listed open tasks wait on, directly or transitively, then the lowest task number.
  Groups with no listed members are absent.
- Each row sorts at the position of its highest-ranked member, so a running member can move the row up.
  Inside a group, ties on the list's sort keys use the number of listed open tasks waiting on the row's most depended-on member, highest first. The final tie-break is the lowest task number, replacing the usual ID tie-break.
  Ordering by `id` never ties.
- Every listed task carries `blocked`, its group path, and its fold choice.

`ListTasksRequest.folding` selects the shape.
`UNSPECIFIED` and `FOLDED` return collapsed `rows`: group rows hold no members and task rows hold no dependents, only counts.
`TREE` returns the same rows fully expanded.
`FLAT` returns one `tasks` entry per task.
`ListTasksRequest.group` takes a name or path, requires `project_id`, and lists that group's contents expanded; `FLAT` with a group lists the subtree's tasks.
Folding and group are bound into continuation tokens, and only top-level rows start pages.
Snapshot accounting includes members.

`SearchTasks` stays flat and accepts the same group name or path with a required project.
The filter includes descendants and applies before lexical or model ranking, match counts, and the result cap.
Results carry the group path and fold choice from the same grouping read used for filtering; `blocked` stays false because computing it would read the watched task index.

## Categorizer

`ProposeTaskGrouping` asks the `grouping_model` setting's Claude model, through `claude -p` with no tools, MCP servers, setting sources, or thinking, to propose groups and fold choices for one project.
It reads at most 200 open tasks, newest first, that are ungrouped or blocked and unclassified, with each blocker's status and a 400-character body excerpt, plus the existing group tree.
Prompts are bounded to 96 KiB and answers to 256 KiB; the model has 120 seconds, and at most two proposals run at once.

The server drops unknown or ineligible task IDs, invalid names, and duplicate members, keeps at most 32 group proposals, and returns one-line reasons.
Proposing changes nothing.
The RPC is server-streaming with exactly one message so the call can outlast the client's 20-second unary deadline; clients wait up to 150 seconds.
Dropping the stream stops the model process.

`ApplyTaskGrouping` takes the accepted subset and applies it in one transaction.
Inputs naming other projects, repeating tasks, or forming invalid parents return `INVALID_ARGUMENT`; tasks that closed, disappeared, joined a group, or were classified since the proposal return `FAILED_PRECONDITION`, and nothing is applied.

## Status codes

Unknown groups return `NOT_FOUND`, taken names `ALREADY_EXISTS`, and cycles, excess depth, or path conflicts `FAILED_PRECONDITION`.
A group filter without a project returns `INVALID_ARGUMENT`.
A stored group tree that is no longer valid returns `DATA_LOSS`.
Categorizer overload returns `RESOURCE_EXHAUSTED`, timeouts `DEADLINE_EXCEEDED`, and model failures `UNAVAILABLE`.

## Frontends

[`cli.md`](cli.md) owns `pwf group` and the list flags and rendering; [`mcp.md`](mcp.md) owns the tool parameters and lines.
The TUI and the Neovim picker request `TREE` lists and fold them locally, so expanding a row needs no server request.
[`tui.md`](tui.md) describes collapsible rows, the metadata form's group and fold fields, and proposal review with `G`. [`nvim.md`](nvim.md) describes folded rows and nested member pickers.
Both keep their 50-row caps on top-level rows.
The TUI's blocker selector still lists `FLAT`.
