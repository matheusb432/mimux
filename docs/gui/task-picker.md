# Task picker

The `new_split` [keybinding](input.md#keybindings), in any direction, Ctrl+Shift+O and Ctrl+Shift+E by default, opens the task picker over the session window's stage, and again closes it; the quake and Ask windows ignore it.
It lists the active pwf tasks of every project, as this machine's `pwf` reports them through the server, and starts `pwf session` on them in a new tab or the shown one.
Its card is the [session palette's](palette.md#session-palette) glass, wider, and dims the terminal as the palette does.
The picker reloads tasks and pwf's session options each time it opens. It shows the previous results and a spinner while loading. If loading fails, the error appears above the list, for example if pwf is missing or cannot reach its server.

The shown tab's project's tasks come first, then the others, newest first; type part of a task's ID or title to narrow them, so `nova266`, `NOVA-0266`, and `nova-266` all find NOVA-0266, as [the task ranking](../../crates/mimux-models/src/task_tracker/search.rs) orders them.
Each row starts with a ring, checked while the task is marked, and shows the task's ID and title with the characters the search matched underlined, its effort and priority, running while an agent claims it, and waiting while a task it is blocked by is listed too; both stay dispatchable.
The highlighted task's preview beside the list shows its metadata, its pwf group among them, and its body as rendered Markdown, saying when pwf's task goes on past what the server read; a card too narrow for both shows the list alone.
A strip between the search field and the list shows the marked tasks even when the search filters them out. It shows how many slots they use, such as `2 of 8`, and a chip with each ID and the start of its title, in command order. Close a chip to unmark the task. When no tasks are marked, the strip shows the marking shortcuts.

While the search has text and pwf's tasks have been read, a New task row ends the list, and is its only row when no task matches: a faint plus, New task, the task's title, and the shown tab's project, which it joins.
Its text goes to `pwf task add` verbatim as shorthand, so ` / `, `/g`, `/c`, `/n`, and `/d` work as in the shell; the row asks for nothing else.
The highlight stays on the row while its text is typed, and its preview echoes the text above the task pwf drafts from it once typing pauses, rendered as a task's preview.
On the Settings tab or a tab outside every project, the row stays but adds nothing, and the command box says why; a tab on another host adds to its project.
The picker takes keyboard focus and returns it to the terminal when it closes. Picker shortcuts take priority over window keybindings such as Ghostty's defaults for Alt+1 and Ctrl+Enter. Other window shortcuts still work, including the shortcut that toggles the picker.

- In the search, Up and Down move the highlight, and Page Up and Page Down move it to the first and last row; a click on a row highlights it.
- Tab marks or unmarks the highlighted task for a multi-task session, then moves down. Click a row's ring to toggle its mark without moving. Marked tasks must belong to one pwf project and fit within [pwf's session limit](../agents/tasks/session.md#contracts). The picker explains why it refuses an extra mark or a New task row that would exceed the limit.
- Alt+G marks the highlighted task with the other tasks of its pwf group and the groups nested in it, and Alt+B with the listed tasks it waits on and those waiting on it, through every link. Blockers come before the tasks waiting on them, then the oldest first; tasks an agent runs, other projects' tasks, and tasks past the session limit stay unmarked, the highlighted task kept within the limit, and the notice says which and why. While the highlighted task is marked, or every task the key would mark is, the key unmarks them all.
- Alt+Enter adds the search text as a task without starting it: the search clears unless it changed meanwhile, the picker stays and reads the tasks again, the notice names the new task's ID, and the marks stay as they were.
- Alt+1 through Alt+9 turn pwf's snippets on and off in pwf's order, as a click on their chips does, and a chip's tooltip shows what its snippet adds.
- Alt+A cycles the agent through pwf's default and each agent and agent:account, and Alt+E the effort through pwf's default and each effort; Shift goes back, as a right click on the chip does.
- Alt+M and Alt+P move to the model and prompt fields, as a click does, where Up and Down walk earlier values and Esc returns to the search.
- Alt+R returns the snippets, agent, effort, and model to pwf's defaults.
- Esc in the search, or a click outside the card, closes the picker.

The card shows the exact command line Enter runs, `pwf session` with the marked tasks, or else the highlighted one, and `-y`, since Enter is the confirmation, or why nothing runs, such as a model starting with `-`:

- Enter runs the task in the active session if it belongs to the same project on this machine and has a single pane idle at its shell. Otherwise, the picker starts a new session for the task's project on this machine and adds the project to the profile if needed. It opens the new tab after the active tab, or after the project's other tabs if you're on a different project. The picker then closes.
- Shift+Enter does the same without showing the new tab, and keeps the picker open with its options; the started tasks lose their marks.
- Ctrl+Enter types it into the shown tab's session when its shell waits idle, and closes the picker; a busy shell, a tab on another host, or the Settings tab keeps the picker open and says why.

On the New task row, the command box shows `pwf session` with the task to come in its ID's place, after the marked tasks when there are any, and each Enter first adds the task, then starts it as above, with the marked tasks in one session; the footer names Alt+Enter while the row can add.
Shift+Enter clears the search once the task is added.
Text typed into the search while an add runs stays there in place of the added task.
If an add finishes after you close the picker, the new task appears in the list without starting. The notice shows the task ID, on the next opening if the picker stays closed.
If pwf never answers an add request, retrying with the same text reuses the request ID so pwf adds the task at most once. If the task is added but fails to start, the notice shows its ID and the list highlights it. Dispatch again to start that task.

A task whose ID's prefix names no Mimux project runs only in the shown tab; a paused project's new session is refused with the server's reason.
One add or command runs at a time, and the picker says when one started or why it did not.
The snippets, agent, effort, and model start as the last started command left them, whatever its project, and the prompt and marks start empty; the window remembers them and the model and prompt fields' recent values in `gui/<port>/task_picker.json` beside the Mimux configuration, ignoring fields it does not know.
The [picker model](../../crates/mimux-gui/src/window_shell/task_picker.rs) tracks selections, checks available actions, and supplies messages. The [picker key map](../../crates/mimux-gui/src/task_picker_keys.rs) defines the fixed shortcuts, and the [desktop picker code](../../crates/mimux-gui/src/desktop/task_picker.rs) loads tasks and starts sessions.
