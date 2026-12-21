# Task picker

The task picker starts a Claude Code or Codex agent on one or more of your [pwf tasks](../tasks/tasks.md). Press Ctrl+Shift+O or Ctrl+Shift+E in the session window to open or close it, or choose **Start an agent on a task…** in the [palette](palette.md).

1. Type part of a task's ID or title. `nova266`, `NOVA-0266`, and `nova-266` all find NOVA-0266. The current project's tasks come first.
2. Read the highlighted task beside the list. Up, Down, Page Up, and Page Down move the highlight.
3. Press Enter. The command box shows the exact `pwf session` command it runs.

Rows show a task's effort and priority. One marked **running** is claimed by an agent, and one marked **waiting** is blocked by a task that is still open. You can start either.

## Where the agent starts

| Key | Starts the agent |
| -- | -- |
| Enter | In the active session if it belongs to the same project on this computer, has one pane, and sits idle at its shell. Otherwise in a new session and tab for the task's project |
| Shift+Enter | The same, without showing the new tab, and the picker stays open for more |
| Ctrl+Enter | In the session behind the picker, when its shell is idle |

When nothing can run, the command box says why, such as a busy shell. New sessions start on this computer, and the picker adds the project to your profile if needed.
A task whose ID belongs to no Mimux project runs only with Ctrl+Enter, and a paused project's tasks need the project resumed first.

## Several tasks in one session

Tab marks the highlighted task and moves down, as clicking the ring at the start of a row does. Enter then starts all marked tasks in one session. A strip above the list keeps them in view while you search.

- Alt+G marks the rest of the task's pwf group.
- Alt+B marks the tasks it waits on and those waiting on it, blockers first.

Press either again to unmark them. Marked tasks must belong to one pwf project and fit [pwf's limit for a session](../agents/tasks/session.md#contracts). Alt+G and Alt+B skip tasks that are running, belong elsewhere, or go past the limit, and say which.

## Agent options

| Key | Changes |
| -- | -- |
| Alt+A, Alt+Shift+A | The agent and account, forward and back |
| Alt+E, Alt+Shift+E | The effort |
| Alt+M | The model. Up and Down recall earlier values, and Esc returns to the search |
| Alt+P | An extra prompt, with the same keys |
| Alt+1 to Alt+9 | pwf's prompt snippets, on or off. Hover over one to read it |
| Alt+R | Agent, effort, model, and snippets, back to pwf's defaults |

You can also click each one. The picker remembers the options you last started with, apart from the prompt.

## Adding a task

While you type, the list ends with **New task**, which uses your text as the title and adds it to the current tab's project. The [shorthand of `pwf task add`](../tasks/tasks.md) works here too, and the preview shows the task pwf would create.

- Enter, Shift+Enter, or Ctrl+Enter on that row adds the task and starts it, together with any marked ones.
- Alt+Enter adds it without starting it, and the picker stays open.

A tab that belongs to no project has nowhere to add the task, and the picker says so.
If the task was added but did not start, the list highlights it so you can start it again. If you close the picker while a task is being added, it is added without starting.

Esc in the search or a click outside closes the picker. If pwf is missing or does not answer, the error appears above the list.
