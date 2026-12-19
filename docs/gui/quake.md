# Quake window

The quake window is a drop-down terminal docked to a screen edge, the right one unless [configured](#docking).
The quake runs in a separate process with application ID `io.github.mimux.Gui.Quake.p<port>`, its own launcher entry, and its own log. GNOME places, raises, and tracks it separately from the session window. The [window role definitions](../../crates/mimux-gui/src/window_role.rs) list the names.
On Wayland, GNOME 46 blocks apps from positioning their own windows or binding global shortcuts. GNOME 49 and 50 remove the X11 sessions where apps could do both. The [Mimux Shell](#mimux-shell) extension docks, shows, and hides the quake.
The quake decides where it docks, and asks the extension to show it whenever it is raised, as by `mimux-gui quake`.
The quake uses the same server as the session window, starts and stays up [without it](#without-a-server), and takes no `--profile`.

The quake keeps its own server-backed sessions, independent of every profile's saved tabs and of the session window, and remembers them, the one it showed last, and the session it started for each [startup project](#startup-projects) in `gui/<port>/quake.json`.
At launch it opens a session for each of its startup projects, then restores those still running, including those on a host whose latest listing is pending or failed, whose tabs wait for the host.
It opens their tabs before its window maps, starting the terminal of the session it shows first, so they attach while the window and its renderer start.
The quake selects the last session it showed if it is still available. Otherwise it selects the first startup project's session. When there are no sessions, it starts a scratch session in the local home directory, using the first available name in the sequence `quake`, `quake-1`, `quake-2`, and so on.
Its sessions are grouped by machine: this machine's first, then each configured host's in configuration order.
A session leaves the quake when the user closes it, kills it, or it ends on its machine.
When its terminal stops while its machine still runs it, such as after its client detached or an attach failed, its tab stays, shows why it stopped, and offers Reopen, which attaches it again; the session leaves once its machine's listing shows it ended.
The session window routes running sessions outside any project to the quake. This includes [resumed agent threads](agents.md#agents-panel) and sessions requested by an Agents row, `mimux-gui open`, or Mimo. It calls `mimux-gui quake open` through the quake's launcher entry with an activation token. A running quake adds the session and comes forward. Otherwise the quake starts with that session and the extension docks and slides it in.

The terminal runs to the window's top and side edges, without a title bar, frame, or shadow, above a tab row along the bottom edge.
The quake uses the same [tab row](tabs.md#sessions-and-profiles) as the session window. Tabs show project icons, session names, program titles, and monograms for remote hosts. They share project underlines, highlight the active tab, and use the same [status marks](tabs.md#sessions-and-profiles) as the session list. Click a tab to show it. Middle-click a tab or use the active tab's close button to remove it from the quake while keeping its session running. Tabs for sleeping or powered-off hosts collapse into a host chip.
A tab's right-click menu opens above it and offers Reopen or Retry now, Edit project… on a project's tab, Close tab, and Kill session, as the session window's does, without a new session or agent sections; its tabs do not drag.
Ctrl+hover and Ctrl+click open [paths in the terminal](input.md#paths-in-the-terminal) on the file viewer card, as in the session window.
When a remote session is active, a thin band in the host's monogram color runs down the quake's inner left edge from the top through the tab row. The [host indicator](../../crates/mimux-gui/src/host_edge.rs) overlays the terminal without reducing its columns. It disappears when you switch to a local tab or when no tab is active.
A failed request or a lost server connection is named in a notice over the terminal's bottom left corner, just above the row, so the tabs keep their width.
While the quake runs, its tabs on other hosts stay attached when it is hidden, so summoning it shows them at once rather than reattaching; their programs' output keeps crossing the network meanwhile, and a tab that loses its host reattaches while hidden.
A hidden quake shows no session: its tabs collect marks and their sessions' Web Push notifications go out as if no window showed them, until it shows them again.

The new-tab button and the `toggle_command_palette` [keybinding](input.md#keybindings) (Ctrl+Shift+P by default) toggle the session list at the bottom right of the terminal. The list has keyboard focus until it closes. Clicking a tab closes it.
The list keeps one width whichever row is selected, and grows up the terminal until a strip of the terminal is left above it, then scrolls, keeping the selected row in view.
`new_tab` (Ctrl+Shift+T) opens a session after the active tab on the same machine. For a project tab, it starts the next free numbered session for that project. Otherwise, as with Ghostty's `tab-inherit-working-directory`, it starts a scratch session in the directory of the active pane, including the scratch companion if Alt+w brought it forward. With no active tab, it opens the session list.
The scratch session starts in the home folder there instead when that setting is off, when the machine's server names no folder for the pane, and when the folder is gone, as a deleted worktree's is though the multiplexer still reports it; a host that predates starting sessions in a folder refuses the new session and says so rather than starting it in the home folder.
A project's next free numbered session is the lowest `<session>-N` that its machine does not run and that no active project takes as its own session name, started in the project's folder there.
The list starts with a Projects section. It offers New shell in ‹project› for each project in profile order. Left and Right cycle between this machine and configured hosts whose last listing succeeded. The quake remembers the selected machine for each project until it exits. Enter starts the next free numbered session and places it after that machine's other sessions.
On one of the quake's session rows, Left and Right move the row's host marker along the same machines, and Enter then goes there in a new tab, leaving the row's tab in place: for a session in a project, to the quake's tab of that project there, or else to the project's own session there, attached when the machine's latest listing runs it and otherwise started in the project's folder there; for a session outside every project, to a new scratch session there.
The marker returns to the session's own machine once the selection leaves the row or the list closes.
The list opens with the current session selected. Below the project rows, it groups the quake's sessions by machine and numbers them for the digit shortcuts. Each session shows its project icon and name, omitting the project name if it repeats the session name. A sleeping or powered-off host gets one row in place of its hidden tabs. Enter on that row opens its tabs in the [session palette](palette.md#session-palette)'s Hosts page. The list also offers running sessions outside projects that are not already in the quake, excluding companions such as `scratch-<name>`. Enter attaches the selected session. You can start a new session on this machine or on a configured host whose latest listing answered. Attach a running session opens the [session palette](palette.md#session-palette) over the quake.
Opening the list asks the server for fresh host listings and reads every machine's sessions again, so its rows change as hosts answer.
That palette lists every active project's sessions alike, and opening one adds it to the quake without saving a profile tab or changing the profile; its Profiles page chooses which profile's projects come first, starting from the one the session window remembers.
Use Up and Down or `k` and `j` to move, Enter to run the selected action, and 1 through 9 to show a numbered session. Delete closes the tab and keeps the session running. Ctrl+Delete or Ctrl+K asks before killing the session on its machine. Enter confirms the kill and Esc cancels it. After either action, selection moves to the next session or to the previous one if there is no next session. Esc or a click outside closes the list. Window keybindings such as `goto_tab`, `next_tab`, and `close_tab` still act on quake sessions.
Each row's host marker, what Enter does, and its digit line up in columns, and rows under their machine's header name no host.
While the quake holds no tab, neither a session nor a [local shell](#without-a-server), the list stays open and the empty terminal says how to start or attach one.
The [quake controller](../../crates/mimux-gui/src/quake.rs) updates the [session list model](../../crates/mimux-gui/src/quake/list.rs) from the server. The [list overlay](../../crates/mimux-gui/src/quake_overlay.rs) draws it, and the [session list key map](../../crates/mimux-gui/src/quake_keys.rs) defines its shortcuts.

## Without a server

The quake starts whether or not its server answers, from a launcher, `mimux-gui quake`, or [Mimux Shell](#mimux-shell)'s hidden start alike, and keeps running while the server is away.
When the server is unreachable, the [lost-server panel](tabs.md#closing-tabs-and-the-window) replaces the quake's list and tab cards. It offers Retry now, Start server, Local shell, and Details for the error. The [server connection](../../crates/mimux-gui/src/desktop/server_updates.rs) retries at increasing intervals up to its limit, until the server answers or [refuses the quake](launch.md#launch). When it answers, the quake restores its sessions as it does at launch.
A quake that loses its server later shows the same panel.

Nothing opens on its own: Local shell, or `new_tab` or the + button while the quake cannot use its server, opens a local shell tab and shows it, and the panel steps aside while one shows; the header still names what is wrong with the server, and the quake's list stays away until the server answers.
A local shell runs your shell, as `SHELL` names it or else your account, in your home directory, on this machine, without the variables that mark the session the quake was started from, such as a tmux pane's or a coding agent's.
It runs outside the Mimux server, so the phone and the other windows do not see it, and `quake.json` does not keep it.
Its tab follows the quake's session tabs and reads as local: a computer glyph and Local shell, with no project or host monogram, and a tooltip saying it runs on this computer, outside the Mimux server and the phone.
Files dropped on it are refused, saying uploads go through the server, and it offers no path peeks or agent marks.
It stays until you close it or its shell exits, including after the server answers again, when the quake's sessions return beside it and it stays shown.
The quake holds [a few local shells](../../crates/mimux-gui/src/window_shell/tabs.rs) at once; asking for another then shows the last.
Until the server first answers, the [Appearance panel](configuration.md#appearance-panel) shows the default choices rather than the saved ones, and its changes fail, saying why.
The [local shell controller](../../crates/mimux-gui/src/window_shell/local_shell.rs) starts these shells and tracks their tabs until they close or exit.

## Needs-you inbox

The quake follows every Claude Code and Codex agent on this machine and each configured host, their threads' history, and the [local apps'](../apps.md) items, though not usage, and holds what needs you now: agents waiting on a permission or a question, failed turns that the session window's [Agents panel](agents.md#agents-panel) has not closed, and apps' items waiting on you.
A pill at the end of the tab row, before the new-tab button, counts these items. It is amber while anything is waiting, coral when only failed turns remain, and hidden when the inbox is empty.
The pill opens a sheet across the quake over the bottom of the terminal, in the [needs-you zone's](agents.md#agents-panel) order: waits and apps' items oldest first, then failed turns.
The sheet shows the selected agent's last screen lines at the top. Reading them requires no session attachment. Below them, each agent's row shows an amber or coral highlight behind the project icon, the session, the agent's maker and title, the host, the wait time, and the request.

The selected row shows the keys for its available actions. Permission requests offer Allow once and Deny, single-select questions list numbered options, and failed turns offer Retry turn. If a request can be answered only in the session, the row says so. If the [answer was typed](../agents/terminal/agents.md) and the dialog is still open, the options give way to "Answer typed, dialog still open; Enter opens its terminal to finish it".
An app item shows the app name and details. Enter asks the app to show the item, just as clicking it in the Agents panel does.
The sheet holds keyboard focus while open.

- Up and Down or `k` and `j` select an entry.
- A allows once, D denies, 1 through 9 select an option, and R retries the turn.
- S opens a shell on the selected agent's machine in its working directory, as [Open shell in working directory](agents.md#agents-panel) does in the Agents panel. It opens a tab beside the agent's session and closes the sheet. S has no effect on app items or when the working directory is unknown.
- Enter on an agent row opens its session in the quake, following the same selection rules as [clicking its Agents panel row](agents.md#agents-panel), and closes the sheet.
- Esc, clicking the pill, or clicking outside the sheet closes it.

Other keys without Ctrl, Alt, or Super have no effect. Tab leaves focus in the sheet, and plain typing stays out of the terminal.
Answering keeps the quake and the sheet where they are; an answer's failure shows on its row, and the sheet closes once nothing needs you.
While the quake cannot use its server, as while a [local shell](#without-a-server) stands in, the pill and the sheet hide and the jump does nothing.

Ctrl+Shift+Space jumps to the agent that has needed you longest, showing its session in the quake, adding it first when the quake lacks it.
Pressing it while that agent's session shows, whether the jump, Enter in the sheet, or a tab click showed it, moves the agent to the back of the line and shows the next one; the agent keeps its place at the back, for as long as the quake runs, until what it waits on changes.
The quake answers the chord as a fixed key in its window, and [Mimux Shell's](#mimux-shell) waiting-agent shortcut delivers it from anywhere on GNOME; a jump from a hidden quake lands on the longest-waiting agent without moving any to the back.
Summoning the quake with its toggle keeps showing where it was.
The [inbox model](../../crates/mimux-gui/src/window_shell/agents/inbox.rs) builds the rows and the [jump logic](../../crates/mimux-gui/src/window_shell/agents/jumps.rs) cycles through waiting agents. The [inbox view](../../crates/mimux-gui/src/agents_inbox_sheet.rs) draws the sheet, and its [key map](../../crates/mimux-gui/src/inbox_keys.rs) defines the shortcuts.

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
At launch, the quake [reads the list](../../crates/mimux-client/src/local_server/quake.rs), [matches entries to projects](../../crates/mimux-application/src/ghostty/resolve_quake_startup_projects.rs), and [opens their sessions](../../crates/mimux-gui/src/quake/startup.rs).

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
The [placement parser](../../crates/mimux-client/src/local_server/quake/placement.rs) checks the allowed values.

- **Monitor.** A hidden quake shows on the primary monitor, the pointer's, or the one whose window has focus; a quake that shows stays on its monitor.
- **Size.** Drag the quake's inner edge or use the desktop's usual resize controls. The quake saves the size for that monitor in `gui/<port>/quake-sizes.json`, using the monitor connector (such as `DP-1`), and reuses it when docking there. The [docking code](../../crates/mimux-gui/src/quake/dock.rs) limits how many monitors it remembers.
- **Autohide.** With `autohide` on, the quake hides a moment after focus moves to another window on its monitor, but not to one of its own dialogs or windows, a clipboard helper, or Mimo, and not while a pointer button is held, since a drag may drop files on it; it hides once the button is released elsewhere.
  Ghostty's `toggle_window_float_on_top` keybinding pins the quake, which keeps it above other windows and stops autohide from hiding it, and unpins it again; GNOME shows Quake pinned or Quake unpinned.

## Mimux Shell

Mimux Shell, the GNOME Shell extension in [`gnome-shell/`](../../gnome-shell), docks, shows, and hides the quake on X11 and Wayland, and places the session, quake, and Ask windows' [copies](input.md#input) on the clipboard:

- **Toggle shortcut**, Ctrl+Space by default: starts the quake when none runs, slides a hidden one in from its edge and gives it focus, focuses one that shows without focus, and hides one that has focus, so holding Ctrl and tapping Space shows and hides the quake in turn.
- **Waiting-agent shortcut**, Ctrl+Shift+Space by default: shows the quake as the toggle does, never hiding it, and [jumps](#needs-you-inbox) to the agent that waited longest, as the same chord does inside the quake.
- **Docking.** It docks each quake window of any port, whoever launched it, once the quake names the window as its own, so dialogs stay ordinary windows. It keeps the quake on every workspace and out of the taskbar, the overview, and Alt+Tab, and draws a soft shadow along its inner edge.
- **Motion.** Showing slides the quake in from its edge, hiding slides it out and minimizes it without GNOME's minimize animation, and either reverses the other midway; with GNOME's animations off, both are instant.
- **Pending session**, Ctrl+Alt+Space by default, does what left-clicking the top bar does. **Inbox**, Ctrl+Alt+I by default, shows the quake with its [needs-you inbox](#needs-you-inbox) when it has items.
- **Top bar.** The dot counts agents in the inbox, amber while an agent waits and coral when just failures remain. A quieter question mark counts [detected questions in completed turns](agents.md#agents-panel) separately. App items stay in the inbox. With just snoozed entries the indicator shows a clock. It hides when empty unless `indicator-always-visible` is on.
  - Hover to preview the next request without moving focus. Left-click to open it as [`mimux-gui open`](launch.md) does. From a pending tab, this cycles to the next distinct tab and wraps at the end. Live requests come before completed questions. The session window offers [Back and Next](agents.md#return-to-work). Middle-click shows the first pending session in the quake.
  - Right-click for the full menu. Each row shows the project icon, session, remote host, agent, elapsed time and request. Click a row to open its session, or right-click it to open in the quake. Choose an offered answer to respond directly. **Open inbox** shows the quake inbox.
  - In a row’s **…** menu, **Skip** moves the request behind its peers. **Snooze** takes it out of the top bar count and rotation for 5, 15 or 60 minutes. Find it under **Snoozed** and choose **Wake now** to bring it back early. A new request from that agent comes through immediately. These choices apply on this desktop while Mimux Shell runs on this port. Other clients and the quake inbox retain their own order.
- **Notifications.** Live waits normally post a banner naming the session, host and request. Permissions offer Allow once and Deny, failures offer Retry, and Open takes you to the session. Right-click a banner or notification list entry to show its session in the quake and dismiss it. Once an answer was typed into a dialog that stays open, its notification updates in place and offers Open to finish in the terminal.
  - While you use the menu, the focused quake inbox or a focused waiting tab, new requests collect in one quiet summary. When you leave, one remaining request gets its usual actions and several share a banner that opens the inbox. Completed questions have no banner. Snoozing withdraws the request’s notification until it returns.
  - Answering from any client clears the notification. A refused answer names the session and the reason, and the request can notify again. A disconnected or restarting quake leaves notifications in place without repeating them when it returns.
- **Starting.** A few seconds after login, and whenever the quake exits, as after `mimux-gui quake stop` or `just update`, it starts the quake in the background, hidden, through its entry's `mimux-gui quake --background`, which leaves a running quake as it is and starts hidden [without the server](#without-a-server) too. It waits for a slow start rather than stopping it, retries failed starts less and less often, and after many in a row waits for the next toggle, which starts the quake shown. It leaves the [Ask window](ask.md#ask-window) to its first toggle, keeps it out of the dash, the overview, and Alt+Tab while it is minimized, and lists it while it shows.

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
The [extension guide](../agents/gnome-shell.md) describes how Mimux Shell communicates with the quake and how to check it. The [attention policy](../../gnome-shell/mimux-shell@mimux.github.io/policy/attention.js) determines when the top bar and notifications show agent requests.

While Mimux Shell shows the quake's waiting agents, the quake also tells its server whether you sit at the desk, so the phone's [Web Push for a waiting agent waits](../terminal-notifications.md#desk-first) while these alert you.

## Without Mimux Shell

Mimux Shell runs only in GNOME Shell, so on other desktops, and on GNOME while it is not installed or enabled, the quake is an ordinary window: it does not dock to its edge, slide, or hide on its own, the toggle and waiting-agent shortcuts do not exist, and waiting agents show in its [needs-you pill](#needs-you-inbox) but in no top bar or notification.
The quake asks GNOME Shell whether Mimux Shell runs when it first shows in a launch, and when Mimux Shell does not show it on a later summon.
If Mimux Shell does not answer, the quake shows a notice over the terminal for [a short time](../../crates/mimux-gui/src/shell_absence.rs), once per launch. `quake.log` records why the request failed.
A Mimux Shell that answers but did not show the quake, as one past its call timeout does, brings no such notice.
Its [application id](#quake-window) still names its role, so a compositor's window rules can float, size, or place it.

### Keybindings on other desktops

Bind keys to [`mimux-gui pending` and `mimux-gui quake inbox`](launch.md) for the pending session and inbox shortcuts. Bind keys to `mimux-gui quake`, which starts the quake or raises the running one, and to `mimux-gui ask toggle`, which shows and hides the [Ask window](ask.md#ask-window).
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
