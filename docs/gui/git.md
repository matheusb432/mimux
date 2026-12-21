# Git window

The git window shows diffs of your projects, lets you review them file by file, and pushes. Run `mimux-gui git` to open it on your projects, or [`gtl diff`](../git/diffs.md) in a repository to open a diff.

Diffs open as tabs that the Mimux server keeps, so they survive closing the window or restarting the server. If the server does not answer, a banner shows the error and the window keeps retrying.
To have `gtl diff` add its tab without raising the window, set `focus_window_on_diff = false` at the top of [gtl's `config.toml`](../git/installation-and-update.md#data-and-config). `mimux-gui git stop` closes the window.

## Projects

The Projects page lists the projects [registered with `gtl project add`](../git/projects.md), with their branch and changes, favorites first. In **Changes**, `↑` counts commits to push, `!` changed files, and `?` untracked files.
Click a heading to sort, and again to reverse the order. You can filter to active, paused, or all projects.

Click a project to open its diff: your files against the branch's upstream, or against the comparison branch when there is no upstream.
The buttons on a row mark it as a favorite, search its commits, pause or resume it, edit it, and push. **Edit** sets the comparison branch and whether pushes from this window ask first.
**Diff unpushed projects** opens a diff for each project with commits to push.

## Diffs

| Key | Does |
| -- | -- |
| Ctrl+Tab, Ctrl+Shift+Tab | Next tab, previous tab |
| Ctrl+W | Closes the tab |
| F2 | Renames the tab |
| Alt+P | Pins the tab, so it stays open |
| Alt+O | Closes the other tabs |
| Ctrl+F | Finds text in the diff. Enter and Shift+Enter move between matches |
| Alt+R | Marks the file at the top as reviewed |
| Ctrl+B, Ctrl+Alt+B | Shows or hides the Files list, the Commits list |
| Ctrl+A, Ctrl+C | Selects every row, copies the selection |
| Ctrl+Enter | Pushes |

The toolbar switches between unified and side-by-side layout, and between changes only and full files. **Live** updates the diff while you work, and **Refresh** compares again.

**Reviewing.** Click a file's header to fold it, and **Mark reviewed** when you are done with it. The mark holds for that exact content, so a file that changes needs another look. gtl's terminal pager shares the marks.

**Copying.** Click a row to select it, and Shift+click or drag along the line numbers to select more. Drag over the code to select characters. Copied rows start with their file and line numbers, such as `src/lib.rs:12-14`, which is handy for pasting to an agent. Set `copy_with_line_context = false` in gtl's `config.toml` to leave that out. Characters copy exactly as selected.

**Files** lists the changed files. Click one to scroll to it. You can sort by path or size of change, and filter by text, kind of change, review state, or extension.

**Commits** lists the diff's commits. Click one to see only its changes, and click again to return to the whole diff. **Modified files** adds uncommitted changes. The search covers this diff or the whole branch, by message or hash, and a project's commit search can also limit the dates.

## Pushing

**Push** sends the selected commit, or the newest one shown, to the branch's upstream. On the Projects page it pushes the branch's latest commit.
The window asks first, showing the destination and the number of commits. **Details & command** shows the exact Git command. A project whose edit page turns confirmation off pushes at once.
If a push cannot go ahead, for example because the remote has newer commits, the window says why.
