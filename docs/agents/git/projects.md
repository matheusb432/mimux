# Managed projects

Git Tools stores its catalogue in `gtl.db`.
CLI batch operations and Diff unpushed projects use active, managed entries.
The dashboard uses server-side filtering, sorting, and pagination.
`gtl.v1.ProjectService` owns creation and lifecycle, including the dashboard's pause toggle; `ViewerService` owns desktop discovery, import, comparisons, and status.

## Dashboard

The status filter sits above the table beside the project count, shows Active projects by default, and also offers Paused and All.
Retain this filter as page state.
Clicking a row opens its diff; the row actions are favorite, Find commits, pause or resume, edit, and Push.
The star is outlined for other projects and filled for favorites; the selection persists in the catalogue.
Changing a favorite starts at the first page.
Favorites sort first across the full catalogue, followed by the selected column and direction within each group.
Each row toggles between pause and resume; a row that leaves the current filter disappears after the refresh and moves focus to the Projects heading.
Paused rows dim their name and show a pause icon, and keep their Git status, diffs, commit search, push, and editing.

The row's edit action opens a dialog for the comparison branch and viewer push confirmation.
Save writes only changed values and closes the dialog; validation appears after the first edit is committed or a save is attempted.
The dialog also opens the project's snapshot history.
Leaving the dialog any other way than Save asks before discarding unsaved changes.
An external open, such as `gtl diff`, hides the dialog without discarding it; returning to Projects restores the dialog and its draft.

## Terminal dashboard

`gtl tui` offers the same Projects rows, filter, sort, open, pause, edit, and push without import, commit search, or snapshot history; see [terminal UI](terminal-ui.md).

## Membership

Project IDs are two to four uppercase ASCII letters.
Directory sources use absolute paths, including repositories outside the home directory.
The domain types own collection limits.

Pause and resume preserve membership.
Unmanage preserves metadata, groups, and paused state; manage restores membership without resuming.
These operations do not change repository files.
Preview reports a prospective change; apply commits before responding.
Membership batches are atomic.

`project_sources` owns catalogue origins.
Diff history uses `render_sources`, which can include remote sources.
History pruning must only remove render sources.
The schema snapshot is `crates/gtl-infra/db/schema.sql`.

## Desktop discovery and import

The Projects Add dialog scans a selected directory through `DiscoverProjectRepositories`.
It uses the recursive repository traversal also used by `gtl s -r` and returns canonical absolute paths.
It skips nested linked worktrees while retaining a linked worktree chosen as the scan root and prunes `.git`, `target`, and `node_modules` subtrees.
Submodule checkouts count as repositories.
It does not read remotes.

Results start unchecked.
New repositories can be created; unmanaged ones can be restored; active and paused entries are shown but unavailable.
`ImportProjectRepositories` rechecks selected paths and returns an independent result for each row.
Failed rows remain available for correction.

## Comparisons

Default comparisons use the current branch's upstream when present.
Otherwise they compare committed changes since the common ancestor with the configured local comparison branch, initially `main`.
The setting resolves only local branches under `refs/heads/`, not tags or remote references.
Working-tree edits are a separate Local changes view.
Explicit revisions and ranges keep their requested meaning.

A linked worktree inherits its primary project's branch setting unless registered separately.
Missing branches, unborn repositories, and unrelated histories produce typed comparison failures; batch work skips those comparisons and continues.
A tab pins the commit IDs it shows; Refresh in the tab context menu resolves them again, and enabling Live there follows branch and setting changes.
Pausing or unmanaging a project preserves its snapshots.

Worktree status compares all worktrees to one pinned local tip, regardless of upstream configuration or remote refs.
An unregistered invocation uses its current branch, or HEAD when detached.
It hides clean worktrees that are only behind unless all worktrees are requested, keeps dirty or unreadable worktrees visible, and sorts worktrees with commits ahead first, alphabetically by worktree name within each group.

`UpdateViewerProject` requires the comparison setting read by the caller as a precondition.
The server sorts the managed catalogue before paging it.
See [project status](project-status.md) for status refresh and ordering.

## Commit search

Each dashboard row opens Find commits for the checked-out local branch.
Search reads commits reachable from that branch, including pushed commits, without fetching remotes or traversing unrelated branches, tags, or remote refs.
Detached HEAD requires checking out a branch; an unborn branch has no commits.

The Commits heading's search icon reveals its input, hidden by default.
It defaults to the snapshot's full pinned commit list, including entries not yet paged into the sidebar.
Selecting a commit or showing Modified files preserves that search scope.
The scope button inside the input offers This snapshot and Active branch; the helper text shows the current scope beside Message or hash.
Closing search restores the original commit list and resets the query and scope.
Messages and commit hash prefixes support case-insensitive fuzzy search; results show the best 100 matches and the total count.
The project commit finder and Commits search combine these terms with optional inclusive From and Until bounds in local time; either bound can be cleared.
Snapshot results select their patch in place; branch results open a separate commit snapshot.
Enter opens the first match, arrow keys navigate results, and Escape clears the query before closing search or a dialog.

## CLI selection

`gtl project add` validates one JSON object before connecting and calls `ProjectService.CreateProject` through the native client.
Reject unknown fields and preserve domain path, color, and group constraints.
Use `gtl project add --help` for the payload schema and output options.

`project ls`, `project push`, `project pull`, and `project diff` own active-project batches; they cover the default scope unless `--all` asks for every active project.
Without a scope, `ls`, `pull`, and `diff` cover every active project, while `push` exits with a usage error until `--all` is given.
`project pause PROJECT_ID` and `project resume PROJECT_ID` change a managed project's status and report whether it changed.
Repository commands use the current directory unless `--id PROJECT_ID` selects a managed directory source.
Explicit selection includes paused projects; an unknown or unmanaged ID fails without falling back.
CLI IDs are case-insensitive.

Batch and recursive pushes publish existing commits only; they do not stage or commit working-tree changes.
Commit-with-message belongs to a single-repository push.
Use CLI help for current syntax.

## Default scope

`gtl project scope show`, `set`, and `clear` manage a machine-local default set of project IDs through `ProjectService.GetProjectScope` and `UpdateProjectScope`.
The git module stores it in `project-scope.json` in gtl's data root, outside the database and `config.toml`, so `mimux data export` omits it and `mimux data import` keeps the receiving machine's scope.
`ProjectScopeFilter::DefaultScope` covers every active project without a scope; `DefaultScopeOnly`, which `project push` sends, refuses with `ProjectFailure::ScopeUnset` so a missing scope never widens a push.
The terminal UI's Projects screen and pending Overview apply the scope through `ListViewerProjects`; the desktop dashboard and Diff unpushed projects always cover every project.
Batch requests carry a required `ProjectScopeFilter`; the server resolves it with `get_project_scope::resolve`, and `ProjectClient::list_projects` narrows the catalogue to the result.
Selection is soft: IDs need not be managed on this machine, unknown IDs match nothing, and the scope never refuses an explicit `--id`.
An unreadable file fails scoped reads with `ProjectFailure::ScopeInvalid` until the scope is set or cleared; `--all` never reads it.
