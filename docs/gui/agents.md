# Agents sidebar

The Agents sidebar lists the Claude Code and Codex agents running on this computer and your other ones, lets you answer them, and shows your plan usage.
Agents appear once Mimux's hooks are installed. Run `mimux agents install` and restart your agents, as [Connect Claude Code or Codex](../README.md#connect-claude-code-or-codex) describes.

## Agents panel

Click the leftmost button in the header. It carries a count of the agents and [local apps'](../apps.md) items that need you. You can also bind a key to Ghostty's `toggle_tab_overview` [action](input.md#keybindings).
Drag the sidebar's right edge to resize it. The window remembers its width and whether it is open.

From top to bottom:

1. **Agents that need you**, on amber cards while they wait and coral ones when a turn failed.
2. **Threads to review**, green when a turn finished and coral when it failed. A thread is one conversation with an agent.
3. **Working agents**, with a timer since their turn started and what they are doing.
4. **Closed** threads, folded until you open them.
5. [Your plan usage](#claude-and-codex-usage).

Click a row to show its session, which opens a tab if there is none. A session outside every project opens in the [quake window](quake.md#quake-window).

### Answering

Cards show up to eight lines of what the agent asks, with the rest in the tooltip.

- A Claude Code permission request offers **Allow once** and **Deny**.
- A question with one answer to pick offers **Answer**, which lists the options.
- A failed turn offers **Retry turn**.
- Other questions, and everything Codex asks, need the session itself. Click the card to go there.

If a card says "Answer typed, dialog still open", Mimux typed your answer but the agent's dialog did not close. Open the terminal and finish it there.

Items from local apps, such as pending reviews, appear among the waiting agents. Clicking one opens it in the app's own window.

### Reviewing and closing

When you have dealt with a finished thread, click its ✓, or choose **Close** in its right-click menu, to move it to Closed. A new turn brings it back, and so does **Reopen**.
Threads close by themselves when you clear them or when the agent exits after a finished turn. If an agent exits in the middle of a turn, crashes, or fails, its thread stays for you to review.
A thread that has not taken a turn yet does not show.

If the agent ended its turn by asking you something in its message, the row can list those questions in an amber box. This detection is off by default, and [the agent guide](../agents/terminal/agents.md) shows how to turn it on.

Under Closed, search by session, title, project, computer, or linked task. `mimux agents history` lists the same threads in a terminal.

### The row menu

Right-click a row:

- **Pin to top** keeps its session first in its section.
- **Close** or **Reopen**.
- **Resume…**, for a thread that has ended, shows the computer, folder, and command first. Confirming starts a new session that continues the same conversation.
- **Open shell in working directory** opens a shell in the agent's folder, in the quake.

### Reading a row

- The ring around the project icon shows how full the agent's context window is, turning yellow and then orange. Hover for the percentage.
- Small marks circling the icon, or following the name, are running subagents. An agent stays under working while they run.
- A working row that says how long nothing was reported belongs to an agent that has gone quiet.
- Rows from a computer that is not connected are marked stale and show the last known state.

The [settings picker](configuration.md#settings-picker) switches between Detailed and Compact rows and between the two subagent marks.

## Return to work

When you jump to an agent that needs you, the header offers **← Back to ‹tab›**, which returns to where you started even after several jumps, and **Next →**, which goes to the next session that needs you.
Next goes through waiting agents first, then finished turns that asked a question, and then starts over. Agents that share a tab count once. Switching tabs yourself ends the visit.

## Claude and Codex usage

The foot of the sidebar shows how much of each account's plan is used: the fuller of the 5-hour and weekly windows, tagged `5h` or `wk`, with a meter that turns yellow and then orange. Hover for both windows, or click for every account's meters and reset times.
In the [settings picker's](configuration.md#settings-picker) Usage section you can show the week instead, and choose for each account **Show**, **Hide**, or **Only when current**. The [desktop pet](../pet.md#usage-widget) follows the same choice.

Claude Code sessions whose status line runs `mimux agents report --status-line` report their account's usage by themselves.
To follow accounts while none of their sessions runs, list up to four in Mimux's `config.toml` and restart the server:

```toml
[[usage.accounts]]
name = "main"
home = "~/.claude"

[[usage.accounts]]
name = "alt"
home = "~/.claude-alt"

[[usage.accounts]]
name = "codex"
home = "~/.codex"
harness = "codex"
```

| Key | What it holds |
| -- | -- |
| `name` | Up to 12 letters, digits, `-`, and `_` |
| `home` | The account's Claude Code configuration directory or Codex home, absolute or under `~/` |
| `harness` | `"codex"` for a Codex account. Leave it out for Claude |

Listed accounts come first, in this order. An account known only from its status line is named after its directory, with `~/.claude` named `main`.

For each listed account, the server starts that account's own `claude` or `codex` program and asks it for the usage. Mimux reads no login and sends no prompt, so a refresh uses none of your plan. Without a list it starts neither program.
Read [Anthropic's authentication terms](https://code.claude.com/docs/en/legal-and-compliance#authentication-and-credential-use) before listing Claude accounts. They say how a subscription login may be used with the Agent SDK, whose interface this request goes through.

| The account shows | Meaning |
| -- | -- |
| Usage unavailable | The refresh failed. The server's log says why |
| Claude Code no longer reports usage | A Claude Code update stopped answering the request, which Anthropic does not document. Status lines still report usage |
| No limit | The plan has no 5-hour window |

Usage stays on its computer and starts empty when the server restarts.
