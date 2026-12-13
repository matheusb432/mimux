# Agents panel

The header stays across the window's full width above the tab row: its Agents button at the left end, then the profile selector and new tab, and the command palette button, which shows the [session palette](palette.md#session-palette) with every session, as `toggle_command_palette` does, or hides it, and the [Branches](branches.md) button before the window controls.
The tab row holds no button, so its tabs take its whole width.
Its middle stays empty, since each tab names its session, unless the window lost its server or connection.
The Agents button opens the Agents sidebar along the window's left edge below the header and tab row, listing every Claude Code and Codex agent thread the server reports on this machine and on each configured host until you close it; [agent status](../agents/terminal/agents.md#agent-status) describes reporting and thread history.
The button counts the agents and [local apps'](../apps.md) items that need you, its tooltip adds how many threads wait for your review, and the `toggle_tab_overview` [keybinding](input.md#keybindings) also opens and closes the sidebar.
The window remembers whether the sidebar is open and how wide; the quake window has none.
The sidebar is glass over the terminal: the terminal's [custom shader](configuration.md#custom-shaders) picture runs on beneath it, blurred, tinted, and darkened as [the glass look](../../crates/mimux-gui/src/glass_look.rs) sets, while the terminal's text and its cards keep beside it.
Without a custom shader the glass tints the terminal's flat background, and with `background-opacity` below 1 the desktop shows through the tint without blur.
The header and tab row are one band of the same glass along the window's top edge, which [the top bar](../../crates/mimux-gui/src/top_bar.rs) lays out: the terminal's picture runs on beneath the band, while the terminal's text and cards, the sidebar, and the right-side panel slot keep below it.
Both catch [the glass light](panels.md#glass-light), and the header's buttons are flat icons on it.
While the keyboard is in the sidebar, the terminal animates its shader as if it had the keyboard, so the picture behind the glass keeps moving.
Drag the sidebar's right edge to resize it; the terminal keeps at least its minimum width, and its text moves once, as the drag ends.
Closing the sidebar gives the terminal its width back; resizing the window gives the terminal the extra room, and a window too narrow for both narrows the sidebar first.
The sidebar opens beside the right-side panel slot, so Agents and the Branches or Appearance panel can show at once; the file viewer, the drop card, the session palette, and the Resume confirmation cover it.

The sidebar sorts agent threads by what they need from you into four zones, above usage at its foot, as [Claude and Codex usage](#claude-and-codex-usage) describes: needs you, to review, working, and Closed, each under a small, dim heading that counts it.
Its rows are glass, with no shelf: rows that need you are raised cards lit amber behind their icon while they wait and coral once they failed, working rows carry a blue light, rows to review are lit green when their turn finished and coral when it failed, and closed rows are dim and unlit.
Each row's time sits in a pill tinted the same way, marked ▶ while working and ✓ once its turn finished; a stopped, ended, or closed row's time stays plain, as [the rows](../../crates/mimux-gui/src/window_shell/agents/rows.rs) decide.

Agents that wait on you or failed lead, each card showing its project's icon, session, and time, what it asks in up to eight lines, with the whole of it in its tooltip, and its answers: a permission's pending call with Allow once and Deny, a single-select question's Answer button, which opens its options beside the sidebar at the card, or a failed turn's error with Retry turn.
Other questions and requests, and every Codex agent's, offer no answers, since only the session can answer them.
A question whose [answer was typed](../agents/terminal/agents.md) while its dialog stays open offers no more answers either: its card says "Answer typed, dialog still open; finish it in the agent's terminal" above Open terminal, which opens its session as clicking the card does.
The zone also lists what [local apps](../apps.md) report waiting on you, such as reviews an app waits for, among the waiting agents by how long each has waited and before failed turns: each with its project's icon, title, the app's mark, how long it has waited, and its detail.
Clicking one asks the app to show it in its own window on this computer, raising the window or opening it, which comes forward under GNOME on Wayland for an app that takes the click's activation token; if it cannot, the row says why for a few seconds, such as that the app isn't running or that Mimux's server needs a restart.
An answer names the state it answers, so an agent that moved on reports that instead of typing into the dialog; an answer's failure shows on its row for a few seconds.

Threads to review follow, most recent first: an agent whose turn finished or stopped with no subagent left running, and a thread whose agent no longer runs, which says why it ended: its session ended, its pane closed, its shell returned, or its process is gone.
A row whose agent finished its turn by asking questions in its final message, which the server [detects when turned on](../agents/terminal/agents.md), lists them in an amber box below its lines in both row modes, each tagged Confirm, Choose with its options, or Answer, with the whole question in its tooltip, until the agent moves on or the thread closes; only the session answers them.
A thread that has not taken a turn, such as a session started without a prompt, has nothing to review and shows in no active zone until its first turn starts or you reopen it; left idle for the settle period, it moves to Closed.
A thread closes by itself when cleared, when its agent exits after finishing its turn, or when it ends without having taken a turn, while an exit mid-turn or after a stopped or failed turn, a crash, or a lost process leaves it to review.
A row to review closes with its quiet ✓ or Close in its right-click menu, and a failed agent's menu offers Close too; the row moves to Closed immediately while this machine's server saves the review, including when the thread's host is offline.
Close and Reopen wait for that save before accepting another review of the same thread; a failure restores the row's confirmed state and says why.
A thread that ended offers Resume… in its row's menu while its host is connected, even when its last session still runs, since its agent left that session.
Resume… asks first on a card in the sidebar's glass over the whole stage naming the host, the directory, and the exact command it types there.
The card holds the keyboard until it closes, then gives it back where it was: Tab and the arrows move between its buttons, Enter presses the focused one, and Esc, Cancel, or a click beside the card keeps the thread as it was.
Confirming starts a new session there that takes up the same thread, as [the resume use case](../../crates/mimux-application/src/agents/resume_agent_thread.rs) names it, and shows it: a project's session as its tab, and a session outside every project in the port's [quake window](quake.md#quake-window), which raises or starts; a failed resume says why on the card.

Working agents follow, longest running first, including an agent whose turn ended while its subagents run, which says how many run and the types their hooks named and counts its time from its turn's start; a thread is never shown as done while its subagents run.
A [silent](../agents/terminal/agents.md) working agent's row says how long nothing was reported in place of its step.
A host that isn't connected keeps its last known threads, marked stale, among the working ones or those to review.

Closed lists the newest closed threads, which [the thread history](../../crates/mimux-models/src/agents/thread_history.rs) bounds, most recently closed first, folded until you open its heading; the window remembers whether it is open.
Its search field finds closed threads older than those it lists: as you type, the [Closed list's search](../../crates/mimux-gui/src/window_shell/agents/closed_search.rs) asks the server for the closed threads whose session name, title, project, host, or linked task holds every word, and lists them in place of the newest, a page at a time behind Show more; clearing the field lists the newest again.
A closed row's menu, found or not, offers Reopen, which returns the thread to review, and Resume… once its thread ended; a new turn returns it by itself, and `mimux agents history` lists older closed threads too.
A row whose thread reported its working directory offers Open shell in working directory in its menu, which starts a shell in that directory on the thread's machine and shows it in the [quake window](quake.md#quake-window).

Rows are Detailed or Compact, as the [settings picker's](configuration.md#settings-picker) Agent rows chooses, and the sidebar switches as soon as the picker saves; neither unfolds on hover.
Detailed rows always show what the agent does now and a row to review how its thread ended, with the row's first task at the end of its last line; Compact rows show the session, time, and title, and fold rows to review into one line, as [the rows](../../crates/mimux-gui/src/window_shell/agents/rows.rs) decide.
In both, a ring around each row's project icon fills to the share of its context window the agent used, turning yellow and then orange at the usage meter's thresholds, with the share in its tooltip; a row whose share is unknown has no ring.
A row whose agent has subagents running marks them as the picker's Subagents chooses: small marks of its maker circle the project icon, one for each up to [a cap](../../crates/mimux-gui/src/agents_panel/subagent_mark.rs) with the count at the icon's corner past it, turning slowly while the window shows and holding still where GNOME turns animations off; or they trail the session's name, up to a smaller cap and then one mark with the count. The mark's tooltip says how many run and the types their hooks named.
A row names another host's session by host, and shows its maker's mark.

Clicking a row anywhere but a button shows the session's tab and gives it the keyboard, opening the session as the palette does when the tab is missing or stopped and adding its project to the profile when needed; an agent in one of a session's companions, such as `scratch-<name>`, shows that session's tab, where the companion shows; a running session outside every project shows in the port's [quake window](quake.md#needs-you-inbox), which raises or starts, and a session no machine runs says so, opening the sidebar when it was closed.
Right-click a row to pin its session to the top of its zone, in the order you pinned, or unpin it, or to close, reopen, or resume its thread; the window remembers its pins, and a pinned session's row shows while its agent's thread sits in a zone.
A Detailed row's task ID is context: its tooltip adds the task's title once the agent's machine resolved it, and clicking it acts as clicking the row.
To read an active task's body, find it in the [task picker](task-picker.md#task-picker), whose preview shows it.
A host whose agents cannot be observed is listed with the reason.
A row that changes zone moves at once and fades in at its new place, while the others close up without motion; GNOME's reduce-animations setting stills the fade.
A sidebar that fails while drawing starts over by itself, keeping what it lists; after repeated failures it stops and says to restart `mimux-gui`, with the details in the window's log.
[The panel model](../../crates/mimux-gui/src/window_shell/agents.rs) owns the order, answers, reviews, resumes, pins, and labels, with [the shared zones](../../crates/mimux-models/src/agents/thread_zones.rs), which join the live agents with the thread history, and [the apps' items](../../crates/mimux-gui/src/window_shell/agents/app_items.rs) among them; [the panel](../../crates/mimux-gui/src/agents_panel.rs) draws it, [the Resume confirmation](../../crates/mimux-gui/src/agents_resume_modal.rs) asks before a resume, and [the harness icon](../../crates/mimux-gui/src/harness_icon.rs) fills the marks the [shared model](../../crates/mimux-models/src/agents/harness_mark.rs) defines.

## Claude and Codex usage

The server keeps each Claude and Codex account's 5-hour and weekly usage on this machine for its clients.
The Agents sidebar pins usage at its foot, with two accounts per row when they fit and one per row in a narrow sidebar.
Each account shows its maker's mark and name, or Usage for a lone account, then its fuller window's share tagged `5h` or `wk` and a meter that turns yellow and then orange at [usage thresholds](../../crates/mimux-gui/src/agents_panel/usage.rs).
The settings picker's Sidebar usage choice can show the week's share and meter instead, with the 5-hour share faint before it when the plan has one.
Hover an account for both windows and their resets, or click the foot for a panel beside the sidebar with a row per account, each window's meter, share, and time until it resets, or why the account has none; a plan without a 5-hour window reads No limit there.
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
The request it sends, `get_usage` of the Agent SDK's stream mode, is left out of Anthropic's public documentation, so a Claude Code update can stop answering it; the account then reads Claude Code no longer reports usage, and sessions' status lines keep reporting their own usage.
An account whose refresh fails otherwise reads Usage unavailable, and the server's log says why.
[Anthropic's authentication terms](https://code.claude.com/docs/en/legal-and-compliance#authentication-and-credential-use) say how a subscription login may be used with the Agent SDK; read them before listing Claude accounts.
For a Codex account it asks `codex app-server` under that home for the account's rate limits, as T3 Code does.
The server finds `claude` and `codex` on its `PATH`, else where their installers put them.
Without a list, the server starts neither program.
Usage stays on its machine and resets with the server.
