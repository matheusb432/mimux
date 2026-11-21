# Task picker

The `new_split` [keybinding](input.md#keybindings), in any direction, Ctrl+Shift+O and Ctrl+Shift+E by default, opens the task picker over the session window's stage, and again closes it; the quake and Ask windows ignore it.
It lists the active pwf tasks of every project, as this machine's `pwf` reports them through the server, and starts `pwf session` on them in a new tab or the shown one.
Its card is the [session palette's](palette.md#session-palette) glass, wider, and dims the terminal as the palette does.
Each opening reads the tasks and pwf's session options afresh; the previous ones show meanwhile, a spinner turns beside the search field, and a failed reading says why above the list, such as pwf not being installed or not reaching its server.

The shown tab's project's tasks come first, then the others, newest first; type part of a task's ID or title to narrow them, so `nova266`, `NOVA-0266`, and `nova-266` all find NOVA-0266, as [the task ranking](../../crates/mimux-models/src/task_tracker/search.rs) orders them.
Each row starts with a ring, checked while the task is marked, and shows the task's ID and title with the characters the search matched underlined, its effort and priority, running while an agent claims it, and waiting while a task it is blocked by is listed too; both stay dispatchable.
The highlighted task's preview beside the list shows its metadata, its pwf group among them, and its body as rendered Markdown, saying when pwf's task goes on past what the server read; a card too narrow for both shows the list alone.
A strip between the search and the list shows the marked tasks, whatever the search shows: how many of a session's tasks they take, such as `2 of 8`, and a chip for each with its ID and the start of its title, in the order the command takes them, whose close button unmarks it; with nothing marked, it names the keys that mark.

While the search has text and pwf's tasks have been read, a New task row ends the list, and is its only row when no task matches: a faint plus, New task, the task's title, and the shown tab's project, which it joins.
Its text goes to `pwf task add` verbatim as shorthand, so ` / `, `/g`, `/c`, `/n`, and `/d` work as in the shell; the row asks for nothing else.
The highlight stays on the row while its text is typed, and its preview echoes the text above the task pwf drafts from it once typing pauses, rendered as a task's preview.
On the Settings tab or a tab outside every project, the row stays but adds nothing, and the command box says why; a tab on another host adds to its project.
The picker takes the keyboard while it shows and gives it back to the terminal once it closes; its keys act before window keybindings, which Ghostty's defaults give some of them, such as Alt+1 and Ctrl+Enter, and other keybindings still act, so the chord that opened it closes it.

- In the search, Up and Down move the highlight, and Page Up and Page Down move it to the first and last row; a click on a row highlights it.
- Tab marks the highlighted task for a session of several tasks, or unmarks it, then moves down to the next task, and a click on a row's ring marks or unmarks that task in place; marks stay within one pwf project and within [pwf's session limit](../agents/tasks/session.md#contracts), and a mark past either, or a New task row that would join one mark too many, says why it cannot.
- Alt+G marks the highlighted task with the other tasks of its pwf group and the groups nested in it, and Alt+B with the listed tasks it waits on and those waiting on it, through every link. Blockers come before the tasks waiting on them, then the oldest first; tasks an agent runs, other projects' tasks, and tasks past the session limit stay unmarked, the highlighted task kept within the limit, and the notice says which and why. While the highlighted task is marked, or every task the key would mark is, the key unmarks them all.
- Alt+Enter adds the search text as a task without starting it: the search clears unless it changed meanwhile, the picker stays and reads the tasks again, the notice names the new task's ID, and the marks stay as they were.
- Alt+1 through Alt+9 turn pwf's snippets on and off in pwf's order, as a click on their chips does, and a chip's tooltip shows what its snippet adds.
- Alt+A cycles the agent through pwf's default and each agent and agent:account, and Alt+E the effort through pwf's default and each effort; Shift goes back, as a right click on the chip does.
- Alt+M and Alt+P move to the model and prompt fields, as a click does, where Up and Down walk earlier values and Esc returns to the search.
- Alt+R returns the snippets, agent, effort, and model to pwf's defaults.
- Esc in the search, or a click outside the card, closes the picker.

The card shows the exact command line Enter runs, `pwf session` with the marked tasks, or else the highlighted one, and `-y`, since Enter is the confirmation, or why nothing runs, such as a model starting with `-`:

- Enter runs it in the shown tab's session when that is a session of the task's project on this machine with nothing running in it, its only pane waiting at its shell; otherwise it runs it in a new session of the task's project on this machine and shows that session's tab right after the shown one, or after the project's other tabs when the shown tab is another project's, adding the project to the profile when needed. The picker then closes.
- Shift+Enter does the same without showing the new tab, and keeps the picker open with its options; the started tasks lose their marks.
- Ctrl+Enter types it into the shown tab's session when its shell waits idle, and closes the picker; a busy shell, a tab on another host, or the Settings tab keeps the picker open and says why.

On the New task row, the command box shows `pwf session` with the task to come in its ID's place, after the marked tasks when there are any, and each Enter first adds the task, then starts it as above, with the marked tasks in one session; the footer names Alt+Enter while the row can add.
Shift+Enter clears the search once the task is added.
Text typed into the search while an add runs stays there in place of the added task.
An add that answers once its picker has closed lists the task without starting it, and the notice, the next opening's when the picker stays closed, names its ID.
When pwf's answer to an add never comes, trying the same text again reuses the attempt's request ID, so pwf adds the task at most once; when the task is added but does not start, the notice names its ID and the list shows it highlighted, so dispatching again starts it rather than adding another.

A task whose ID's prefix names no Mimux project runs only in the shown tab; a paused project's new session is refused with the server's reason.
One add or command runs at a time, and the picker says when one started or why it did not.
The snippets, agent, effort, and model start as the last started command left them, whatever its project, and the prompt and marks start empty; the window remembers them and the model and prompt fields' recent values in `gui/<port>/task_picker.json` beside the Mimux configuration, ignoring fields it does not know.
[The picker's model](../../crates/mimux-gui/src/window_shell/task_picker.rs) owns these decisions and texts, [its keys](../../crates/mimux-gui/src/task_picker_keys.rs) the fixed key map, and [the desktop's picker requests](../../crates/mimux-gui/src/desktop/task_picker.rs) the reading and running.
