# Project status and ordering

Read this when changing Projects status, watches, cache behavior, sorting, or pagination.
The application and server operations live under `crates/gtl-application/src/projects/` and `crates/gtl-server/src/services/viewer/`.

`ListViewerProjects` orders every git project in SQLite, joining the settings to the catalogue's projects, before selecting a bounded page.
The UI retains the selected page and its saved view and sort preferences.
Favorites always sort first, followed by the selected sort and project-ID tie breaking within each group.
Changing sort or a favorite starts at the first page.
Keep project-ID tie breaking deterministic.

From startup, `crates/gtl-server/src/project_statuses.rs` keeps every active project's status warm behind filesystem watches; reconciliation covers missed or unavailable watches.
Its monitor sleeps until the next reconciliation, debounced change, or catalogue refresh is due; watch events, settings writes on the server's own connection, changes to core's projects and profiles, which the catalogue port's subscription reports, foreground requests, and a status subscriber's stream closing wake it early, and a 60-second catalogue refresh recovers settings writes from any other connection, such as a peer's replicated settings.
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
The base count compares each linked worktree with the branch checked out in the primary checkout, or its commit when detached, and the primary checkout with its project's comparison branch, which it lacks without a registered project; with no primary checkout holding a commit, as in a bare repository, the linked worktrees compare with the comparison branch.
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
Replacement-server data must be discarded.
Reuse status-index entries only when source path, branch setting, and freshness match.

Test SQL ordering and pagination, and watcher fallback and cancellation, when the corresponding behavior changes.

## Branch state

`WatchProjectBranches` streams the branch state of the active projects its request's scope filter covers, the default scope when it names none: the native terminal's [Branches panel](../../gui/branches.md) asks for every project, and the browser's [Home Branches section](../client.md#git-and-tasks-modules) follows the default scope. `PushProjectBranch` pushes one project's branch to `origin` regardless of push-all exclusions. `RefreshProjectBranches` asks for `origin` to be fetched soon; both clients send it when their Branches view opens.
[The branch state worker](../../../crates/gtl-server/src/project_branches.rs) runs while a stream follows it, reading every active project and the default scope, which each stream narrows to its filter as other project queries do: it takes each project's status from the status monitor's subscription, compares the checked-out branch with `origin` and with each remote named after one of mimux's configured hosts (`[remote] hosts`, which mimux-server passes as the module's peers) again when that status changed, a fetch round ended, or the module pushed the branch, which it compares at once rather than after the monitor notices the moved remote-tracking ref, and rereads linked worktrees on a short interval, since the monitor does not watch them.
Its fetcher runs a round on a fixed interval whether or not anything watches, so behind counts follow the remotes: `git fetch` of a peer's remote only where [the box sync's](#box-sync) probe shows something to fetch, and, with `git.periodic_fetch` enabled, `git fetch origin` in each active project's checkout on the round after a longer interval passed since the last such fetch ended, so the GitHub counts outside an opened Branches view can be that old, each bounded and with Git's and SSH's prompts off.
`RefreshProjectBranches` has the fetcher run a round that fetches `origin` once the running round ends and the server's start has settled, unless a round that fetched it ended within a short spacing; the fetcher runs one round at a time, and requests that arrive meanwhile count as one.
[The application slice](../../../crates/gtl-application/src/projects/branches.rs) owns the comparisons, the fetch, and when a peer's fetch is due, and the worker's constants and its `OriginFetches` own the intervals.
[Branch state watches](../../../crates/gtl-server/src/project_branches.rs) admit the service's streams and mimux-server's browser stream, `StreamOpen.git_branches`, under one watcher limit.
Which checkouts need a look and whether Push is offered are [the branch state's own rules](../../../crates/gtl-models/src/projects/branches.rs), which both clients follow.
The server test [project_branches](../../../crates/gtl-server/src/server/tests/project_branches.rs) covers the stream, push, and a box sync round against real repositories.

### Box sync

[The user settings](../../connections.md#syncing-git-checkouts) control which projects join a round. `UpdateProjectBoxSync` sets or clears [this machine's project override](../../../crates/gtl-application/src/projects/update_project_box_sync.rs), and the branch stream carries both the override and the server default. The worker reads the [overrides](../../../crates/gtl-application/src/projects/box_sync.rs) with the active projects before probing peers. A failed read skips the round.
Each fetch round keeps the opted-in checkouts the boxes share converged and fast-forwarded, through [the box sync](../../../crates/gtl-server/src/box_sync.rs); each box writes to its own checkouts only, so the two boxes together cover both directions.

- Before the fetch, one SSH probe per peer asks which active projects checked out here the peer also holds at the same absolute path, and lists each copy's branch tips and tag names; an unreachable peer holds none that round, so its checkouts keep their configuration, are not fetched from it, and stay as they are.
- The round fetches a shared checkout from a peer only when [the probe's listing](../../../crates/gtl-models/src/projects/branches.rs) holds a branch tip or a tag name this box has not fetched from it, so a round in which nothing moved on a peer costs that peer the probe's one connection. A copy whose refs the peer could not list is fetched every round, as is one holding a tag a fetch cannot bring.
- For each shared checkout, [convergence](../../../crates/gtl-application/src/projects/converge_peer_remotes.rs) gives it a remote named after each peer holding it, at `<peer>:<path>` with no push URL, accepts pushes into its checked-out branch (`receive.denyCurrentBranch=updateInstead`), and, when `[remote] upstream` names one of those peers, has its checked-out branch track that peer's branch of the same name. It reads each key first and writes only drifted ones, and it never removes a remote.
- After the fetch, [the fast-forward](../../../crates/gtl-application/src/projects/fast_forward_from_peer.rs) reads the checkout's status and refs again and applies [`PeerSync`](../../../crates/gtl-models/src/projects/branches.rs) to each peer's copy: a clean checkout whose branch is only behind first copies the peer's missing Git LFS objects, when it uses Git LFS, then runs `git merge --ff-only`, so `post-merge` hooks fire. A checkout with uncommitted changes, or one that diverged, is held, and the branch state shows the same rule's verdict, since it compares the same remote-tracking refs. Linked worktrees are left alone.
- [The SSH adapter](../../../crates/gtl-infra/src/peer_checkouts.rs) runs the probe and `rsync` without prompts, and every step is bounded by its owner's constants; a failure in one checkout is logged and leaves the others to go on.

mimux-server passes the `[git]` settings, `[remote] hosts` and `[remote] upstream` with that adapter as the module's `GitBoxSync`; the test harness defaults to peers it cannot reach and can map each peer to a local directory instead, and runs a round on demand.
