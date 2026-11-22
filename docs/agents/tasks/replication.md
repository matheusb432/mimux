# Replication

The tasks module replicates its project settings and task grouping between joined boxes through mimux's replica layer, which [Backend](../backend.md#replication) owns: its versions, change stream, parking, joins, and presence lists.
The task files themselves sync through Syncthing; [Shared task files](#shared-task-files) covers how each box reads them.

| Topic | Code |
| -- | -- |
| Record kinds, their values, and their apply rules | `crates/pwf-infra/src/record_kinds.rs`, `crates/pwf-wire/src/replica.rs` |
| Capture triggers | `crates/mimux-migrator/migrations_tasks/` |
| Group repair | `crates/pwf-application/src/task/group/repair_group_tree.rs` |
| Live claims as presence | `crates/mimux-server/src/tasks_module.rs`, `crates/pwf-server/src/module.rs` |
| Legacy versions | `crates/pwf-infra/src/database/legacy_import.rs` |
| Conflict copies | `crates/pwf-application/src/task/resolve_task_conflict_copies.rs`, `crates/pwf-infra/src/obsidian/store/task_conflict_copy.rs`, `crates/pwf-server/src/task_file_changes.rs` |

## Record kinds

The module registers these kinds, in the order a page applies them:

| Kind | Key | Value |
| -- | -- | -- |
| `tasks.project` | project ID | tasks location and Obsidian vault |
| `tasks.project_snapshot` | project ID | generated snapshot enabled or not |
| `tasks.project_landing` | project ID | built-in or the landing command; off is the record's absence |
| `tasks.task_number` | project ID | the task-ID allocation counter |
| `tasks.task_group` | `<project ID>/<group name>` | parent group |
| `tasks.task_group_member` | task ID | group name |
| `tasks.task_fold_choice` | task ID | follow-up or independent |

Values travel as JSON.
A project's title, directory, and pause are core's project list's, which replicates them as core's records; [the architecture](architecture.md#application-interactors) describes the catalogue the module reads them through.
A `tasks.project` value from a box on an older release also carries the title, source, and creation time, which the module ignores.
The snapshot setting, the landing, and the counter are records of their own, so a change to one never carries the other box's copy of the rest.
Turning a landing off records a tombstone, so a box that never set one records nothing that could replace the peer's choice.
Paths below the home directory travel in the `~/` form, so each box resolves them against its own home.
Group names are at most 59 characters, so a group's key fits the layer's key bound.

Box-local state does not replicate: settings files, `client.toml`, the task change log, stored request results, and session associations.
Each box records the task-file edits it detects in its own change log.

## Applying

The layer keeps the newer version of each record, as for every module; the tasks module adds these rules:

- A project, group, member, or fold choice whose project or group has not arrived waits parked until it has.
- A peer's project settings whose task directory another project here holds park as a clash until the user moves one of them.
- Settings whose project core's list lacks here apply and stay hidden until core's record of the project arrives.
- Task-number counters merge by maximum, so an ID either box allocated is never reused.
- Concurrent edits can leave a group whose parent is cyclic or deeper than eight levels: each cycle detaches its first group by name, and the ancestor at the depth limit becomes a root.
  A removed group's children become roots and its members ungrouped.
  Every box repairs alike, and the repairs are new writes of the applying box.
- A removed project takes its groups, members, and fold choices with it at the removal's version.

After a page applies, the module rereads its projects and watches the task directories they name.

## Live claims

Reads, lists, `--running` filters, and session warnings use the peers' claims alongside this box's.

- This box publishes its own claims as the tasks module's presence list after each grant or release; each claim travels as a `pwf.v1.TaskClaim`.
- The observing box shows a peer's claims from its list until the peer's stream ends, so a stopped or unreachable box's claims disappear with its stream.
- When several observed claims name one task, the latest grant wins, with ties broken by claimant box name and agent.
  A peer's claim is reported as `held` to a request without takeover; a takeover is granted locally, and the peer's holder is not notified.

## Shared task files

Task files are the authority for task existence and status on every box.
Each server's task-file worker imports the files a synchronizer delivers like any other external edit.

- Syncthing artifacts are never read as tasks: [`task.md`](task.md) lists the conflict-copy and download names that every scan skips.
- Task ID allocation reserves one past both the allocation counter and the highest ID that names any entry in the task directory, so an ID created on another box that arrived as a file is never reused.
- When both boxes created the same ID while apart, Syncthing keeps one file and leaves the other as `<ID>.sync-conflict-<date>-<time>-<device>.md`.
  A copy whose task differs from the file holding its ID, by `created_at` when both have one and by title otherwise, moves to a freshly reserved ID: its bytes are kept with only the frontmatter `id` replaced, a plan conflict copy and documents-directory conflict copies from the same device move with it, and the copy is removed only if it is unchanged.
  A copy identical to the task file, or already held by another task under that task's ID, as after an interrupted renumbering, is removed.
  A copy of the same task edited on both boxes, or of a task no file holds, stays: the server logs a warning once and `pwf doctor` lists it until the user merges the edits and deletes it.
- Only the fleet's first box by name, among this box and its joined peers, resolves conflict copies at once.
  Other boxes leave a copy for two minutes after first seeing it, then resolve it themselves, which covers a resolver that is off or runs an older release; renumbering is deterministic and an earlier renumbering is detected, so a late second resolver removes the copy instead of creating a duplicate.
- Each box files tasks into the [task folders](task.md#task-folders) their statuses name, whichever box changed the status.
  Two boxes that move one task leave identical bytes at one path, and a box that sees the task in both folders mid-delivery treats its ID as [duplicated](task.md#duplicated-task-ids), leaving the task out of reads, until the synchronizer finishes.
  Conflict copies are resolved in the folder that holds them, and a renumbered copy starts there.
- The project snapshot worker renders each enabled project's snapshot deterministically from its task files and notes, leaves the file untouched when the bytes match, and removes Syncthing conflict copies of the snapshot, so servers on several boxes converge on one file.

## Diagnostics

`pwf doctor` reports the boxes the module replicates with and the `conflict copies` left in registered task directories; `mimux workspace status` reports each peer's replication and presence lists.

## Verification

`crates/pwf-infra/src/record_kinds/tests.rs` applies each kind's rules against a real database, `crates/pwf-application/src/task/group/repair_group_tree.rs` tests the group repair, `crates/pwf-server/src/module/tests.rs` peer claims, and `crates/mimux-server/tests/tasks_module.rs` the legacy import's versions.
`crates/pwf-tests/tests/module/task_conflict_copies.rs` covers the task-file worker's conflict-copy resolution.
