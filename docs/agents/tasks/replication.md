# Replication between boxes

Each replication participant runs `pwf-server` over its own database and local task files.
Servers serve independently and converge when peers are reachable.
Task files move between boxes through a file synchronizer (Syncthing for the shared task directory) or through the git checkouts that hold them; the servers replicate only state that lives in their databases.
Follow [`architecture.md`](architecture.md) for ownership rules and [`task.md`](task.md) for task identity and the change log.

## Owners

| Concern | Owner |
| -- | -- |
| Fleet configuration and versions | `crates/pwf-models/src/replication.rs` |
| Replicated state contract | `crates/pwf-wire/src/replication.rs` |
| RPC contract and mapping | `crates/pwf-wire/proto/pwf/v1/replication_service.proto`, `crates/pwf-wire/src/proto/replication.rs` |
| Versioning, merge planning, and grouping repair | `crates/pwf-application/src/replication.rs` and `replication/` |
| Persistence port | `crates/pwf-application/src/ports/replica_store.rs` (`ReplicaStore`) |
| SQLite adapter | `crates/pwf-infra/src/project_store/replica.rs` and `replica/` |
| Configuration file | `crates/pwf-infra/src/replication_config.rs` |
| Peer service, peer following, and change notices | `crates/pwf-server/src/services/replication.rs`, `crates/pwf-server/src/replication.rs` and `replication/` |
| Conflict copies of task files | `crates/pwf-application/src/task/resolve_task_conflict_copies.rs`, `crates/pwf-infra/src/obsidian/store/task_conflict_copy.rs`, `crates/pwf-server/src/task_file_changes.rs` |

## Configuration

The server reads `pwf/replication.toml` below the platform configuration directory, so `$XDG_CONFIG_HOME/pwf/replication.toml` on Linux, or the file named by `PWF_REPLICATION_CONFIG`.
Configure each participant with its box name and peer sockets:

```toml
box_name = "gus" # this box; 1-64 ASCII letters, digits, '-', '_', or '.'
peer_socket_dir = "/run/user/1000/box-peers" # absolute
peers = ["tower"] # other boxes; at most 16, distinct, excludes box_name
seed_from = "tower" # optional; one of peers
```

An absent file means the box serves standalone.
Unknown keys, files over 64 KiB, invalid names, and a `seed_from` outside `peers` are rejected: the server logs the error, serves standalone, and `pwf doctor` reports a failed `replication` check.
The server reads the file once at startup; restart it to apply changes.
[Task landing](task.md#landing) reads `box_name` and `peers` from the same file on each run and uses them as SSH aliases.

For each peer, the box's transport exposes the peer's server socket at `<peer_socket_dir>/<peer>/pwf.sock` while a forward is connected.
The directory must be owned by the current user with mode 0700, the same check a client's `socket_path` passes.
A missing socket or refused connection means the peer is unreachable.

## Replicated state

The replicated resources are the project registry and task grouping:

| Collection | Key | Value |
| -- | -- | -- |
| Projects | project ID | title, source, tasks location, Obsidian vault, creation time |
| Project pauses | project ID | paused or not |
| Project snapshot settings | project ID | generated snapshot enabled or not |
| Project landings | project ID | built-in or the landing command; off is absence |
| Task groups | project ID and group name | parent group |
| Group members | task ID | group name |
| Fold choices | task ID | follow-up or independent |

Pause state, the snapshot setting, and the landing replicate apart from the other project fields, so pausing a project on one box never carries that box's copy of its paths.
A landing that is off has no entry, and turning it off records a removal, so a box that never set one, including one upgraded after its peer set it, records nothing that could replace the peer's choice.
Paths below the home directory use the `~/` form, so each box resolves them against its own home.
A project-ID rename removes the old project and adds the new one, and its groups follow.
Each project's task-ID allocation counter, `last_task_number`, replicates too but merges by maximum.

Box-local state does not replicate: settings files, `client.toml`, the task change log, stored request results, and session associations.
Each server records task-file edits it detects in its own change log.
Live task claims are shared but never stored: see [Live claims](#live-claims).

## Versions

Every resource carries the version of its last write: a hybrid logical clock reading, Unix milliseconds shifted left by 16 bits plus a counter, then the writing box's name.
Each box persists its clock and advances it past every version it merges, so a write made after seeing another box's write supersedes it.
Removals stay as versioned tombstones.

The registry tables stay the source for local reads and writes.
After each registry write, and before every merge or served state, the server compares the tables with the recorded entries and versions each difference as a write by this box, inside one `BEGIN IMMEDIATE` transaction.
The first comparison after migration `0007_replication.sql` records every existing row with the legacy version zero instead.
Standalone boxes version writes without a box name.

## Merging

A merge is commutative and idempotent.
For each resource, the later version wins; identical versions, which only legacy rows share, keep the greater value.
Group repair and project collisions, below, apply the same rules on every box, so boxes that have pulled each other's state hold identical entries.

`seed_from` names the peer whose legacy rows are authoritative.
Until the first sync from it completes, this box's legacy rows lose to the seed's rows, whatever their version, and are dropped without a tombstone when the seed lacks them; versioned rows still merge by version.
The box reports `seed_pending` in its served state meanwhile, and peers ignore its legacy rows.
Completion of each peer's first sync is recorded in `replica_peers`.

The merged entries are applied to the registry tables in the same transaction.
A project's row is written from its merged fields and settings, and the grouping of every affected project is rewritten from its merged entries.
Concurrent edits can merge into a group whose parent is missing, cyclic, or deeper than eight levels, or into a member of a removed group: missing parents become roots, each cycle detaches its first group by name, the ancestor at the depth limit becomes a root, and members of missing groups are ungrouped.
The repairs become new writes by the merging box.
Settings, grouping values, and allocation counters wait until the project exists locally.
A peer project whose title, compared without ASCII case, or task directory collides with another project is left out and logged once; the next pull retries it after the user renames one of them.

## Peer protocol

`pwf.v1.ReplicationService` has two RPCs.
`GetReplicaState` returns the serving box's name, its `seed_pending` flag, every entry, and the allocation counters; a standalone box returns `FAILED_PRECONDITION`, and a request naming the serving box returns `INVALID_ARGUMENT`.
A response carries at most 200,000 resources within the 4 MiB message limit.
`WatchReplicaChanges` sends a heartbeat first and then every five seconds, a notice after each change to the served state, and the serving box's live claims, at most 10,000 per message, as [Live claims](#live-claims) describes; at most 16 streams may be open, and shutdown ends them with `UNAVAILABLE`.
Both RPCs pass the usual release check.

Each server follows each peer from its own task: it connects with a one-second timeout, opens the change stream, pulls once, and pulls again after each change notice and every 60 seconds.
It checks that the socket reached the named peer, then merges under the mutation guard.
A silent or ended stream and a refused connection trigger bounded exponential retry; incompatible peers use a longer retry interval.
`ReplicationTiming` in `crates/pwf-server/src/replication.rs` owns silence, heartbeat, retry, and safety-pull intervals.
The server logs peer-state transitions and merges that change entries.
Local serving continues while peers are unreachable.

## Live claims

Reads, lists, `--running` filters, and session warnings use peer claims alongside local claims.

- The change stream carries the serving box's own claims, never those it shows for its peers: the full list after the first heartbeat and again after each grant or release.
- A follower replaces that peer's claims with each list and drops them when its session with the peer ends, so a stopped or unreachable box's claims disappear within the 15-second silence limit.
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
- Only the fleet's first box by name resolves conflict copies at once.
  Other boxes leave a copy for two minutes after first seeing it, then resolve it themselves, which covers a resolver that is off or runs an older release; renumbering is deterministic and an earlier renumbering is detected, so a late second resolver removes the copy instead of creating a duplicate.
- Each box files tasks into the [task folders](task.md#task-folders) their statuses name, whichever box changed the status.
  Two boxes that move one task leave identical bytes at one path, and a box that sees the task in both folders mid-delivery reports a duplicate ID until the synchronizer finishes.
  Conflict copies are resolved in the folder that holds them, and a renumbered copy starts there.
- The project snapshot worker renders each enabled project's snapshot deterministically from its task files and notes, leaves the file untouched when the bytes match, and removes Syncthing conflict copies of the snapshot, so servers on several boxes converge on one file.

## Diagnostics

`pwf doctor` reports the `replication` configuration, `replication peers` that have not completed a first sync, and `conflict copies` left in registered task directories.
Live peer state is in the server log.

## Verification

`crates/pwf-application/src/replication/` tests merge planning, seeding, convergence order, and grouping repair with plain values.
`crates/pwf-infra/src/project_store/replica/tests.rs` tests the legacy baseline, seeded convergence, renames, and removals against real SQLite registries.
`crates/pwf-server/tests/replication.rs` runs two real servers whose sockets sit where each expects its peer's forward, and `crates/pwf-server/tests/task_conflict_copies.rs` covers the task-file worker's conflict-copy resolution.
