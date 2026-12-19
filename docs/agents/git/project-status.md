# Project status and ordering

Read this when changing Projects status, watches, cache behavior, sorting, or pagination.
The application and server operations live under `crates/gtl-application/src/projects/` and `crates/gtl-server/src/services/viewer/`.

`ListViewerProjects` orders every git project in SQLite, joining the settings to the catalogue's projects, before selecting a bounded page.
The UI retains the selected page and its saved view and sort preferences.
Favorites always sort first, followed by the selected sort and project-ID tie breaking within each group.
Changing sort or a favorite starts at the first page.
Keep project-ID tie breaking deterministic.

From startup, the monitor in `crates/gtl-server/src/project_statuses.rs` caches status for every active project and updates it from filesystem watches. It also reconciles the cache when watches miss events or are unavailable.
The monitor sleeps until the next reconciliation, debounced change, or catalogue refresh is due. Watch events, settings writes on the server's own connection, foreground requests, and closed status streams wake it early. The catalogue subscription also wakes it when core projects or profiles change. A catalogue refresh every 60 seconds picks up settings writes from other connections, including replicated settings from peers.
`gtl ls`, the dashboards, and status sorting read that cache and recompute only projects with pending watch events, changed Git metadata stamps, missing watches, or changed catalogue entries.
`gtl s` and `gtl prompt` resolve their directory's repository and read that cache when it holds a project at the repository's top level, matched by exact path; other repositories, including linked worktrees, get a fresh read, as do requests the monitor rejects.
The stamps cover `HEAD`, the index, configuration, packed refs, and the branch, upstream, and comparison refs, so Git operations are seen before their events arrive.
Configuration stamps include loaded and missing include files, global ignore and attributes files, and symlink targets.
While a watch is being set up, events count for its worktree and metadata trees and the exact files it watches, never for other entries in those files' parent directories.
Validated summaries can be read while the monitor is busy; watch generations and metadata checks still reject invalidated results.
The visible Projects page subscribes to its selected IDs; paused projects are watched only while a page shows them.
Status reads run on workers pinned by repository path that retain opened repositories, and they do not write Git's index.
They keep refreshed stat information in memory instead, so clean filters such as Git LFS run again only after a file's stat changes.
A read records only stats that predate its start, because a stat it never compared could hide an edit or keep an undone edit reported as changed.
Ahead counts and merge bases stay in process only for merge-free histories; other ranges use Git.

`gtl s -w` lists every worktree of the repository with two counts, the same from whichever worktree it runs in.
The base count compares each linked worktree with the primary checkout's branch, or its commit if HEAD is detached. It compares the primary checkout with its registered project's comparison branch. Linked worktrees use that comparison branch when the primary checkout has no commit or when there is no primary checkout, as in a bare repository.
Rows whose comparison branch [resolves to no branch](projects.md#comparisons) have no base count, and the header names the missing branch.
The upstream count compares each branch with its configured upstream as the last fetch recorded it, or, without an upstream or once the upstream branch is gone, counts its commits on no remote-tracking branch; the command does not fetch.
[`WorktreeStatuses`](../../../crates/gtl-models/src/repository/worktree_status.rs) owns the row order, and [`WorktreeStatus::has_work`](../../../crates/gtl-models/src/repository/worktree_status.rs) decides which linked worktrees the Branches panel shows.
It reads worktree topology, commit IDs, and branch upstreams for every request.
Unchanged worktrees reuse their counts while their commit, base tip, and upstream tip, or the set of remote-tracking tips for commits on no remote, stay the same, after validating metadata and watch generations.
Shallow histories, grafts, replacement refs, and unsupported graph metadata use fresh Git comparisons.
The server retains watched dirty summaries for at most four repositories and 64 worktrees per repository, using the same path-pinned status workers.
Active catalogue repositories warm in the background; reconciliation refreshes one worktree at a time without holding the group lock during its scan.
Warmup lists worktrees only for repositories whose common Git directory registers a linked worktree, rereading that directory on every pass.
Missing watches, invalidated summaries, unavailable results, and worktrees beyond the cache bounds receive fresh reads.
Initial watch setup and the first filesystem scan are separate costs from steady-state command latency.

Cache completed summaries across page or presentation changes and mark stale values after a refresh failure.
Discard cached data when the server instance changes.
Reuse status-index entries only when source path, branch setting, and freshness match.

Test SQL ordering and pagination, and watcher fallback and cancellation, when the corresponding behavior changes.

## Branch state

`WatchProjectBranches` streams branch state for active projects in the requested scope and uses the default scope if the request omits it. The native terminal's [Branches panel](../../gui/branches.md) asks for every project. The browser's [Home Branches section](../client.md#git-and-tasks-modules) uses the default scope. `PushProjectBranch` pushes one project's branch to `origin` regardless of push-all exclusions. `RefreshProjectBranches` asks for `origin` to be fetched soon; both clients send it when their Branches view opens.
[The branch state worker](../../../crates/gtl-server/src/project_branches.rs) runs while at least one stream subscribes. It reads every active project and the default scope, and each stream applies its own scope filter as other project queries do. The worker subscribes to the status monitor and compares each checked-out branch with `origin` and any remote named after a configured peer (`[remote] hosts`, passed in by mimux-server). It compares again after a status change or fetch round, and immediately after the module pushes a branch. It polls linked worktrees on a short interval because the status monitor does not watch them.
The fetcher runs on a fixed interval even without subscribers. It runs `git fetch` against a peer when the [box sync](#box-sync) probe finds something to fetch. With `git.periodic_fetch` enabled, it also runs `git fetch origin` in each active checkout on a longer interval. That interval starts when the previous origin fetch finishes. The fetcher runs the command on the first round after the interval expires. Outside an open Branches view, the GitHub counts may lag by that interval. Each fetch is bounded and disables Git and SSH prompts.
`RefreshProjectBranches` has the fetcher run a round that fetches `origin` once the running round ends and the server's start has settled, unless a round that fetched it ended within a short spacing; the fetcher runs one round at a time, and requests that arrive meanwhile count as one.
[The application slice](../../../crates/gtl-application/src/projects/branches.rs) owns the comparisons, the fetch, and when a peer's fetch is due, and the worker's constants and its `OriginFetches` own the intervals.
[Branch state watches](../../../crates/gtl-server/src/project_branches.rs) admit the service's streams and mimux-server's browser stream, `StreamOpen.git_branches`, under one watcher limit.
Both clients use [the branch state's rules](../../../crates/gtl-models/src/projects/branches.rs) to flag checkouts that need attention and decide when to offer Push.
The server test [project_branches](../../../crates/gtl-server/src/server/tests/project_branches.rs) covers the stream, push, and a box sync round against real repositories.

### Box sync

[The user settings](../../connections.md#syncing-git-checkouts) control which projects join a round. `UpdateProjectBoxSync` sets or clears [this machine's project override](../../../crates/gtl-application/src/projects/update_project_box_sync.rs), and the branch stream carries both the override and the server default. The worker reads the [overrides](../../../crates/gtl-application/src/projects/box_sync.rs) with the active projects before probing peers. A failed read skips the round.
In each fetch round, [box sync](../../../crates/gtl-server/src/box_sync.rs) updates peer remotes and fast-forwards eligible shared checkouts that have opted in. Each box writes to its own checkouts, so the two boxes together sync in both directions.

- Before fetching, the worker makes one SSH connection per peer. It checks which local active projects the peer also has at the same absolute path and lists the peer's branch tips and tag names for each. If a peer is unreachable, the round skips its fetches and leaves the corresponding checkouts and configuration as they are.
- The round fetches a shared checkout from a peer only when [the probe's listing](../../../crates/gtl-models/src/projects/branches.rs) holds a branch tip or a tag name this box has not fetched from it, so a round in which nothing moved on a peer costs that peer the probe's one connection. A copy whose refs the peer could not list is fetched every round, as is one holding a tag a fetch cannot bring.
- For each shared checkout, [the remote setup](../../../crates/gtl-application/src/projects/converge_peer_remotes.rs) configures a remote named after each peer that has the checkout. Each remote points to `<peer>:<path>` with no separate push URL. The setup sets `receive.denyCurrentBranch=updateInstead` to accept pushes into the checked-out branch. If `[remote] upstream` names one of those peers, the checked-out branch tracks that peer's branch of the same name. Setup updates settings that differ and keeps existing remotes.
- Each checkout runs remote setup, peer fetches and fast-forwards together. A setup failure skips that checkout's peer sync. A failed fetch skips that peer. The optional origin fetch runs independently afterward.
- [The fast-forward](../../../crates/gtl-application/src/projects/fast_forward_from_peer.rs) requires the probe and the fetched remote branch to agree on the commit. Missing or unlisted branches wait for another round. Matching local and peer tips skip the working tree scan. Otherwise [`PeerSync`](../../../crates/gtl-models/src/projects/branches.rs) requires a clean checkout behind without divergence. The worker copies missing Git LFS objects, checks for edits after a copy and rechecks the branch and both tips before merging the verified commit. Git runs `merge --ff-only` with post-merge hooks and refuses to overwrite ignored files. Linked worktrees are left alone.
- [The SSH adapter](../../../crates/gtl-infra/src/peer_checkouts.rs) runs the probe and `rsync` without prompts, and each step uses the limits defined in its implementation. The worker logs failures by checkout and continues with the others.

mimux-server passes the `[git]` settings, `[remote] hosts` and `[remote] upstream` with that adapter as the module's `GitBoxSync`; the test harness defaults to peers it cannot reach and can map each peer to a local directory instead, and runs a round on demand.
