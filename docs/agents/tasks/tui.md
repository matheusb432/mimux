# Terminal UI

`pwf tui [PROJECT|TASK]` starts the Ratatui task and note frontend; `pwf session` without task IDs starts the [session dispatcher](#session-dispatcher).
Mimux's phone app opens it on a project in [a session's pwf companion](../terminal/browser-controls.md#tool-companions).
A task ID, such as `PWF-0001` or `pwf1`, browses its project with the task's status filter and edits that task inline once the records load; a task the server cannot find is reported and the project loads without editing.
Every other start opens in browsing mode with an empty search; `/` opens the search prompt.
An explicit project wins; otherwise startup selects the active project whose registered task or session/source directory contains the working directory.
The deepest containing directory wins, including through symlinks and home shorthand.
Outside registered directories it browses the [default scope](cli.md#default-project-scope), the active mimux profile's projects, or all active projects without one.
The in-app project picker can switch to all projects, bypassing the default scope; refresh retains that choice.
Browsing is borderless so the top of the record list and the selected record get the space.
One header row shows the scope, status, a non-default kind filter, and the search on the left, and pending work, the edited record, or record counts and the change feed on the right.
From 100 columns the list takes 42% of the width, at most 64 columns, left of the preview; a rule separates them, and its `▶` points from the selected row to its preview.
From 72 to 99 columns the list, a third of the height and at least five rows, stacks above the preview.
Narrower terminals use the [compact layout](#compact-layout).
Orange marks focus only: the selected row, the search prompt, and the editor.
Panes retain the terminal background; dialogs and forms keep muted rounded borders.
Running tasks use the configured running color for their identifiers and gutter markers, and the preview names the agent; see [`settings.md`](settings.md) for the palette and companion configuration.
Keep modal panels inside the main area so feedback and keyboard hints remain visible.
One borderless footer row shows the latest message on the left and key hints on the right; a click or tap on a hint sends its key.
Messages take the room of optional hints, but never the last, essential hint; an error may keep half the row, reducing that hint to its key.
A successful load leaves no message, since the header counts confirm it.
Long messages show an ellipsis; click the row, or press `!` while browsing, for the complete scrollable message.
Escape, Enter, or a click closes the details without changing the underlying draft, dialog, or editor.

## Compact layout

Below 72 columns, such as in the phone app, the main area shows one pane at a time: the record list, or the selected record's preview, which is called its details there.
Each start shows the list; `l` switches panes without changing the remembered list choice, which governs only wider terminals.
A tap on a row, or on a folded group's representative, or `→` on a row that cannot expand opens its details; `←`, Esc, or a tap on `‹ list` in the header returns to the list, and `/` returns to it and starts a search.
In the details, `↑`/`↓` step through records, and PageUp/PageDown, the wheel, and the phone app's scroll roller scroll the body.
`Enter` edits inline from either pane, and leaving the editor returns to that pane.
The details header shows `‹ list` and the record's identifier on the left, and its position among the listed rows and the change feed on the right.
Rows wrap titles beside their identifiers in at most three rows aligned under the title's first column, ending in `…` when cut; a blocker's `+N` ends its last row, and content-search snippets keep one row.
A folded group is one item: its `⏵ name count` row, then its representative's rows.
The selection covers every row of an item, and scrolling keeps it whole near the middle of the list.
A tap on a fold chevron or a group's row expands or collapses it.
Without a message, footer hints sit on the left with short labels, `Enter` reading as `⏎`.
Help, pickers, confirmations, and forms take the whole width; the actions menu keeps its size.

## Session dispatcher

`pwf session` without task IDs opens a second screen, built for picking one session's tasks; [the CLI](cli.md#session-dispatcher) decides when it opens and dispatches what it hands back.
It lists the active tasks of the working directory's project, found as at startup above, or else of the default scope, as one flat page in the server's order, running tasks first; [the listing](../../../crates/pwf-tui/src/backend/load_records.rs) caps the page, and the header counts the tasks beyond it.
Rows show a mark bar, the running dot, the identifier, the title, and priority and effort columns, which lists narrower than `TIERS_LIST_WIDTH_MIN` leave out; blocked tasks render faint and italic, as in the browser.
From 72 columns the highlighted task's preview, its heading and body as the browser shows them, sits beside the list; narrower terminals show the list alone.

Typing edits the search in the header, which narrows the list to tasks whose title holds every word or whose compact ID contains the text, so `nova266`, `NOVA-0266`, and `nova-266` all find NOVA-0266; an exact task ID lists first, and each change highlights the first row.
Keys follow the GUI's [task picker](../../gui/task-picker.md):

- Up and Down move the highlight, and Page Up and Page Down move it to the first and last row; a click or tap on a row highlights it, and the wheel moves it.
- Tab marks the highlighted task, or unmarks it, then moves down; marks keep the order they were made in, which the prompt keeps, and stay within one project and `SESSION_TASKS_MAX`, the footer saying why a mark is refused.
- Alt+A cycles the agent through the settings' default, then each agent alone and through each of its accounts, and Alt+E the effort through the default and each effort; Shift with either, or a right click on its chip, goes back.
- Alt+1 through Alt+9 turn the snippets on and off in the order the chips show them, and a click on a chip does what its key does.
- Alt+M and Alt+P turn the model or prompt chip into a field that takes the keys, where Up and Down walk earlier values and Enter or Esc returns to the search; a blank model, or `default`, leaves the model to the settings.
- Alt+R returns the snippets, agent, effort, and model to the settings' defaults.
- Enter hands back the marked tasks, or else the highlighted one, with the choices, and Esc or Ctrl-c leaves without dispatching; a click on a footer hint sends its key.

A shaded band under the header shows the command line Enter runs, `pwf session` with the selection and the choices, and at its right a dot for each task a session can take, filled for each mark, so the command names marked tasks the search hides.
Under the command, the band lists the selection in its order, each task's ID beside its title cut to the width, on at most one row per `TASK_ROWS_HEIGHT_DIVISOR` terminal rows, the last of which counts the tasks left out.
Under the tasks, chips show the choices `pwf session`'s flags set, wrapping onto at most `CHOICE_ROWS_MAX` rows: the agent or agent:account, the model, the effort, each snippet with `w` first, and the pushed prompt.
A choice left to the session settings shows the value [the shared session options](../../../crates/pwf-models/src/session/options.rs) resolve it to, faint and marked `(default)` on a grey chip; a changed one shows bright on a warm chip, and a snippet that is on fills orange.
The choices start as the flags give them; each choice the flags leave out starts as the last session the dispatcher started left it, whatever its project, while the settings still offer it, and the prompt starts empty.
Starting a session, but not a dry run, records its agent, model, effort, and snippets, and puts its model and prompt first among the earlier values the fields walk, in [`<state>/pwf/session-dispatcher.toml`](../../../crates/pwf-client/src/session_dispatcher_state.rs); the model field then walks the models the settings name.
A file that cannot be read shows in the footer, and the choices start from the defaults.
Under the choices, the band shows the selection's blocker and claim warnings from `PlanSession`, planned with the choices once the selection and choices rest for `PLAN_DELAY`; a plan of an earlier selection or earlier choices is dropped, and warnings that do not fit end with how many more there are.
Marked rows keep a warm tint and an orange bar at their start, so they stay apart from the highlight.
[Its state](../../../crates/pwf-tui/src/session_dispatcher/picker.rs) and [its choices](../../../crates/pwf-tui/src/session_dispatcher/choices.rs) own these decisions, [its view](../../../crates/pwf-tui/src/view/session_dispatcher.rs) the screen, and [its runtime](../../../crates/pwf-tui/src/session_dispatcher.rs) the reads, the remembered choices, and the terminal, which it restores before handing the selection back.

## Ownership

`pwf-tui` owns UI decisions and the terminal process.
It depends on `pwf-client` and `pwf-models`; [architecture.md](architecture.md) defines the frontend boundary.
Keep browsing, draft construction, keyboard transitions, client effects, rendering, and inline-editor/clipboard integration cohesive and private.
Protobuf values stop at the backend; keyboard state and views use frontend or validated model values.
Do not add generic UI services, event buses, widget registries, or traits for tests.

## Runtime

The runtime executes one bounded worker at a time and receives results and confirmation questions through a bounded channel.
A separate feed task follows `WatchTaskChanges` on its own connection, reconnects every two seconds from the last delivered change, and reports only transitions and changes, so heartbeats never redraw an idle view.
Startup subscribes before the first load, waiting at most 300 ms for the feed.
Going live and later changes reload records; a reload requested during a read, write, form, dialog, or confirmation waits until the frontend is idle.
The header shows `live`, `connecting to changes`, or `STALE: change feed lost (…); reconnecting`, shortened to `STALE  r retries` when narrow, while the loaded records may be outdated.
RPCs and blocking file preparation run outside terminal event handling.
Cancelled reads cannot replace current state with a late result.
Submitted writes remain tracked until their result arrives; another write and quit are unavailable while one is pending.
Render with synchronized terminal updates and restore the cursor, raw mode, bracketed paste, and the alternate screen on return and error.
Redraw only after input, resize, or worker results, with input bursts limited to 60 frames per second.
Draw the first loaded records immediately, without waiting for the next input frame deadline.
Animate pending work every 120 ms; an idle frontend waits without drawing.
Retain one saved body per record, cache snippet positions only for the current query, and keep one laid-out preview body until its record, body, or width changes.
Load task bodies with the preview projection, which omits duplicate file source and blocker-status enrichment.

## Inline editor

Inline editing uses one resident `nvim --embed` with the user's configuration, started after the first frame and attached as an `ext_linegrid` RGB UI.
Every frame measures the editor pane, and the hidden instance follows its size, so opening a record needs no startup or resize.
A record opens only after the UI attaches, through `nvim_exec_lua`, which edits the file and maps normal-mode `Ctrl-q` in that buffer.
The TUI sends only MessagePack-RPC notifications, answers Neovim requests with an error, and reports `nvim_error_event` in the footer message.
A reader task applies redraw batches to a shared grid and signals a frame on `flush`; while editing, flushes replace input as the redraw trigger and draw at most every 4 ms, and the hidden instance's redraws and exits draw nothing.
The writer task drains at most 256 queued inputs, and a full queue drops input with an error.
An instance that exits after drawing a frame is replaced in the background; one that never drew waits for the next `Enter`, so a failing configuration cannot restart in a loop.
A failed background start stays silent, and `Enter` reports a failed start.
Quitting the TUI sends `qall!` and kills nvim if it has not exited within a second.
Messages are limited to 16 MiB, the grid to 2^20 cells, highlights to 2^16 IDs, and the exit wait to five seconds before the child is killed.
The default Neovim background stays transparent; other highlight colors and the mode's cursor shape are mirrored.
While nvim runs, the terminal reports disambiguated keys so chords such as `Ctrl-m` and `Ctrl-Backspace` stay distinct; leaving or restoring the terminal pops that mode and resets the cursor shape.

## Interaction

The in-app `?` screen owns the keyboard guide; its navigation keys scroll the guide.
Keys named below are defaults.
`pwf/keys.toml` rebinds browsing commands and navigation, as [`settings.md`](settings.md#terminal-ui-keys) describes.
One action table in `keymap.rs` dispatches those keys and generates the guide's browsing rows and the footer hints, so labels follow the configuration.
Navigation defaults put up/left/down/right on the arrows and on `f`/`r`/`s`/`t`, with `k`/`j` also moving up and down.
Navigation keys move through records, dialogs, and menus, scroll the guide, messages, and inspections, and choose in tier pickers (left or up selects the previous tier) and confirmations.
While browsing, right expands a folded row and left collapses it or selects the row it is nested in.
Text fields, forms, search input, the blocker selector, and the inline editor keep fixed keys, and Esc and Ctrl-c always keep their meaning.
Startup reads the file before the first frame; an invalid file keeps every default and shows why.
The main paths are `/` to search, `F` or search-mode `Ctrl-g` to switch IDs/contents, `p` to choose a project, `S` to cycle status, and `Tab` to cycle tasks/notes.
ID search matches only identifiers, ignoring case, and ranks exact normalized task IDs before other fuzzy matches; `foo1`, `foo-1`, and `foo0001` prioritize `FOO-0001`.
Task-shaped queries exclude notes; note identifiers remain searchable through the record-kind filters.
Titles and bodies do not match in ID mode; content mode retains smart-case saved-body search.
Status filters keep notes visible.
Load at most 50 top-level rows for the selected project scope and status, with running tasks first, other active tasks next, and remaining statuses last, using the configured order within each group.
Records load as a `TREE` listing, so a row's members come with it; [`group.md`](group.md) owns folding.
Changing status reloads that bounded set; searches operate only on loaded records.
The header counts records that pass the filters and search, folded or not, and shows how many matching rows are hidden beyond the cap.
Record rows show a one-column gutter, `+` for marked references or `●` for running tasks, then a two-column fold column holding `⏵`/`⏷` or blank, so identifiers align, then the colored identifier in a minimum nine-character column, one space, and the title, without status tags.
Group rows and blockers with folded tasks start collapsed: `⏵ release_prep 3  FOO-0012 title` shows a group with its listed member count and representative, and `⏵ FOO-0003  title +2` a blocker with its folded dependents.
Expanded rows start with `⏷`, an expanded group shows only `⏷ name count`, and members indent two columns per level, nested groups showing their own name.
Each group takes a stable color from `pwf_models::settings::task_group_color`: its chevron and bold name use it, and every row inside the expanded group carries a `▎` stripe in it, one per enclosing group; blocker levels indent with spaces.
Accent chevrons mark blocker rows.
A group row previews, marks, and acts on its representative.
Blocked tasks render faint and italic, identifier included.
Expanded rows stay expanded across reloads until the TUI quits.
A search lists matching records with every row they are nested in expanded, ignoring collapsed rows, and selects the exact task or else the first match.
Clearing the search with Esc keeps the selected record listed by expanding the rows it is nested in.
`R` or F5 refreshes saved content and reconnects; changes from other clients and editors refresh automatically while the feed is live.
Task rows follow `default_sort_order` in `pwf/config.toml`, using the same ordering and tie-breakers as CLI task lists.
The default is `id:desc`; `priority:desc` puts highest-priority tasks first.
Refresh rereads the setting and preserves the selected task when it remains visible.
Notes follow tasks in descending note-ID order; exact task-ID searches still prioritize their exact match.

## Editing

`Enter` edits the selected task or note inline in nvim, replacing the preview; `o` opens task actions; `T` and `n` create drafts.
`l` hides or shows the record list so that the preview or editor fills the main area; `/` shows the list again.
The [compact layout](#compact-layout) shows one pane at a time instead.
Each box remembers that choice in `tui.toml` below the platform state directory (`$XDG_STATE_HOME/pwf/tui.toml` on Linux), whose path and format `pwf-client` owns, as it does `client.toml`.
Startup restores the remembered list choice before the first frame.
A background task writes changes, coalescing quick toggles, and quitting waits up to one second for the latest write.
An unreadable file shows the list with an error and is replaced by the next change.
nvim receives every key, paste, and click inside the editor, including `Ctrl-c`.
`Esc` keeps Neovim's usual mode transitions, including repeated presses in normal mode.
`Ctrl-q` in normal mode runs `update`, reports the edit done, wipes the buffers, and stops language servers, killing any still running after a second; a failed write keeps the editor open with nvim's error.
`:q!`, `:wq`, and other quits exit the instance, which then restarts in the background.
After either, the TUI returns to browsing and reloads records; a nonzero exit is reported as an error.
The mouse wheel moves through records over the task list and scrolls Markdown over the preview.
Left-click selects a record; right-click selects a task and opens its action menu beside the pointer.
The menu stays inside the main area, supports clicking, hover, arrows, and wheel navigation, and closes with Escape or a click outside.
Mouse actions respect pending work, drafts, and confirmations; destructive menu actions use the existing server confirmation flow.
`P` and `E` open compact priority and effort pickers for the selected task.
Click the priority or effort fact in the preview heading to open the same picker, then click a value to save.
In either picker, `0` clears the value and `1`–`4` save low, medium, high, or highest; arrows select and `Enter` saves.
Clearing priority restores the configured default in the preview; the picker labels this choice explicitly.
These edits retain the task revision and failed-write inspection flow, and save only the selected field.
The preview heading shows the identifier and title in at most two rows, then the facts (priority, effort, running agent, tags, timestamps in the configured `datetime_format`, commits, and blockers), any diagnostic, and the path with the home directory shortened to `~`.
It stays above the scrolling body and takes at most half the preview's height.
The body reflows Markdown to the pane width: soft line breaks join paragraphs and list items, which keep hanging indents, while fenced code, tables, quotes, headings, and rules keep their own rows.
Scrolling moves by rows; a content search scrolls to the block holding the first match.
Task creation loads the effective project template through `GetTaskBodySections` and imports the edited Markdown through `CreateTaskFromFile`.
Note creation sends a title and optional body through `AddNote`.
Metadata forms apply only changed fields, with explicit clear operations and their captured task revision.
The blocker selector searches tasks across projects and excludes the edited task.
The server owns existence and cycle checks.
The metadata form also edits the task's group path and its fold choice.
Opening it reads the task's group and choice with `GetTaskRecord` and the project's groups with `ListTaskGroups`; Enter in the group field opens a selector that filters those paths and offers the typed path as a new one, which the server creates.
An empty group field ungroups the task.
The fold field cycles `followup` and `independent`; an unclassified task also shows `unclassified`, which sends nothing because a choice cannot be cleared.
The saved message names the groups the update created.

`Ctrl-s` saves a form; `Tab` changes fields.
Inline nvim owns editing; `VISUAL`, `EDITOR`, and lowercase browsing `e` have no action.
Inline nvim saves existing files; metadata, creation, and lifecycle mutations use the server.

## Grouping review

`G` reviews grouping proposals for the browsed project, or asks for a project first.
Because the model spends tokens and can take minutes, a confirmation defaulting to No precedes the request.
It runs `ProposeTaskGrouping` as a cancellable read with up to 160 seconds for the worker, so the client's 150-second deadline reports first, and shows a spinner with the elapsed time; Esc cancels the read, which stops the model.
The review lists group proposals, then fold choices, each with its reason and the tasks it names; every proposal starts accepted.
Space accepts or rejects the selected one, and Ctrl-s asks for confirmation, defaulting to No, before sending the accepted ones in one `ApplyTaskGrouping`, then reloads; declining keeps the review.
A failed proposal or apply keeps the dialog with the server's message; stale proposals apply nothing, and `G` proposes again.
An empty answer closes the dialog with a message.

## Write outcomes

Quick completion captures a revision before sending the operation.
Report completion accepts optional commit references; cancellation requires a report.
Delete and closed-task activation use the client's existing confirmation callback and the same server stream, including server revision revalidation.
Confirmations default to No, Escape declines, and a positive choice still requires Enter.
A failed form submission through the server keeps the draft and disables resubmission until F5 inspects saved state.
The inspection dialog shows saved metadata and Markdown, or the refreshed record listing for creation.
Enter accepts the inspected revision while retaining edits; Escape leaves the draft locked.
Inspection never resends a write.
Creation may have succeeded before a connection failure, so inspect the refreshed listing before recreating it.

## References

Space marks task references across filters.
`y` sends the marked IDs, or the highlighted task, as `[[ID]]` wikilinks through terminal OSC 52; clipboard support belongs to the terminal.
`x` exports the same text through atomic publication to a new file and never overwrites an existing file.
Reference exports use cached selections and local I/O; they do not connect to the server or refresh records.

## Bounds and verification

Loads retain at most 1024 projects, 10000 records, and 64 MiB of indexed contents.
Note file reads and form fields are limited to 4 MiB.
Task listings request one tree page capped at 50 top-level rows, nested at most 64 levels, whose members share the record and content bounds; blocker listings request one flat page capped at 50 tasks.
Workers time out after 30 seconds, except grouping proposals; confirmation callbacks expire after 25 seconds.
Oversized loads require a narrower project scope rather than silently omitting records.

Use `just test -p pwf-tui` for keyboard, draft, rendering, and local I/O contracts.
Terminal/process journeys belong to the existing CLI binary harness.
Follow [verification.md](verification.md) for completion and installed-binary checks.
