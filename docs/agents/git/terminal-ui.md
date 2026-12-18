# Terminal UI

Read this when changing `gtl tui` screens besides the diff, moving between them, or how they read projects and settings.
The diff screen follows [diff rendering](diff-template.md#terminal-pager).
Mimux's phone app opens it on a project's changes in [a session's gtl companion](../terminal/browser-controls.md#tool-companions).

## Screens

`gtl-tui` stacks Projects, the Overview, the diff, and Settings in `crates/gtl-tui/src/views.rs`, each at most once.
The Overview stays at the bottom of the stack for the whole session. `gtl_tui::Launch` opens it on one comparison or every pending project and pins the working directory's repository.
A bare `gtl tui` shows only the current repository's unpushed comparison; `gtl tui --all` lists pending projects across the catalogue.
An explicit `--id`, revision, `--last`, `--merge`, `--patch`, or `--remote` shows only that comparison, including with `--all`.
A single comparison still ends the session when its first read fails, unless settings are invalid.
The diff opens above the Overview, which `quit` returns to; bringing the Overview to the top closes the diff.
`open_projects`, `open_overview`, and `open_settings` (`P`, `D`, and `,`) move a screen to the top; `quit` closes the top screen and quits from the last one, so toolbars name it Back or Quit.
One diff is open at a time; opening a diff replaces it and carries over the progress of pushes it started.
Closing the diff stops its read and releases its page session, which holds one of the server's `SESSION_COUNT_MAX` page readers.
Projects, Settings, the Overview, and the diff derive geometry, hit targets, and toolbars in `prepare_frame` through `chrome::Page`.
`crates/gtl-tui/src/help.rs` gives each screen a `?` help that lists only its own actions, navigation first, with its typing and mouse notes.

## Overview

`crates/gtl-tui/src/overview.rs` owns the screen; `overview/pending.rs` decides which projects it lists, `overview/section.rs` sanitizes each comparison once it arrives, `overview/rows.rs` builds the commits panel's rows, and `overview/render.rs` lays out and draws them.
The Overview is a list of sections, one per comparison, read through `ReadTerminalOverview` for a repository or from the pages manifest for diff text, which has no commits.
At 100 columns and 12 rows or larger, files appear on the left and commits take 60% of the width on the right. Below that threshold, commits stack above files. Short terminals show the focused panel and reduce the other panel to a one-row heading.
A section lists its header, an Uncommitted changes row when the working tree is dirty and the comparison is not `HEAD`'s uncommitted changes, then each commit's wrapped subject, stats, and body, newest first, and a row counting unlisted commits; an empty comparison shows Nothing pending.
Wrapped rows are cached per panel width and rebuilt only when the width, rows, or theme change.
The files panel follows the highlighted row from the loaded overview: the header shows the comparison's files, the uncommitted row the working tree's, and a commit its own changes against its first parent.
`move_left` and `move_right` focus the files or commits panel; `/` filters the focused one and `s` sorts files by path or changes through the shared `files_sort` preference.
`select` (Enter) on a file opens the diff of the highlighted row's `TerminalChanges` showing only that file, and on a commits row, like `show_diff` (`D`), every file; `overview::DiffOpening` carries the request and the file, which `Pager::with_file` keeps in the open `DiffSlot`.
`toggle_commit_search` (`H`) lists ranked branch-history results instead, reading each highlighted result's files once through a single-commit `ReadTerminalOverview`.

### Pending projects

The pending Overview uses `ListViewerProjects` to list active projects in scope in the shared `projects_sort` order. It reads up to `LISTING_PAGES_MAX` pages of up to 100 projects each and keeps the last page's total if the cap leaves projects unlisted. It queries up to `STATUS_QUERIES_MAX` (4) statuses at once, matching the server's status workers. It does not subscribe to status changes.
A project gets a section when `ViewerProjectStatus::review_class()` is `Pending`, meaning commits ahead or a dirty working tree; paused projects, failed status queries, and absent or unavailable statuses are left out.
Each section reads the project's default unpushed comparison; sections keep the listing's order whatever order their reads finish in, and each shows loading, its content, or its failure.
The client starts at most `SECTION_READS_MAX` (4) section reads at once, matching the server's bound, and counts reads of sections no longer shown until they return.
The `PENDING` header shows the section and commit counts and the scope. If the page cap left projects unlisted, it also shows how many projects it listed out of the total in scope. When there are no sections, the commits panel says Nothing pending, gives the number of projects listed and the total if the list hit the cap, and shows the Projects key.
The pinned repository comes first, even if it is unmanaged or has no pending changes. It is either the launch directory's repository or the project selected with Enter in Projects. Its section uses the catalogue title if there is one and the directory name otherwise.
Listed projects wait for the pin's first read, which reports its repository root, so a managed pin is never listed twice; a launch directory outside any repository drops the pin when that read reports `RepositoryFailure::NotARepository`.
Enter in Projects pins its project and highlights its header, reading it only when it has no section yet; the previous pin returns to its listed place or leaves, and an explicit comparison gives way to the pending Overview in Projects' scope.
`toggle_project_scope` (`a`) switches between the default project scope and every project and lists again; `gtl tui --all` starts with every project.
The Overview never watches, re-sorts, or drops sections on its own: only a listing, a scope change, or a new pin rearranges them, keeping each surviving section's content.
`previous_project` and `next_project` (`[` and `]`) highlight the previous or next section's header, wrapping at both ends; an explicit comparison reports Only one comparison.
`refresh` (`r`) lists projects again and rereads every section, keeping the highlight on the same project's row, else on its header, else at its position, since `RowKey` names the section's source.
`push` (`p`) pushes the highlighted commit, or the section's newest from its header, through `CreateViewerPush::Terminal`.

### Pushes

`crates/gtl-tui/src/runtime/pushes.rs` runs any number of pushes at once, up to `PUSHES_MAX` (32), each from its plan through its result, and reports each to the screen that started it.
A screen's progress counts its running pushes with the oldest one's elapsed time; status messages name the project.
Each screen shows one push confirmation at a time. If another push needs confirmation, its dialog waits for the current one to close. A push that needs confirmation starts only after the user confirms it.
Refresh, the scope toggle, pinning, and opening another diff never wait for a push.
After a successful push, every loaded section for the repository marks its commit and older commits as pushed and rereads the comparison. This applies whichever screen started the push.
The update covers sections reading the pushed project's directory and sections reporting the same `TerminalCheckout::repository`. Matching both handles alternate catalogue paths and treats each linked worktree's resolved root separately. A section with no content yet just reads again.
An unpushed section that lists every commit then keeps reading `section::KeptComparison`, from its oldest listed commit's parent through `HEAD`, so the pushed commits stay listed with `✓ pushed` until the listing drops the project; the header and summary count only commits not yet pushed.
The kept comparison gives way to the unpushed one when its read fails or finds another branch checked out.
If the repository changes during a read, the section keeps its displayed content and comparison and retries up to `SECTION_READ_RACES_MAX` times in a row.

## Projects

Projects reads pages of up to 100 projects through `ListViewerProjects` and loads the adjacent page when the selection moves past either end.
The status filter is session state; the sort is the shared `projects_sort` setting.
The scope filter starts at the machine's default project scope, or every project with `gtl tui --all`; `toggle_project_scope` (`a`) switches it, and the header marks pages the scope narrowed.
A background task subscribes to the visible page's IDs through `WatchViewer`. It queries up to `STATUS_QUERIES_MAX` statuses at once, reports each as it arrives, and forwards later changes. Leaving Projects stops the task.
If the subscription ends, for example when the server restarts, Projects marks its statuses stale. [The runtime](../../../crates/gtl-tui/src/runtime/status_retry.rs) resubscribes after a delay or immediately on refresh.
Row text and push availability mirror the frozen viewer's desktop dashboard.
Push sends `CreateViewerPush::TerminalProject`, so `[tui_push].confirm` decides whether the dialog opens.
The editor saves a changed comparison branch through `UpdateViewerProject`, then a changed viewer push exemption through `EditSettings` with the loaded revision; leaving it with unsaved changes needs a second Esc.

## Settings

Settings lists every desktop Settings field and a Terminal section, saving each change alone through `EditSettings` with the loaded revision; a stale revision reloads the values.
Keybindings are read-only rows.
`open_config_file` (`e`) runs `$VISUAL`, `$EDITOR`, or else `vi` (`notepad` on Windows) in the normal screen, then reloads settings.
Invalid settings start with the default theme and keys and open Settings over the first screen with the path and diagnostic from `GetSettingsRecovery`.
`reset_settings` (`X`) asks before `ResetSettings` backs up and replaces the file.
Applied settings restyle every screen and move the Overview and diff to changed terminal preferences unless a layout save is pending.

## Verification

Unit tests beside `app`, `overview`, `projects`, `settings`, `help`, and `runtime::pushes`, in `overview/tests/pending.rs` for listing, pinning, progressive reads, project steps, refresh, and landed pushes, and in `tests/one_file.rs` for the diff, cover navigation, commands, paging, one-file clamping and stepping, waiting reviews, and rendering at desktop and phone widths.
The `gtl-cli` `diff_tui` PTY journey covers opening every file's diff and one file's from the Overview, stepping files and projects, history search, pushing from it while pushed commits stay listed, listing pending projects outside a repository, pinning a project from Projects, pushing two projects from Projects at once, one registered through a symlink, with both marked in the Overview, a settings edit, and recovery.
