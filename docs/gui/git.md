# Git window

The git window shows the projects and diffs of mimux-server's [git module](../agents/git/README.md): a dashboard of managed projects and the diff tabs `gtl diff` opens.
It is a window of its own per port, with application id `io.github.mimux.Gui.Git.p<port>`, the launcher entry Mimux Git, and the log `gui/<port>/git.log`, and holds no terminals.
It reaches the module's viewer services on the [local socket](../agents/backend.md#local-socket) of its server's instance, as the other windows reach theirs; while the module does not answer, a banner says why and retries every few seconds, and Try now retries at once.
The module keeps the tabs, so they outlive the window and a restarted server.

## Opening

`mimux-gui git` raises a running git window, or starts one.
`gtl diff` asks the module for a diff tab, which starts or raises the window through [the command mimux-server gives the module](../../crates/mimux-server/src/git_module.rs), in a systemd user scope of its own so it outlives a server restart.
With `focus_window_on_diff = false` at the top of gtl's `config.toml`, it runs `mimux-gui git --background` instead, which leaves a running window as it is and starts a new one minimized; either way the window shows the new tab.
A server started with `--hermetic` opens no window, so `gtl diff` there renders an HTML artifact.
`mimux-gui git status` and `mimux-gui git stop` report and close the port's git window.

The header switches between Projects and Diffs.
The window shows Diffs when the module opens a tab for `gtl diff` or another request, and Projects when the last tab closes.

## Projects

Projects lists the module's managed projects with their branch and changes, Active, Paused, or All by the filter, a page at a time; Per page sets 10, 15, or 30 rows.
The Project, Branch, and Changes headings sort the list, a second click reversing the order, and favorites come first.
The dot before a project says whether it has changes to review, is up to date, or has a problem, which its tooltip and the Changes tooltip name; Changes counts commits to push or ahead of the comparison branch (↑), changed tracked files (!), and untracked files (?).
The window follows the shown page's statuses as the module reports them, and a row whose status read failed keeps its last values and offers Retry Git status.

Clicking a project opens its diff: the working tree against its upstream, or against its comparison branch without one; clicking it again shows the tab it opened.
A row's buttons favorite it, find its commits, pause or resume it, edit it, and push its branch tip.
Edit sets the comparison branch and whether pushes from this window ask to confirm for the project.
Diff unpushed projects opens a diff of each project with commits to push.

## Diffs

The tab row shows the module's tabs; clicking one shows it, its close button closes it, and a pinned tab shows a pin, which unpins it, instead.
Ctrl+Tab and Ctrl+Shift+Tab move between tabs, Ctrl+W closes the shown one, F2 renames it, Alt+P pins it, and Alt+O closes the others.
The module keeps a tab's name with its saved snapshot, and refuses to rename a tab whose snapshot it has not saved yet.

The toolbar picks the unified or side-by-side layout and Changes only or the full file, which the module keeps for every tab, collapses or expands every file, opens the find bar, makes the tab Live, which follows changes while you work, pins it, closes the other tabs, refreshes it, which resolves its comparison again, and pushes.
In the diff, clicking a file's header folds it, and Mark reviewed at its right end, or Alt+R for the file at the top, marks it reviewed for its exact content, which the terminal pager shares.
Clicking a row selects it, Shift-click or a drag from its line numbers extends the selection by rows, and Ctrl+A selects every row.
A drag over the source selects characters instead, from the one under the press to the one under the release, on the side of a side-by-side row where it started; past that side's right edge, or past the characters a long line shows, it reaches the line's end.
Ctrl+C copies the selected source in full, even past where the diff cuts a long line short: selected rows in row order, with the newer side of each side-by-side row, or exactly the selected characters, cut at whole graphemes, the characters a reader sees, such as a letter with its accent.
With `copy_with_line_context` in gtl's `config.toml` on, as it is by default, each file's copied rows follow its path and line numbers, such as `src/lib.rs:12-14`; selected characters copy alone.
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
The module runs the push and refuses one it cannot run, such as with nothing to push or a remote ahead, and the window says how it ended.

## Settings

The window keeps no settings of its own.
gtl's `config.toml` holds the layout and rows choice, the files order, the projects' order and page size, and push confirmation, which the window changes as you choose them; [gtl's guide](../git/installation-and-update.md#data-and-config) names the file.
