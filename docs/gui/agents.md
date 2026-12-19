# Agents panel

The header spans the window above the tab row. From left to right it holds Agents, the profile selector, New tab, the command palette button, and [Branches](branches.md), followed by the window controls. The command palette button toggles the [session palette](palette.md#session-palette) with every session, as `toggle_command_palette` does.
The tab row holds no button, so its tabs take its whole width.
The center of the header offers [Back and Next](#return-to-work) while you visit pending sessions. Server and connection errors take priority there.
The Agents button opens the Agents sidebar along the window's left edge below the header and tab row, listing every Claude Code and Codex agent thread the server reports on this machine and on each configured host until you close it; [agent status](../agents/terminal/agents.md#agent-status) describes reporting and thread history.
The button counts the agents and [local apps'](../apps.md) items that need you, its tooltip adds how many threads wait for your review, and the `toggle_tab_overview` [keybinding](input.md#keybindings) also opens and closes the sidebar.
The window remembers whether the sidebar is open and how wide; the quake window has none.
The sidebar blurs, tints, and darkens the terminal's [custom shader](configuration.md#custom-shaders), which keeps running behind it. Terminal text and cards stay beside the sidebar. See [the glass effect](../../crates/mimux-gui/src/glass_look.rs).
Without a custom shader the glass tints the terminal's flat background, and with `background-opacity` below 1 the desktop shows through the tint without blur.
The header and tab row form a glass band across the top of the window. The terminal picture continues behind it. Terminal text and cards, the sidebar, and the right-side panel slot sit below it. See [the top bar layout](../../crates/mimux-gui/src/top_bar.rs).
Both catch [the glass light](panels.md#glass-light), and the header's buttons are flat icons on it.
While the keyboard is in the sidebar, the terminal animates its shader as if it had the keyboard, so the picture behind the glass keeps moving.
Drag the sidebar's right edge to resize it; the terminal keeps at least its minimum width, and its text moves once, as the drag ends.
Closing the sidebar gives the terminal its width back; resizing the window gives the terminal the extra room, and a window too narrow for both narrows the sidebar first.
The sidebar opens beside the right-side panel slot, so Agents and the Branches or Appearance panel can show at once; the file viewer, the drop card, the session palette, and the Resume confirmation cover it.

The sidebar groups threads into four sections above [Claude and Codex usage](#claude-and-codex-usage). Each section has a small, dim heading with a count. From top to bottom they show agents that need you, threads to review, working agents, and Closed threads.
Its rows are glass, with no shelf: rows that need you are raised cards lit amber behind their icon while they wait and coral once they failed, working rows carry a blue light, rows to review are lit green when their turn finished and coral when it failed, and closed rows are dim and unlit.
Each row's time sits in a pill tinted the same way, marked ▶ while working and ✓ once its turn finished; a stopped, ended, or closed row's time stays plain, as [the rows](../../crates/mimux-gui/src/window_shell/agents/rows.rs) decide.

Cards for waiting agents and failed turns appear first. Each shows the project icon, session, time, and up to eight lines of the request, with the full text in its tooltip. Permission cards show the pending call with Allow once and Deny. A single-select question has an Answer button that opens the options beside the card. A failed turn shows the error and Retry turn.
Other questions and requests, and every Codex agent's, offer no answers, since only the session can answer them.
A question whose [answer was typed](../agents/terminal/agents.md) while its dialog stays open offers no more answers either: its card says "Answer typed, dialog still open; finish it in the agent's terminal" above Open terminal, which opens its session as clicking the card does.
Items from [local apps](../apps.md), such as pending reviews, appear among the waiting agents, ordered by how long each has waited, ahead of failed turns. Each row shows the project icon, title, app icon, wait time, and details.
Click an item to open or raise its app's window on this computer. Under GNOME on Wayland, the app comes to the front if it accepts the activation token from the click. If Mimux can't open the item, the row briefly explains why, for example when the app isn't running or the Mimux server needs a restart.
An answer names the state it answers, so an agent that moved on reports that instead of typing into the dialog; an answer's failure shows on its row for a few seconds.

Threads to review appear next, most recent first. They include finished or stopped turns with no subagents still running, and threads whose agent has exited. Ended threads show the reason, such as a session ending, a pane closing, the shell returning, or the process disappearing.
A row whose agent finished its turn by asking questions in its final message, which the server [detects when turned on](../agents/terminal/agents.md), lists them in an amber box below its lines in both row modes, each tagged Confirm, Choose with its options, or Answer, with the whole question in its tooltip, until the agent moves on or the thread closes; only the session answers them.
A thread that has not taken a turn, such as a session started without a prompt, has nothing to review and shows in no active zone until its first turn starts or you reopen it; left idle for the settle period, it moves to Closed.
A thread closes by itself when cleared, when its agent exits after finishing its turn, or when it ends without having taken a turn, while an exit mid-turn or after a stopped or failed turn, a crash, or a lost process leaves it to review.
A row to review closes with its quiet ✓ or Close in its right-click menu, and a failed agent's menu offers Close too; the row moves to Closed immediately while this machine's server saves the review, including when the thread's host is offline.
Close and Reopen wait for that save before accepting another review of the same thread; a failure restores the row's confirmed state and says why.
A thread that ended offers Resume… in its row's menu while its host is connected, even when its last session still runs, since its agent left that session.
Resume… opens a glass confirmation card from the sidebar over the whole work area. It shows the host, directory, and exact command Mimux will type there.
The card holds the keyboard until it closes, then gives it back where it was: Tab and the arrows move between its buttons, Enter presses the focused one, and Esc, Cancel, or a click beside the card keeps the thread as it was.
Confirming starts a new session there that takes up the same thread, as [the resume use case](../../crates/mimux-application/src/agents/resume_agent_thread.rs) names it, and shows it: a project's session as its tab, and a session outside every project in the port's [quake window](quake.md#quake-window), which raises or starts; a failed resume says why on the card.

Working agents follow, longest running first. An agent stays in this section while its subagents run, even if its own turn has ended. Its row shows how many subagents are running and the types their hooks reported. The timer starts at the beginning of the turn.
A [silent](../agents/terminal/agents.md) working agent's row says how long nothing was reported in place of its step.
A host that isn't connected keeps its last known threads, marked stale, among the working ones or those to review.

The Closed section starts collapsed and remembers whether you expand it. It shows recently closed threads, newest first, up to the [thread history limit](../../crates/mimux-models/src/agents/thread_history.rs).
Search can find older closed threads. As you type, [the search](../../crates/mimux-gui/src/window_shell/agents/closed_search.rs) asks the server for threads that match every word across the session name, title, project, host, or linked task. Results replace the newest threads, and Show more loads the next page. Clear the field to return to the newest threads.
Use Reopen from any closed row's menu to return the thread to review, or Resume… if the thread has ended. A new turn also returns a thread to review. Use `mimux agents history` to list older closed threads.
A row whose thread reported its working directory offers Open shell in working directory in its menu, which starts a shell in that directory on the thread's machine and shows it in the [quake window](quake.md#quake-window).

Rows are Detailed or Compact, as the [settings picker's](configuration.md#settings-picker) Agent rows chooses, and the sidebar switches as soon as the picker saves; neither unfolds on hover.
Detailed rows always show what the agent does now and a row to review how its thread ended, with the row's first task at the end of its last line; Compact rows show the session, time, and title, and fold rows to review into one line, as [the rows](../../crates/mimux-gui/src/window_shell/agents/rows.rs) decide.
In either row style, the ring around a row's project icon shows how much of the agent's context window it has used. The ring turns yellow and then orange at the usage meter's thresholds. Hover over it to see the percentage. If usage is unknown, the row has no ring.
A row whose agent has subagents running marks them as the picker's Subagents chooses: small marks of its maker circle the project icon, one for each up to [a cap](../../crates/mimux-gui/src/agents_panel/subagent_mark.rs) with the count at the icon's corner past it, turning slowly while the window shows and holding still where GNOME turns animations off; or they trail the session's name, up to a smaller cap and then one mark with the count. The mark's tooltip says how many run and the types their hooks named.
A row names another host's session by host, and shows its maker's mark.

Click a row outside its buttons to show and focus the session's tab. For a missing or stopped tab, the sidebar opens the session as the palette does and adds its project to the profile if needed. For a companion such as `scratch-<name>`, it shows the parent session's tab with the companion visible. A running session outside any project opens in the port's [quake window](quake.md#needs-you-inbox), which starts or comes forward. If the session is no longer running on any machine, the sidebar opens if needed and reports that.
Right-click a row to pin its session to the top of its zone, in the order you pinned, or unpin it, or to close, reopen, or resume its thread; the window remembers its pins, and a pinned session's row shows while its agent's thread sits in a zone.
A Detailed row's task ID is context: its tooltip adds the task's title once the agent's machine resolved it, and clicking it acts as clicking the row.
To read an active task's body, find it in the [task picker](task-picker.md#task-picker), whose preview shows it.
A host whose agents cannot be observed is listed with the reason.
When a row changes sections, the surrounding rows move immediately and the moved row fades in at its new position. GNOME's reduce-animations setting disables the fade.
A sidebar that fails while drawing starts over by itself, keeping what it lists; after repeated failures it stops and says to restart `mimux-gui`, with the details in the window's log.
The [panel model](../../crates/mimux-gui/src/window_shell/agents.rs) sorts and labels rows and handles answers, reviews, resumes, and pins. It uses [shared thread grouping](../../crates/mimux-models/src/agents/thread_zones.rs) to combine live agents with thread history and includes [items from local apps](../../crates/mimux-gui/src/window_shell/agents/app_items.rs). The [panel view](../../crates/mimux-gui/src/agents_panel.rs) draws the rows and the [Resume dialog](../../crates/mimux-gui/src/agents_resume_modal.rs) asks for confirmation. The [agent icon renderer](../../crates/mimux-gui/src/harness_icon.rs) draws the symbols defined by the [shared icon model](../../crates/mimux-models/src/agents/harness_mark.rs).

## Return to work

When an Agents row or [`mimux-gui open`](launch.md) takes you from one session tab to another that needs you, **← Back to ‹tab›** returns to the original tab. Back remembers where you started as you visit more pending sessions, even if you reorder the tabs. Switching tabs yourself or closing the original tab ends the visit.

**Next →** opens the next distinct session in inbox order, followed by completed turns with detected questions, wrapping to the first. Agents sharing a tab, including scratch companions, count once. Sessions with the same name on different hosts count separately. The position and total refer to these tabs.
When the current session no longer needs you, Next starts at the first pending session. When there is nowhere else to go, Next disappears. Back stays available until you choose to leave. Resolving a wait leaves the current tab and keyboard focus in place.

## Claude and Codex usage

The server keeps each Claude and Codex account's 5-hour and weekly usage on this machine for its clients.
The Agents sidebar pins usage at its foot, with two accounts per row when they fit and one per row in a narrow sidebar.
Each account shows its maker's mark and name, or Usage for a lone account, then its fuller window's share tagged `5h` or `wk` and a meter that turns yellow and then orange at [usage thresholds](../../crates/mimux-gui/src/agents_panel/usage.rs).
The settings picker's Sidebar usage choice can show the week's share and meter instead, with the 5-hour share faint before it when the plan has one.
Hover over an account to see usage and reset times for both windows. Click the usage area to open a panel beside the sidebar with each account's meters, percentages, and time until reset, or the reason usage is unavailable. A plan without a 5-hour window shows No limit for that window.
The foot and its panel share the pet’s per-account [Show, Hide, and Only when current choices](../pet.md#usage-widget).
Change them in the [settings picker's](configuration.md#settings-picker) Usage section; an open Agents sidebar redraws when the picker saves them, even without a new usage sample, and rereads them on its periodic refresh too.
An account keeps its name when it is the only visible account among several tracked accounts.

Every Claude Code session whose status line runs `mimux agents report --status-line` reports its own account's usage, with or without tmux.
To also fetch an account's usage while none of its sessions runs, list up to four accounts in Mimux's `config.toml`, then restart the server:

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

Each `name` is up to 12 letters, digits, `-`, and `_`, and each `home` is a Claude Code configuration directory, or with `harness = "codex"` a Codex home, absolute or under `~/`.
Listed accounts come first, in their order; an account seen only through status lines follows, named after its directory, with `~/.claude` named `main`.
On each refresh, the fetcher starts each listed Claude account's own unmodified `claude` under that home and asks it for the account's usage, which `claude` reads with its own login.
Mimux reads no login and sends no prompt, so a refresh uses none of the plan.
Anthropic's public docs omit the `get_usage` request in the Agent SDK's stream mode. If a Claude Code update stops answering it, the account shows Claude Code no longer reports usage. Session status lines continue to report usage.
An account whose refresh fails otherwise reads Usage unavailable, and the server's log says why.
[Anthropic's authentication terms](https://code.claude.com/docs/en/legal-and-compliance#authentication-and-credential-use) say how a subscription login may be used with the Agent SDK; read them before listing Claude accounts.
For a Codex account it asks `codex app-server` under that home for the account's rate limits, as T3 Code does.
The server finds `claude` and `codex` on its `PATH`, else where their installers put them.
Without a list, the server starts neither program.
Usage stays on its machine and resets with the server.
