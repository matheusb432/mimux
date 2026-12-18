# Diffs

Diffs open in mimux-gui's [git window](../gui/git.md) by default. Use `--raw` to save one as an offline HTML document.

## Unpushed and local changes

```bash
gtl diff # unpushed commits
# ^ is aliased by:
gtl d

gtl diff HEAD # staged, unstaged and untracked changes since HEAD
```

The default comparison uses the current branch's upstream. When there is no upstream, it shows
committed changes since the common ancestor with the project's comparison branch, initially
`main`. Without a local branch of that name it uses `origin`'s copy, then `origin`'s default
branch. Change that branch through the project's Edit action in the git window.

Local changes are a separate comparison. Use `HEAD` as above, or open Local changes from the
Projects dashboard.

## Commits and ranges

```bash
gtl diff --last # last commit
gtl diff --last 5 # last five commits
gtl diff 'HEAD~3..HEAD' # committed range
gtl diff 'HEAD^!' # this commit only
gtl diff HEAD~3 # changes since this base, including local edits
gtl diff --last --name 'my review' # names the tab in the git window
```

Quote revisions containing shell punctuation, such as `^!`.

## Merge comparisons

Show what merging the current branch into `main` would introduce:

```bash
gtl diff --merge main # main...HEAD
gtl diff merge --repo ./apps/api --base main # same comparison for a nested repository
```

## Nested repositories

```bash
gtl diff --recursive # repositories under the current directory
gtl diff --recursive --worktrees # includes nested linked worktrees
```

The scan skips nested linked worktrees unless `--worktrees` is given. Submodule checkouts count
as repositories. Each repository gets its own section in a raw document.

Use `gtl project diff --all` for [managed projects](projects.md) instead of a directory scan.

## Diff text

```bash
gtl diff --patch review.diff # a saved Git diff, without a repository
git diff main | gtl diff --patch - # standard input
gtl diff --patch review.diff --raw
gtl diff tui --patch review.diff
```

The text must contain `diff --git` file sections, as `git diff`, `git show` and GitHub `.diff`
URLs produce. Text before the first section and after the last change is ignored, so a review
file with a summary header works. Each file can appear once, and the text can be up to 64 MiB.

The git module keeps the text, so its tab reopens after a restart. Without a
repository, these diffs cannot load full context, update live, push, open files in an editor or
search branch commits. Review marks are shared by all diff text: a file with the same path and
changes stays reviewed in a newer copy.

## GitHub comparisons

```bash
gtl diff --remote https://github.com/owner/repo v1.0.0...v1.1.0
gtl diff --remote git@github.com:owner/repo.git 1a2b3c4...5d6e7f8 --raw
gtl diff tui --remote ssh://git@github.com/owner/repo.git v1.0.0...v1.1.0
gtl diff --remote https://github.com/owner/repo v1.0.0...main --refresh
```

`--remote` takes the HTTPS or SSH origin of a github.com repository and a `BASE...HEAD` range of
branches, tags or commits. GitHub compares HEAD with the merge base of both revisions, which
matches `BASE..HEAD` whenever BASE is an ancestor of HEAD, so two-dot ranges are rejected.

When the git module has no copy of the comparison, `gtl` sends one `gh api` request with the GitHub
CLI from your `PATH` and its credentials, so a signed-in `gh` is required. The git module caches the
diff by repository and range: repeating a comparison sends nothing to GitHub, even from another
origin URL of the same repository. Use `--refresh` to fetch the comparison again after a branch moves. The cache keeps the 64 most recently used comparisons.

The fetched diff then behaves like [diff text](#diff-text).

## Terminal pager

```bash
gtl tui # pending work across managed projects, this repository's first
gtl tui --all # every project, not only the default project scope
gtl tui HEAD # staged, unstaged and untracked changes
gtl tui --last 5
gtl tui --merge main
gtl tui HEAD --id MY # select one managed project
```

Without a target, the terminal UI opens on an overview of pending work: a section for each managed project with commits ahead or uncommitted changes, in the Projects sort.
Paused projects and projects whose Git status cannot be read are left out.
The repository containing the working directory comes first and starts highlighted, even when it has nothing pending or is not a managed project.
A revision, `--last`, `--merge`, `--patch`, `--remote`, or `--id` shows only that comparison; `gtl diff tui` accepts the same arguments.

Each section lists its project's header, an Uncommitted changes row when the working tree is dirty, and its commits, newest first, with their messages and line counts.
The files panel beside them lists the files the highlighted row changes.
`[` and `]` move to the previous or next project, wrapping around, and `a` switches between the default project scope and every project.
The overview reads projects when it opens. Press `r` to list projects and reread every section. It keeps the current highlight when the row is still available.

Enter on a file opens that file's diff alone, and Enter on a commit or `D` opens the diff of every file the highlighted row changes, in a single scrollable view.
Press `q` or Esc to return to the overview.

The terminal shows a full-screen unified diff and uses the same syntax parser as the git window.
Added and removed lines keep distinct backgrounds and markers.
`j`/`k` or the up/down arrows scroll, `{` and `}` step to the previous or next file, and `(` and `)` jump between hunks.
`[` and `]` open the previous or next project's diff in the same mode, and the overview's highlight follows.
A diff opened on one file stays on one file: scrolling, search, and selection stay within it, and `{`/`}` show its neighbours in the order the overview lists them.
Lines wrap by default; `w` toggles wrapping, and `h`/`l` or the left/right arrows scroll unwrapped lines.
`c` toggles full context.
Use `/` to search and `n`/`N` for the next/previous match.
`p` pushes the highlighted commit after confirmation by default. On a section header, it pushes the newest commit in that section. The shortcut is unavailable on Uncommitted changes.
`?` opens scrollable help listing every key of the screen you are on.

These are the default keys.
Rebind them in the `[tui_keybindings]` table of `config.toml`, with one key or a list per action, such as `move_down = ["j", "Down"]` or `quit = "x"`; `?` lists the screen's actions with their keys.
The terminal UI refuses to start when two actions that apply in the same place share a key, and names both.
Ctrl-C always quits.

The toolbars offer the main keys; click any control to activate it, or use the mouse wheel over a list or the diff.
Scrollbars support clicking and dragging.
Mouse support depends on the terminal forwarding mouse events; keyboard controls remain available.
`NO_COLOR` disables colors.

The terminal UI remembers wrapping, full context, and the files sort in the `[tui]` table of `config.toml`, separately from the git window, so a phone terminal can keep its own display.
The terminal UI uses the local server and the saved repository extension filter.
Its session is independent of desktop tabs and history.
It requires an interactive terminal; recursive scans and managed-project batches use the existing diff commands.

## Offline HTML

```bash
gtl diff --raw # prints the file URL without opening the git window
gtl diff HEAD --raw
gtl project diff --all --raw
```

The file contains its styles and diff content and needs no JavaScript, server or internet
connection to read. You can copy it elsewhere and open it directly in a browser.

Offline HTML for diff text is saved under the application data directory, which keeps the 64
most recent documents.

Offline diffs always use unified layout. Theme, language, density, line wrapping and extension
filters come from the saved settings when the document is generated. File sections and long
lines expand through the browser's own controls. Use the browser's find command to search.
