# Managed projects

Core's `project` table is the one project list; the git module keeps `git_project_settings`, one row per project ID, and reads titles, directories, remotes, colors, groups and pause through [the project catalogue port](../../../crates/gtl-application/src/ports/project_catalogue.rs), which [the host](../../../crates/mimux-server/src/git_module/catalogue.rs) implements over core's operations.
gtl lists catalogue projects that have a git settings row. If the catalogue project is missing, gtl keeps its settings row until the project appears.
Deleting a core project removes its settings row and status in the same write. Recent renders keep the project name. See [Backend](../backend.md#application-database-stores).
SQL that orders or pages projects joins the settings to the catalogue's projects through the `catalogue` table expression [`with_catalogue`](../../../crates/gtl-application/src/projects/catalogue.rs) binds; no foreign key crosses to core.
CLI batch operations and Diff unpushed projects use active git projects.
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
Closing the dialog with unsaved changes prompts for confirmation unless you clicked Save.
An external open, such as `gtl diff`, hides the dialog without discarding it; returning to Projects restores the dialog and its draft.

## Terminal dashboard

`gtl tui` offers the same Projects rows, filter, sort, open, pause, edit, and push without import, commit search, or snapshot history; see [terminal UI](terminal-ui.md).

## Membership

Project IDs are two to four uppercase ASCII letters.
Directory sources use absolute paths, including repositories outside the home directory.
The domain types own collection limits.

`CreateProject` registers a new core project or adopts an existing one with the same ID and title, then stores its git settings. A conflicting ID, title, or directory prevents registration.
Pause and resume change core's project through the port, so every module and the GUI follow; core's other non-active states read as paused here.
`ManageProjects` and `UnmanageProjects` answer `UNIMPLEMENTED` naming `mimux project manage` and `mimux project unmanage`, since core owns membership.
These operations do not change repository files.
Preview reports a prospective change; apply commits before responding.

[Box sync overrides](project-status.md#box-sync) live in `git_project_box_sync` and stay local to this machine.
Each `git_project_settings` row is a `git.project_settings` record that [the module's record kinds](../../../crates/gtl-infra/src/record_kinds.rs) replicate between boxes; capture triggers in the git catalog stamp local writes, and mimux-server registers the kinds with the replica layer beside core's and the tasks module's.
`git_legacy_projects` holds what core needs to register the projects this module held before core's list replaced its catalogue; mimux-server's startup registration reads and empties it.
Diff history uses `render_sources`, which can include remote sources, and records the project whose directory a render read without a foreign key.
History pruning must only remove render sources.
The schema snapshot is `crates/gtl-infra/schema.sql`.

## Project settings

A project's comparison branch, favorite, push-all exclusion and tag patterns live in its settings row.
`gtl project settings` reads and changes the exclusion and tag patterns through `ProjectService.GetProjectSettings` and `UpdateProjectSettings`.
Push and tag operations read the exclusion by project title and the tag patterns by checkout directory name through [`ProjectSettingsReader`](../../../crates/gtl-application/src/projects/project_settings.rs), which applies them to the user's settings.
gtl ignores the `[[projects]]` entries of `config.toml`: the module's first start after the move imported each entry naming a git project's checkout directory or title and recorded the import in `git_project_settings_config_imports`.

## Desktop discovery and import

The Projects Add dialog scans a selected directory through `DiscoverProjectRepositories`.
It uses the recursive repository traversal also used by `gtl s -r` and returns canonical absolute paths.
It skips nested linked worktrees while retaining a linked worktree chosen as the scan root and prunes `.git`, `target`, and `node_modules` subtrees.
Submodule checkouts count as repositories.
It does not read remotes.

Results start unchecked.
New repositories can be created; core's projects without git settings show as unmanaged and can be restored, which keeps their settings; active and paused entries are shown but unavailable.
`ImportProjectRepositories` rechecks selected paths and returns an independent result for each row.
Failed rows remain available for correction.

## Comparisons

Default comparisons use the current branch's upstream when present.
Otherwise they compare committed changes since the common ancestor with the configured comparison branch, initially `main`.
The setting takes a branch name. Tags are ignored. The resolver first looks for the branch locally, then checks the last fetched copy on `origin`. If neither exists, it uses `refs/remotes/origin/HEAD`. Git records the default branch there when you clone or run `git remote set-head`. Results show the resolved branch name, such as `origin/main`.
Working-tree edits are a separate Local changes view.
Explicit revisions and ranges keep their requested meaning.

A linked worktree inherits its primary project's branch setting unless registered separately.
Missing branches, unborn repositories, and unrelated histories produce typed comparison failures; batch work skips those comparisons and continues.
A tab pins the commit IDs it shows; Refresh in the tab context menu resolves them again, and enabling Live there follows branch and setting changes.
Pausing or unmanaging a project preserves its snapshots.

Worktree status compares the primary checkout with its project's setting and the linked worktrees with the primary checkout's branch; [Project status](project-status.md) owns what `gtl s -w` counts.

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
Explicit selection includes paused projects; an unknown ID, or one without git settings, fails without falling back.
CLI IDs are case-insensitive.

Batch and recursive pushes publish existing commits only; they do not stage or commit working-tree changes.
Commit-with-message belongs to a single-repository push.
Use CLI help for current syntax.

## Default scope

The default scope is the active mimux profile's shown projects, which the port reads through core's `get_active_profile`; without an active profile there is none.
`gtl project scope show` and `ProjectService.GetProjectScope` report it; `gtl project scope set` and `clear` and `UpdateProjectScope` fail with `ProjectFailure::ScopeFollowsProfile`, which names `mimux profile activate` and `mimux profile projects`.
`ProjectScopeFilter::DefaultScope` covers every active project without an active profile; `DefaultScopeOnly`, which `project push` sends, refuses with `ProjectFailure::ScopeUnset` so a missing scope never widens a push.
The terminal UI's Projects screen and pending Overview apply the scope through `ListViewerProjects`; the desktop dashboard and Diff unpushed projects always cover every project.
Batch requests carry a required `ProjectScopeFilter`; the server resolves it with `get_project_scope::resolve`, and `ProjectClient::list_projects` narrows the catalogue to the result.
The scope can include IDs without git settings. Unknown IDs match nothing, and a profile without projects produces an empty scope. An explicit `--id` bypasses the scope.
