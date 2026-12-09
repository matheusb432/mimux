# Quake window

The quake window is a drop-down terminal docked to a screen edge, the right one unless [configured](#docking).
It is a second window role with its own process, application id `io.github.mimux.Gui.Quake.p<port>`, launcher entry, and log, so GNOME places, raises, and tracks it apart from the session window; [window roles](../../crates/mimux-gui/src/window_role.rs) own the names.
Under Wayland, GNOME 46 lets no application place its own window or bind a global shortcut, and GNOME 49 and 50 retire the X11 sessions where an application could, so Mimux's GNOME Shell extension, [Mimux Shell](#mimux-shell), docks, shows, and hides it.
The quake decides where it docks, and asks the extension to show it whenever it is raised, as by `mimux-gui quake`.
The quake uses the same server as the session window, starts and stays up [without it](#without-a-server), and takes no `--profile`.

The quake keeps its own server-backed sessions, independent of every profile's saved tabs and of the session window, and remembers them, the one it showed last, and the session it started for each [startup project](#startup-projects) in `gui/<port>/quake.json`.
At launch it opens a session for each of its startup projects, then restores those still running, including those on a host whose latest listing is pending or failed, whose tabs wait for the host.
It opens their tabs before its window maps, starting the terminal of the session it shows first, so they attach while the window and its renderer start.
It shows the one it showed last while it is still there, and otherwise the first startup project's; when it holds no session, it starts a scratch session in the home directory on this machine, named `quake`, then `quake-1`, `quake-2`, and so on.
Its sessions are grouped by machine: this machine's first, then each configured host's in configuration order.
A session leaves the quake when the user closes it, kills it, or it ends on its machine.
When its terminal stops while its machine still runs it, such as after its client detached or an attach failed, its tab stays, shows why it stopped, and offers Reopen, which attaches it again; the session leaves once its machine's listing shows it ended.
The session window shows a running session that belongs to no project in the quake, such as one an [agent thread resumed in](agents.md#agents-panel) or one an Agents row, `mimux-gui open`, or Clawd asks for, by running the quake's entry as `mimux-gui quake open` with its activation token: a running quake adds it and shows itself, and otherwise a new quake starts with it, which the extension docks and slides in.

The terminal runs to the window's top and side edges, without a title bar, frame, or shadow, above a tab row along the bottom edge.
The row is the session window's [tab row](tabs.md#sessions-and-profiles) holding the quake's sessions in order: tabs show project icons, name their sessions, remote hosts' monograms, and program titles, share project underlines, glow on the shown tab, and carry the [marks](tabs.md#sessions-and-profiles) the main window's tabs do, which the session list's rows show too; a click shows a tab, and the shown tab's close button or a middle click closes it in the quake and keeps it running; the tabs of a host that is asleep or off leave the row for the host's chip, as in the session window.
A tab's right-click menu opens above it and offers Reopen or Retry now, Edit project… on a project's tab, Close tab, and Kill session, as the session window's does, without a new session or agent sections; its tabs do not drag.
Ctrl+hover and Ctrl+click open [paths in the terminal](input.md#paths-in-the-terminal) on the file viewer card, as in the session window.
While the shown tab's session runs on another host, a thin band in that host's monogram tint runs down the quake's inner, left edge from the window's top through the tab row; it lies over the terminal, which keeps its columns, and follows the shown tab, so a tab on this machine and a quake showing no tab have none, as [the host edge](../../crates/mimux-gui/src/host_edge.rs) decides.
A failed request or a lost server connection is named in a notice over the terminal's bottom left corner, just above the row, so the tabs keep their width.
While the quake runs, its tabs on other hosts stay attached when it is hidden, so summoning it shows them at once rather than reattaching; their programs' output keeps crossing the network meanwhile, and a tab that loses its host reattaches while hidden.
A hidden quake shows no session: its tabs collect marks and their sessions' Web Push notifications go out as if no window showed them, until it shows them again.

The new-tab button and `toggle_command_palette` [keybinding](input.md#keybindings), Ctrl+Shift+P by default, open and close the session list over the terminal's bottom right corner; the list takes the keyboard while it shows, and clicking a tab closes it.
The list keeps one width whichever row is selected, and grows up the terminal until a strip of the terminal is left above it, then scrolls, keeping the selected row in view.
`new_tab`, Ctrl+Shift+T, starts a session right after the shown tab, on the shown tab's machine: the next free numbered session of the tab's project, or on a tab outside every project a scratch session in the current folder of the pane the tab shows, its session's or, while Alt+w shows it, its scratch companion's, as Ghostty's `tab-inherit-working-directory` does; while no tab shows, it opens the list.
The scratch session starts in the home folder there instead when that setting is off, when the machine's server names no folder for the pane, and when the folder is gone, as a deleted worktree's is though the multiplexer still reports it; a host that predates starting sessions in a folder refuses the new session and says so rather than starting it in the home folder.
A project's next free numbered session is the lowest `<session>-N` that its machine does not run and that no active project takes as its own session name, started in the project's folder there.
The list leads with a New shell in ‹project› row for each project of the quake's profile, in profile order, under a Projects header; Enter starts the project's next free numbered session on the row's machine, after that machine's other sessions, and Left and Right move the row between this machine and each configured host whose latest listing answered; the quake keeps each project's machine until it stops.
On one of the quake's session rows, Left and Right move the row's host marker along the same machines, and Enter then goes there in a new tab, leaving the row's tab in place: for a session in a project, to the quake's tab of that project there, or else to the project's own session there, attached when the machine's latest listing runs it and otherwise started in the project's folder there; for a session outside every project, to a new scratch session there.
The marker returns to the session's own machine once the selection leaves the row or the list closes.
The list opens on the shown session, and below the project rows holds the quake's sessions under a header per machine, with their projects' icons, their projects' names unless a name only repeats the session's, and numbered for the digit keys; one row for each host that is asleep or off in place of its tucked tabs, which Enter lists in the [session palette](palette.md#session-palette)'s Hosts page; the sessions running on any machine that the quake does not show and that belong to no project, other than sessions' companions such as `scratch-<name>`, which Enter attaches; a new session on this machine and on each configured host whose latest listing answered; and Attach a running session, which opens the [session palette](palette.md#session-palette) over the quake.
Opening the list asks the server for fresh host listings and reads every machine's sessions again, so its rows change as hosts answer.
That palette lists every active project's sessions alike, and opening one adds it to the quake without saving a profile tab or changing the profile; its Profiles page chooses which profile's projects come first, starting from the one the session window remembers.
In the list, Up and Down or `k` and `j` move, Enter runs the row, 1 through 9 show a session, Delete closes the selected session and keeps it running, Ctrl+Delete or Ctrl+K asks inline before killing the selected session on its machine, where Enter kills it and Esc keeps it, and Esc closes the list, as does a click outside it; after a close or a kill the selection moves to the session after it, else the one before it, so pressing Delete again closes the next session; window keybindings such as `goto_tab`, `next_tab`, and `close_tab` act on the quake's sessions.
Each row's host marker, what Enter does, and its digit line up in columns, and rows under their machine's header name no host.
While the quake holds no tab, neither a session nor a [local shell](#without-a-server), the list stays open and the empty terminal says how to start or attach one.
[The quake task](../../crates/mimux-gui/src/quake.rs), [its list](../../crates/mimux-gui/src/quake/list.rs), [the list's drawing](../../crates/mimux-gui/src/quake_overlay.rs), and [its keys](../../crates/mimux-gui/src/quake_keys.rs) own these rules.

## Without a server

The quake starts whether or not its server answers, from a launcher, `mimux-gui quake`, or [Mimux Shell](#mimux-shell)'s hidden start alike, and keeps running while the server is away.
While no server answers, the [lost-server panel](tabs.md#closing-tabs-and-the-window) fills the quake in place of its list and its tabs' cards, offering Retry now, Start server, and Local shell beside the error behind Details; the quake tries the server again after a growing delay, which [the server follower](../../crates/mimux-gui/src/desktop/server_updates.rs) bounds, until it answers or [refuses the quake](launch.md#launch), and once it answers, restores its sessions as a launch with the server does.
A quake that loses its server later shows the same panel.

Nothing opens on its own: Local shell, or `new_tab` or the + button while the quake cannot use its server, opens a local shell tab and shows it, and the panel steps aside while one shows; the header still names what is wrong with the server, and the quake's list stays away until the server answers.
A local shell runs your shell, as `SHELL` names it or else your account, in your home directory, on this machine, without the variables that mark the session the quake was started from, such as a tmux pane's or a coding agent's.
It runs outside the Mimux server, so the phone and the other windows do not see it, and `quake.json` does not keep it.
Its tab follows the quake's session tabs and reads as local: a computer glyph and Local shell, with no project or host monogram, and a tooltip saying it runs on this computer, outside the Mimux server and the phone.
Files dropped on it are refused, saying uploads go through the server, and it offers no path peeks or agent marks.
It stays until you close it or its shell exits, including after the server answers again, when the quake's sessions return beside it and it stays shown.
The quake holds [a few local shells](../../crates/mimux-gui/src/window_shell/tabs.rs) at once; asking for another then shows the last.
Until the server first answers, the [Appearance panel](configuration.md#appearance-panel) shows the default choices rather than the saved ones, and its changes fail, saying why.
[Local shell tabs](../../crates/mimux-gui/src/window_shell/local_shell.rs) own these rules.

## Needs-you inbox

The quake follows every Claude Code and Codex agent on this machine and each configured host, their threads' history, and the [local apps'](../apps.md) items, though not usage, and holds what needs you now: agents waiting on a permission or a question, failed turns that the session window's [Agents panel](agents.md#agents-panel) has not closed, and apps' items waiting on you.
While any does, a pill at the tab row's end, before the new-tab button, counts them, amber while anything waits and coral once only failed turns remain; it hides when nothing needs you.
The pill opens a sheet across the quake over the bottom of the terminal, in the [needs-you zone's](agents.md#agents-panel) order: waits and apps' items oldest first, then failed turns.
The sheet leads with the selected agent's last screen lines, read without attaching its session, then one row per entry: an agent's project icon lit amber or coral, its session, maker, title, host, and how long it has waited, what it asks, and its answers, Allow once and Deny for a permission, a single-select question's numbered options, or Retry turn, which show their keys on the selected row; a question or request only its session can answer says so, and a question whose [answer was typed](../agents/terminal/agents.md) while its dialog stays open says "Answer typed, dialog still open; Enter opens its terminal to finish it" in place of its options.
An app's item names its app and detail, and Enter asks the app to show it, as clicking it in the Agents panel does.
The sheet takes the keyboard while it shows: Up and Down or `k` and `j` select, A allows once, D denies, 1 through 9 pick an option, R retries, S opens a shell in the selected agent's working directory on its machine in a new tab beside its session's and closes the sheet, as the Agents panel's [Open shell in working directory](agents.md#agents-panel) does, doing nothing on a row whose folder is unknown or an app's item, Enter opens the selected agent's session in the quake, as [clicking its row](agents.md#agents-panel) picks it, and closes the sheet, and Esc, the pill, or a click beside the sheet closes it; other keys without Ctrl, Alt, or Super do nothing, so neither Tab nor the terminal takes the keyboard from the sheet.
Answering keeps the quake and the sheet where they are; an answer's failure shows on its row, and the sheet closes once nothing needs you.
While the quake cannot use its server, as while a [local shell](#without-a-server) stands in, the pill and the sheet hide and the jump does nothing.

Ctrl+Shift+Space jumps to the agent that has needed you longest, showing its session in the quake, adding it first when the quake lacks it.
Pressing it while that agent's session shows, whether the jump, Enter in the sheet, or a tab click showed it, moves the agent to the back of the line and shows the next one; the agent keeps its place at the back, for as long as the quake runs, until what it waits on changes.
The quake answers the chord as a fixed key in its window, and [Mimux Shell's](#mimux-shell) waiting-agent shortcut delivers it from anywhere on GNOME; a jump from a hidden quake lands on the longest-waiting agent without moving any to the back.
Summoning the quake with its toggle keeps showing where it was.
[The inbox model](../../crates/mimux-gui/src/window_shell/agents/inbox.rs), [the jump order](../../crates/mimux-gui/src/window_shell/agents/jumps.rs), [the sheet](../../crates/mimux-gui/src/agents_inbox_sheet.rs), and [its keys](../../crates/mimux-gui/src/inbox_keys.rs) own these rules.

## Startup projects

`startup_projects` under `[quake]` in Mimux's `config.toml` lists the projects the quake opens a session in first at launch, in order, [up to a limit](../../crates/mimux-models/src/quake.rs).
An entry names a project by its ID, in any case, or else by its name, ignoring case.
For each active project it names, the quake opens a scratch session of its own on this machine, named as its other scratch sessions are, rather than the project's own session, which the session window and the phone show.
It remembers which session it started for each project as soon as the session starts and opens that session again at later launches and attempts while this machine runs it, so relaunching, or a launch the server stops answering partway through, starts no more shells; once that session ended, as when you kill it, the next launch starts a new one in the project's folder.
Its tab and its row in the session list show it as a scratch session, under its session name, so `new_tab` on it starts another scratch session in the home directory.
It skips an entry that names a paused project, no project, or a name more than one project goes by, and writes why in `quake.log`; an ID names one of the projects sharing a name.
A startup project's tab that you closed opens again at the next launch.

```toml
[quake]
startup_projects = ["work", "notes"]
```

The quake reads the list once, when it starts, so a change applies after `mimux-gui quake stop` and the next launch.
An invalid list opens no startup project, and the quake names it over the terminal.
[Resolving the entries](../../crates/mimux-application/src/ghostty/resolve_quake_startup_projects.rs), [reading the list](../../crates/mimux-client/src/local_server/quake.rs), and [opening their sessions](../../crates/mimux-gui/src/quake/startup.rs) own these rules.

## Docking

These keys under `[quake]` in Mimux's `config.toml` set where the quake docks; each absent key keeps its default, shown here:

```toml
[quake]
edge = "right"        # top, right, bottom, or left
width_percent = 40    # of the monitor's work area
height_percent = 100
monitor = "primary"   # primary, pointer, or focus
autohide = false
```

A top or bottom edge defaults to the whole width and 40 percent of the height instead.
The quake reads them at launch, as it reads its startup projects; an invalid value docks it by default, and `quake.log` names the key.
[Reading them](../../crates/mimux-client/src/local_server/quake/placement.rs) owns their bounds.

- **Monitor.** A hidden quake shows on the primary monitor, the pointer's, or the one whose window has focus; a quake that shows stays on its monitor.
- **Size.** Drag the quake's inner edge, or resize it as any window, and it remembers that size for the monitor, by its connector such as `DP-1`, in `gui/<port>/quake-sizes.json`, and docks at it there afterwards; [the dock](../../crates/mimux-gui/src/quake/dock.rs) owns how many monitors it remembers.
- **Autohide.** With `autohide` on, the quake hides a moment after focus moves to another window on its monitor, but not to one of its own dialogs or windows, a clipboard helper, or Clawd, and not while a pointer button is held, since a drag may drop files on it; it hides once the button is released elsewhere.
  Ghostty's `toggle_window_float_on_top` keybinding pins the quake, which keeps it above other windows and stops autohide from hiding it, and unpins it again; GNOME shows Quake pinned or Quake unpinned.

## Mimux Shell

Mimux Shell, the GNOME Shell extension in [`gnome-shell/`](../../gnome-shell), docks, shows, and hides the quake on X11 and Wayland, and places the session, quake, and Ask windows' [copies](input.md#input) on the clipboard:

- **Toggle shortcut**, Ctrl+Space by default: starts the quake when none runs, slides a hidden one in from its edge and gives it focus, focuses one that shows without focus, and hides one that has focus, so holding Ctrl and tapping Space shows and hides the quake in turn.
- **Waiting-agent shortcut**, Ctrl+Shift+Space by default: shows the quake as the toggle does, never hiding it, and [jumps](#needs-you-inbox) to the agent that waited longest, as the same chord does inside the quake.
- **Docking.** It docks each quake window of any port, whoever launched it, once the quake names the window as its own, so dialogs stay ordinary windows. It keeps the quake on every workspace and out of the taskbar, the overview, and Alt+Tab, and draws a soft shadow along its inner edge.
- **Motion.** Showing slides the quake in from its edge, hiding slides it out and minimizes it without GNOME's minimize animation, and either reverses the other midway; with GNOME's animations off, both are instant.
- **Top bar.** While agents in the quake's [needs-you inbox](#needs-you-inbox) need you, a dot and their count sit in the top bar, amber while any waits and coral once only failed turns remain; app items are not counted. Its menu lists each agent's session, its host when it runs on another, and what it asks, in the inbox's order; clicking one opens its session in the session window, as [`mimux-gui open`](launch.md) does, which shows a session outside every project in the quake instead, and right-clicking one shows the quake on that session. It hides while nothing needs you, unless `indicator-always-visible` is on.
- **Notifications.** Each wait of an agent posts one GNOME notification naming the agent, its session and host, and what it asks: Allow once, Deny, and Open for a permission, Retry and Open for a failed turn, and Open for a question, which only the quake or the session answers. Once an answer was typed into a wait's dialog, which stays open, its menu row says so and that its terminal finishes it, and its notification, without popping up again, says the same and keeps only Open. Allow once, Deny, and Retry answer as the inbox does, without showing a window; Open, or clicking the notification, opens the agent's session as clicking its top bar row does, and right-clicking the notification, as a banner or in GNOME's notification list, shows the quake on that session and dismisses it. A wait notifies whichever window shows its session, and its notification leaves once the wait ends, answered from the quake, the phone, the CLI, or the session itself. When the quake refuses an answer, as for a wait that changed meanwhile, a Couldn't answer notification names the session, and the wait notifies again when the quake next lists it. While the quake runs without its server or restarts, notifications stay as they are, and a wait already notified does not notify again once it is back.
- **Nothing on its own.** The top bar and notifications raise no window and take no focus until you click an entry, a notification, or Open.
- **Starting.** A few seconds after login, and whenever the quake exits, as after `mimux-gui quake stop` or `just update`, it starts the quake in the background, hidden, through its entry's `mimux-gui quake --background`, which leaves a running quake as it is and starts hidden [without the server](#without-a-server) too. It waits for a slow start rather than stopping it, retries failed starts less and less often, and after many in a row waits for the next toggle, which starts the quake shown. A few seconds after login it also starts the [Ask window](ask.md#ask-window) minimized, through its entry's `mimux-gui ask --background`, when that entry offers it. It keeps a minimized Ask window out of the dash, the overview, and Alt+Tab, and lists it while it shows.

Its shortcuts, whether the top bar keeps its count while nothing needs you, and the port of the quake they summon, when quakes of several ports have entries, are settings of its own:

```sh
gsettings --schemadir ~/.local/share/gnome-shell/extensions/mimux-shell@mimux.github.io/schemas \
  set org.gnome.shell.extensions.mimux-shell toggle-shortcut "['<Control>space']"
```

Scripts toggle, show, or hide the quake through the extension on the session bus, as `mimux-gui quake` does:

```sh
gdbus call --session --dest org.gnome.Shell --object-path /io/github/mimux/Shell \
  --method io.github.mimux.Shell1.Toggle {}
```

To set it up on a box:

1. [`just install`](../platform-installation.md#installing) on a machine with GNOME Shell, or `just install gnome-shell`, installs it into `~/.local/share/gnome-shell/extensions/` and says whether the running GNOME Shell loaded this build.
2. Replace `quake-terminal` with it, then log out and back in, since GNOME Shell loads extension code at login:

   ```sh
   gnome-extensions disable quake-terminal@diegodario88.github.io
   gnome-extensions enable mimux-shell@mimux.github.io
   ```

3. After a later install reports that GNOME Shell keeps running an older build, log out and back in to load the new one.

To go back, disable `mimux-shell@mimux.github.io` and enable `quake-terminal@diegodario88.github.io` again; its settings stay as they were.
[The extension's guide](../agents/gnome-shell.md) owns its contract with the quake and its checks, and [the attention policy](../../gnome-shell/mimux-shell@mimux.github.io/policy/attention.js) the top bar's and notifications' rules.

While Mimux Shell shows the quake's waiting agents, the quake also tells its server whether you sit at the desk, so the phone's [Web Push for a waiting agent waits](../terminal-notifications.md#desk-first) while these alert you.

## Without Mimux Shell

Mimux Shell runs only in GNOME Shell, so on other desktops, and on GNOME while it is not installed or enabled, the quake is an ordinary window: it does not dock to its edge, slide, or hide on its own, the toggle and waiting-agent shortcuts do not exist, and waiting agents show in its [needs-you pill](#needs-you-inbox) but in no top bar or notification.
The quake asks GNOME Shell whether Mimux Shell runs when it first shows in a launch, and when Mimux Shell does not show it on a later summon.
When none answers, it says what it lacks, once a launch, over its terminal for [a while](../../crates/mimux-gui/src/shell_absence.rs) and in `quake.log` with the reason the question failed.
A Mimux Shell that answers but did not show the quake, as one past its call timeout does, brings no such notice.
Its [application id](#quake-window) still names its role, so a compositor's window rules can float, size, or place it.

### Keybindings on other desktops

Bind keys to `mimux-gui quake`, which starts the quake or raises the running one, and to `mimux-gui ask toggle`, which shows and hides the [Ask window](ask.md#ask-window).
A compositor that starts commands without your login shell's `PATH` needs the full path of `mimux-gui` where it was [installed](../platform-installation.md#installing).

Hyprland, in `~/.config/hypr/hyprland.conf`:

```ini
bind = CTRL, SPACE, exec, mimux-gui quake
bind = SUPER, A, exec, mimux-gui ask toggle
```

Sway, in `~/.config/sway/config`:

```text
bindsym Ctrl+space exec mimux-gui quake
bindsym Mod4+a exec mimux-gui ask toggle
```

KDE Plasma: in System Settings, Keyboard, Shortcuts, choose Add New, then Command or Script, enter `mimux-gui quake`, and assign its shortcut; add `mimux-gui ask toggle` the same way.
