# Git window

The git window shows the projects and diffs of mimux-server's [git module](../agents/git/README.md): a dashboard of managed projects and the diff tabs `gtl diff` opens.
Each port has a separate window with application ID `io.github.mimux.Gui.Git.p<port>`, launcher entry Mimux Git, and log `gui/<port>/git.log`. The window contains no terminals.
The window connects to the module's viewer services through its server instance's [local socket](../agents/backend.md#local-socket). If the module does not respond, a banner shows the error and retries every few seconds. Try now retries immediately.
The module keeps the tabs, so they outlive the window and a restarted server.

## Opening

`mimux-gui git` raises a running git window, or starts one.
`gtl diff` asks the module to open a diff tab. The [server's launch command](../../crates/mimux-server/src/git_module.rs) starts or raises the window in a separate systemd user scope so the window survives server restarts.
With `focus_window_on_diff = false` at the top of gtl's `config.toml`, it runs `mimux-gui git --background` instead, which leaves a running window as it is and starts a new one minimized; either way the window shows the new tab.
A server started with `--hermetic` opens no window, so `gtl diff` there renders an HTML artifact.
`mimux-gui git status` and `mimux-gui git stop` report and close the port's git window.

The header switches between Projects and Diffs.
The window shows Diffs when the module opens a tab for `gtl diff` or another request, and Projects when the last tab closes.

## Projects

Projects lists managed projects with their branch and changes. Filter to Active, Paused, or All, and choose 10, 15, or 30 rows with Per page.
The Project, Branch, and Changes headings sort the list, a second click reversing the order, and favorites come first.
The dot shows whether the project has changes to review, is up to date, or has a problem. The dot and Changes tooltips give details. Changes counts commits to push or ahead of the comparison branch (↑), changed tracked files (!), and untracked files (?).
The window follows the shown page's statuses as the module reports them, and a row whose status read failed keeps its last values and offers Retry Git status.

Clicking a project opens its diff: the working tree against its upstream, or against its comparison branch without one; clicking it again shows the tab it opened.
A row's buttons favorite it, find its commits, pause or resume it, edit it, and push its branch tip.
Edit sets the comparison branch and whether pushes from this window ask to confirm for the project.
Diff unpushed projects opens a diff of each project with commits to push.

## Diffs

The tab row shows the module's tabs; clicking one shows it, its close button closes it, and a pinned tab shows a pin, which unpins it, instead.
Ctrl+Tab and Ctrl+Shift+Tab move between tabs, Ctrl+W closes the shown one, F2 renames it, Alt+P pins it, and Alt+O closes the others.
The module keeps a tab's name with its saved snapshot, and refuses to rename a tab whose snapshot it has not saved yet.

The toolbar switches between unified and side-by-side layout and between Changes only and the full file. The module keeps both settings for every tab. The toolbar can also collapse or expand all files, open Find, follow changes in Live mode, pin the tab, close the other tabs, resolve the comparison again with Refresh, or push.
In the diff, clicking a file's header folds it, and Mark reviewed at its right end, or Alt+R for the file at the top, marks it reviewed for its exact content, which the terminal pager shares.
Clicking a row selects it, Shift-click or a drag from its line numbers extends the selection by rows, and Ctrl+A selects every row.
Drag over the source to select characters on the side where the drag started. Drag beyond that side's right edge or past the visible text of a truncated line to select through the end of the line.
Ctrl+C copies selected text in full, including parts of long lines hidden by the view. It copies selected rows in order, using the newer side of side-by-side rows. Character selections copy exactly what's selected, keeping graphemes intact, such as a letter and its accent.
With `copy_with_line_context` enabled in gtl's `config.toml` (the default), copied rows for each file follow its path and line numbers, such as `src/lib.rs:12-14`. Character selections copy without that prefix.
Ctrl+F opens the find bar: it searches the shown files' rows, Enter and Shift+Enter move between matches, and the Files list keeps the files that match.

Files lists the shown files with their status, totals, and how many are reviewed; clicking one scrolls to it.
It sorts by path or by changed lines, and filters by text in the files, by added, removed, or modified files, to unreviewed files, and by extensions to hide or show only, which the module keeps for the repository.
Ctrl+B shows or hides it.

Commits lists the diff's commits, newest first, loading more on demand; clicking one shows that commit's changes and clicking it again shows the whole diff again.
Its search finds commits by message or hash in the diff or across the active branch, where a commit opens in its own tab.
Its Modified files toggle adds uncommitted changes to the diff.
Ctrl+Alt+B shows or hides it.

## Pushing

Push sends the selected commit, or the newest the diff shows, to the branch's upstream; a project's Push sends its branch tip.
The window asks to confirm with the destination, the commit count, and the commit, and Details & command shows the exact Git command; a project whose edit turned confirmation off pushes at once.
The module runs the push and the window reports the result. The module refuses a push when it cannot proceed, for example if there is nothing to push or the remote is ahead.

## Settings

The window keeps no settings of its own.
gtl's `config.toml` holds the layout and rows choice, the files order, the projects' order and page size, and push confirmation, which the window changes as you choose them; [gtl's guide](../git/installation-and-update.md#data-and-config) names the file.
