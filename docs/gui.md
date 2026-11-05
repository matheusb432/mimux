# mimux-gui

`mimux-gui` is Mimux's native Linux terminal; the MUX-0268 specification, in that pwf task's docs, describes its scope.
On Linux, `just update` installs it beside the CLI.

## Launch

```sh
mimux-gui
mimux-gui open SESSION [--host HOST]
mimux-gui status
mimux-gui stop
```

Launching requires a running local server, as `mimux up` starts it, using the tmux terminal lifecycle and holding at least one profile.
The window connects with the host credential beside the server's database, as CLI commands do.
When the credential is missing, no server answers on the port, the server rejects the credential, the server does not use tmux, it has no profile, or `--profile` names no profile, the launch prints the reason and exits with a failure status before opening a window.
[Local server discovery](../crates/mimux-client/src/local_server.rs) owns the configuration, database, and port selection shared with the CLI.

Before GTK starts, the window keeps GDK from choosing OpenGL ES, which the terminal's OpenGL context cannot share, as Ghostty does; [GDK's environment](../crates/mimux-gui/src/gdk_environment.rs) owns the variable it extends.
A terminal without an OpenGL context or a working renderer shows the error in its place, and the [log](#logs-settings-and-launcher-entries) records it.

`--port` selects another local server, with the CLI's precedence: the flag, `MIMUX_PORT`, `server.port` in Mimux's configuration, then the default.
Each port has one window.
Launching again raises the existing window instead of opening another, forwarding the launcher's activation token, so the shell lets the window take focus.
`--profile NAME` also accepts a profile id; launching again with it switches the running window.

`mimux-gui open SESSION` shows the session named `SESSION` on this machine, or with `--host HOST` on that configured host, in the port's session window, as clicking an [Agents panel](#agents-panel) row does, including how it reports a session it cannot open.
It raises a running window as launching again does; without one, it starts the window as `mimux-gui` does, which shows the session once it has restored its saved tabs, and keeps running as that window.
It takes no `--profile`, and the [quake window](#quake-window) takes no session from it; [the launch](../crates/mimux-gui/src/application.rs) forwards the session to the running window.

`mimux-gui status` reports whether the port's window runs and its process id.
`mimux-gui stop` asks the window to close, waits until it exits, and succeeds when none runs.
Neither opens a display.
`mimux-gui quake`, `mimux-gui quake status`, and `mimux-gui quake stop` do the same for the port's [quake window](#quake-window).

## Sessions and profiles

The window shows the selected profile's saved tabs, the same tabs the phone and other clients open, and follows their changes.
It opens on the session palette and shows the first saved tab once the tabs are restored; with no saved tab, the palette stays.

The window remembers its profile; its first launch uses the server's active profile.
The header's profile selector, after the MUX-0303 detailed list pick in the MUX-0268 specification, lists each profile with its projects' colors and its project and open tab counts, and marks the profile in use with a check and In use.
Up and Down choose a profile, Enter or a click uses it, as `--profile` does, and Esc closes the selector; Edit projects… opens the palette's project editor.
The selector counts the open tabs of the other profiles each time it opens, so their counts appear a moment later; [its rows](../crates/mimux-gui/src/window_shell/profile_selector.rs) own what it lists.
The terminal keeps the keyboard after the profile selector closes and after a tab's close button.
Sessions in both profiles keep their tabs and terminals; only sessions entering or leaving the profile open or close tabs.

Each tab names its session and, depending on the shared tab title setting, the title of the program it shows; the PWA's System settings and `mimux settings terminal-tab-title` change that setting.
A project's tabs follow the tab title in its PWA appearance settings, as the PWA's tabs do: the project's icon in its color before the session's or the project's name, either name alone, or the icon alone.
Neighboring tabs of one project share an underline in the project's color.
A tab on another host ends with the host's monogram: a small rounded square holding its initial, or two letters when another configured host or this machine shares the initial, tinted by the host's place in the configuration, as [host monograms](../crates/mimux-gui/src/window_shell/host_monogram.rs) decide; it turns into a dashed gray outline while the host does not answer, and the tab's tooltip names the host.
A tab carries one mark, after the Tinted tabs pick in round 1 of the MUX-0325 mockups, for whatever in its session most needs you:

- An amber spark, with the whole tab tinted and ringed in amber, while a Claude Code agent there waits on you; it stays while you look at the tab, until the agent is answered.
- A red spark, with a red tint and ring, while an agent's turn there failed, until it is retried or moves on.
- A green check once an agent there finished its turn while nobody looked at the session.
- The dot, for a session without agents whose program rang the bell or asked for attention since it was last shown.

Working agents mark nothing; the tab's tooltip names an agent's mark, and [the shared rule](../crates/mimux-models/src/agents/session_mark.rs) picks it.
Tabs share the row's width equally; a narrow tab first drops its program title, then its host monogram, and only then fades out the end of its name, while its mark, its project icon, and, on the shown tab, the close button keep their room, as [the tab fit](../crates/mimux-gui/src/tab_row/tab_fit.rs) decides.
Only the shown tab has a close button, and the row scrolls once tabs would get less room than the shown tab's close button and mark need.
Click a tab, or press a tab [keybinding](#keybindings), such as Ctrl+Page Up and Ctrl+Page Down or Alt+1 through Alt+9, to switch tabs.
The shown tab draws its terminal as Ghostty 1.3.1 draws a surface: a blinking cursor blinks while the window is active, and an inactive window shows the cursor hollow.

## Session palette

The new-tab buttons and the `new_tab` and `toggle_command_palette` [keybindings](#keybindings), Ctrl+Shift+T and Ctrl+Shift+P by default, open the palette over the shown terminal, which dims behind it and keeps its size.
The palette takes the keyboard while it shows; the terminal takes it back once the palette closes.
It keeps one size while the search narrows its rows, a notice shows, or nothing matches: long names end in an ellipsis, and only a window too short for it shrinks it, its rows then scrolling.
Type part of a session's, project's, or host's name; an exact session name is selected first, then prefixes, other matches in the name, project names, host names, and scattered letters, as [the search ranking](../crates/mimux-models/src/terminal_catalog/search.rs) orders them.
Sessions lists sessions with a tab or a running multiplexer session; Start new lists sessions Enter would start, such as a project's lowest numbered session that neither runs nor has a tab.
Each row shows its project's icon in the project's color, as the PWA's picker does, with a question mark for an icon the catalog lacks; then its host's monogram and name, this machine's in gray under its host name, and what Enter does: Switch to tab, Reattach a stopped tab, Attach a running session, Start session, or Start on another host.
Each project offers a session on one reachable configured host; Left and Right, or the arrows around its host, move the offer between reachable hosts, and the window remembers the choice for the project.
The Hosts command opens each configured host's connection status, last seen, Retry action, and expandable diagnostics. Searching a host's full name also reveals it while it is offline. Offline hosts stay out of ordinary creation offers and unsaved session suggestions; open remote tabs remain available. [Sessions on other hosts](connections.md#sessions-on-other-hosts) describes discovery and outage behavior shared with the PWA.
Active projects outside the profile follow its members, dimmed and marked outside this profile; Enter adds the project to the profile and opens the session.
Ctrl+Delete or Ctrl+K asks inline before killing a running session, on this machine or through its host's Mimux; Enter or Kill session confirms and Esc keeps it.
Delete, or the row's close button, closes the session's tab and keeps the session.
Esc closes the confirmation, then clears the search, then closes the palette, which stays while no session tab can take its place.
A click runs a row's Enter action, and a click outside the palette acts as Esc.
F5 asks the server for fresh host listings and says so; rows change as hosts answer.
Changes run one at a time; searching and moving stay available meanwhile.

Tab switches to Profiles, where Enter uses the highlighted profile and returns to its sessions.
Right, or the row's edit button, opens the profile's projects: its members in order, then active projects outside it, filtered by name, ID, or path.
Enter adds or removes the highlighted project, Shift+Up and Shift+Down reorder members, and Ctrl+S saves them for every client, as the PWA's project manager does.
A save fails when another client changed the members since the editor read them; the editor then reads them again and keeps its changes, so saving again replaces that change.
Esc clears the filter, then leaves the editor and discards unsaved changes.
[The palette keys](../crates/mimux-gui/src/palette_keys.rs) are fixed, since Ghostty has no keybinding actions for them; window keybindings, such as switching tabs, still act while the palette shows.

Upload files…, beside Settings and Appearance, hides the palette and asks for files in a dialog for the tab behind it, which receives them as [dropped files](#uploading-files) do; its row says where they go, or why that tab takes none.
Settings opens the session window's [Settings tab](#settings), and Appearance shows or hides the [Appearance panel](#appearance-panel).

## Input

The shown tab takes the keyboard, the mouse, and the clipboard as a Ghostty 1.3.1 surface does, with the configured `copy-on-select`, `click-repeat-interval`, `mouse-scroll-multiplier`, `clipboard-paste-protection`, and `mouse-shift-capture` and Ghostty's defaults for the input settings the window does not read; [terminal input](../crates/mimux-gui/src/tab_terminal/user_input.rs) lists them.
Keys reach the program in the encoding it asked for: legacy sequences, xterm's modifyOtherKeys form for keys such as Shift+Enter, or the kitty keyboard protocol.
Every key passes through the GTK input method first, so dead keys, compose sequences, Ctrl+Shift+U code points, and input method editors work; text being composed shows underlined at the cursor in place of the cursor.
Typing clears the selection and returns the view to the bottom, and output that rewrites the selected text, as `clear` does, drops the selection.

When the program tracks the mouse, as tmux with `mouse on` does, clicks, drags, and the wheel go to the program; holding Shift selects text over it instead, unless `mouse-shift-capture` sends Shift-modified clicks to the program.
As in Ghostty, `false` and `true` choose for programs that do not ask through XTSHIFTESCAPE, and `never` and `always` ignore what they ask.
Otherwise a drag selects cells, a double click selects a word, a triple click selects a line, or the command's output with Ctrl or Super held, and holding Ctrl or Super with Alt drags a rectangle.
Dragging past the top or bottom edge scrolls the selection along.
A finished selection is copied as `copy-on-select` asks, to the primary selection by default, which a middle click pastes, and Shift+click extends it.
The wheel scrolls back through the output, or sends arrow keys to a program on the alternate screen, such as a pager.

Pastes reach programs that enable bracketed paste framed as pastes.
A paste that could run commands on its own, text with a line break for a program without bracketed paste, asks for confirmation first unless `clipboard-paste-protection` is `false`.
Programs may replace the clipboard or the primary selection (OSC 52); they cannot read them.
Programs that ask for focus reports learn when the window or tab gains and loses focus.
Ctrl+Shift+C copies a selection and Ctrl+Shift+V pastes, as Ghostty's default keybindings do; right clicks show no menu.

## Keybindings

Keys the input method lets through meet Ghostty 1.3.1's keybindings before the program: Ghostty's default Linux bindings with the configuration's `keybind` entries applied as Ghostty applies them, including `unbind`, `clear`, key sequences such as `ctrl+a>n`, key tables, `chain=`, and the `all:`, `global:`, `unconsumed:`, and `performable:` prefixes.
A key no binding claims reaches the program, so tmux receives every key Ghostty passes on, such as its prefix, root-table keys like a scratch popup toggle, and keys a configuration unbinds; a key Ghostty binds does not reach it.
[The keybindings](../crates/mimux-gui/src/keybindings.rs) own the defaults, the matching, and how each action maps onto the window:

- `new_tab` and `toggle_command_palette` open the session palette, or in the quake window its session list; the toggle also closes it.
- `close_tab` and `close_surface` close tabs, as the close button does; `previous_tab`, `next_tab`, `last_tab`, and `goto_tab` switch tabs, and count as performed only when the shown tab changes, so with one tab a `performable:` binding's key reaches the program.
- `copy_to_clipboard` copies the selection as plain text in every format and performs only with a selection, so the default Ctrl+Shift+C, or a `performable:ctrl+c` binding, sends its key otherwise; `paste_from_clipboard` and `paste_from_selection` paste when the clipboard holds text.
- `increase_font_size`, `decrease_font_size`, `reset_font_size`, and `set_font_size` resize the font of every tab in the window.
- `reload_config`, Ctrl+Shift+Comma by default, reloads the [configuration](#configuration).
- `open_config`, Ctrl+Comma by default, opens the [Settings tab](#settings), or selects it when open; the quake window, which has none, toggles its [Appearance panel](#appearance-panel) instead.
- `text:`, `csi:`, and `esc:` write their bytes through the [shared input encoder](../crates/mimux-wire/src/terminal/input.rs); `select_all`, `scroll_to_top`, `scroll_to_bottom`, `scroll_page_up`, `scroll_page_down`, `scroll_page_lines`, `reset`, and `ignore` act on the shown terminal.
- The key table actions and `end_key_sequence` work as in Ghostty, with one key sequence and key table stack per window: a reload clears both, and switching tabs ends a sequence, sending its keys to the tab they were typed in.
- `toggle_fullscreen` and `toggle_maximize` change the window, and `close_window` and `quit` close it.
- `toggle_tab_overview`, which Ghostty binds to no key by default, opens and closes the [Agents panel](#agents-panel); the quake window ignores it.

Other Ghostty actions, such as splits, search, and the inspector, do nothing, and unlike Ghostty a binding made only of them leaves its key to the program as if unbound, so those keys reach tmux.
The log lists the configured ones once on a single line, and notes that `global:` bindings act only while the window has focus.

Plain Enter over a [stopped or disconnected tab's card](#closing-tabs-and-the-window) runs the card's action before the input method and keybindings see it.

## Paths in the terminal

Hold Ctrl over a path in the shown session's output and, once the session's machine confirms it, a soft blue box marks its cells and the pointer turns into a hand, after the Cell highlight pick in round 1 of the MUX-0294 mockups.
The session's machine resolves the path as [terminal path resolution](agents/terminal.md#activity-and-quick-read) describes, so relative paths follow the directory of the tmux pane under the pointer, sessions on configured hosts resolve on that host, and only files the project's quick-read setting allows are marked; folders are marked unless the project turns quick-read off.
Ctrl+click on a marked path opens it and never reaches the terminal; every other Ctrl+click still does.
The quake window marks no paths.

A path opens on a card over the dimmed terminal, after the Centered card pick: a file in the read-only viewer, and a folder as a tree, after the Tree pick, listing its subfolders and the files quick-read allows, folders first.
Clicking a subfolder opens it beneath itself, and clicking a file opens it in the viewer, whose back button and Esc return to the tree.
The viewer shows highlighted text, rendered Markdown or its source, and images; its editor-style tab names the file, and the row below shows its path, kind, and byte length.
Markdown's web links open externally, document anchors scroll within the preview, and relative file links open in the same viewer, following the [shared link rules](agents/files.md#html-and-markdown-previews).
Copy path copies the shown file's or folder's path; Open in app opens it in its default application, for sessions on this machine only.
Unavailable files show their read error, and files without a preview still offer their path.
Esc or the close button closes the card from the tree or from a file opened directly, as does a click outside it; the keyboard returns to the terminal, and showing another tab closes the card.

## Uploading files

Drop files from another application on the shown terminal, in the session window or the quake window, or choose them with the palette's Upload files…; the session the tab shows decides where they go:

- A session in a project uploads them one at a time into the project's current upload folder on the session's own machine, through that host's Mimux for a session on another host, as [the Files guide](agents/files.md#browsing-and-uploads) describes, then pastes their stored paths into that tab.
- A session on this machine outside every project receives the files' own paths at once, without uploading.
- A session on another host outside every project refuses them, since that host has no folder for them.

Paths are pasted shell-escaped and separated by spaces, without a line break, as [any paste](#input), so a path with a line break asks for confirmation first; the terminal that receives them takes the keyboard back when it shows, unless the palette, the quake's session list, or another control holds it.
They reach the tab the files landed on even when another tab shows by the time the upload finishes; a failed file is left out and named in the status.
Only an attached terminal takes them, since a reconnecting one drops input: when the tab closed, stopped, or is reconnecting by then, the status names why and its tooltip lists the stored paths.
Folders, files beyond the upload limit, a stopped tab, too many files at once, and a second upload while one runs are refused, and so are files whose own paths a reconnecting terminal would receive.

While files hover over the terminal, after the Upload feedback pick in the MUX-0268 specification, the terminal dims under a card in the palette's look that counts the files and names the project, its machine, and on this machine the folder they land in; on another host it names only the project and host, since that host resolves its own copy of the project's upload setting; a refused drop turns the card red with the reason.
An upload's progress and then its result show at the tab row's end, before the new-tab button, where the quake also names failed requests, and fade after a few seconds; the tooltip lists each failure.
[Uploads](../crates/mimux-gui/src/window_shell/uploads.rs) own the decisions and texts, and [the desktop's uploads](../crates/mimux-gui/src/desktop/uploads.rs) read the destination and send the files.

## Agents panel

The header stays across the window's full width above the tab row, after round 1 of the MUX-0330 mockups: its Agents button at the left end, then the profile selector and new tab.
Its middle stays empty, since each tab names its session, unless the window lost its server or connection.
The Agents button opens the Agents sidebar along the window's left edge below the header and tab row, listing every Claude Code and Codex agent the server reports on this machine and on each configured host; the MUX-0290 agent status specification, in that pwf task's docs, describes how agents report.
The button counts the agents and [local apps'](apps.md) items that need you, and the `toggle_tab_overview` [keybinding](#keybindings) also opens and closes the sidebar.
The window remembers whether the sidebar is open; the quake window has none.
Drag the divider at the sidebar's right edge to resize it. Closing the sidebar gives the terminal its width back; reopening keeps the sidebar's width, and resizing the window gives the terminal the extra room.
The sidebar opens beside the right-side panel slot, so Agents and the Appearance panel can show at once.

The sidebar sorts agents by what they need from you, after the Lamp pick in MUX-0340, above usage at its foot, as [Claude and Codex usage](#claude-and-codex-usage) describes.
While agents wait on you or failed, a lit shelf opens at the top, headed by how many need you, and shows each one's project icon, session, and time, what it asks, and its answers: a permission's pending call with Allow once and Deny, a single-select question's Answer button, which opens its options beside the row, or a failed turn's error with Retry turn.
Other questions and requests, and every Codex agent's, say to answer in the session.
The shelf also lists what [local apps](apps.md) report waiting on you, such as Heron's rounds waiting for picks, among the waiting agents by how long each has waited and before failed turns: each with its project's icon, title, the app's mark, how long it has waited, and its detail.
Clicking one asks the app to show it in its own window on this computer, raising the window or opening it; if it cannot, the row says why for a few seconds, such as that the app isn't running or that Mimux's server needs a restart.
With nothing waiting the shelf folds away and the sidebar says Nothing needs you.
An answer names the state it answers, so an agent that moved on reports that instead of typing into the dialog; an answer's failure shows on its row for a few seconds.

Below the shelf, working agents show their project's icon, session, and how long their turn has run, then their conversation's title, else their first linked pwf task's.
Rest the pointer on one to unfold what it does now, its task, and its context use; a row says its context use without hovering from [70%](../crates/mimux-gui/src/window_shell/agents.rs).
Done agents fold to one line, most recent first, with how long ago they ended or were stopped.
A row names another host's session by host, and shows a maker's mark only when its maker differs from most agents'.

Clicking a row anywhere but a button shows the session's tab and gives it the keyboard, opening the session as the palette does when the tab is missing or stopped and adding its project to the profile when needed; a session outside every project says it cannot open there, opening the sidebar when it was closed.
Right-click a row to pin its session to the top of its zone, in the order you pinned, or unpin it, or show its task; the window remembers its pins, and a pinned session's row shows while it has an agent.
The task's ID on an unfolded row, or that menu, shows the task's status and body from this machine's pwf, and Open file opens the task file in its default application.
A host whose agents cannot be observed is listed with the reason.
A row that changes zone fades in at its new place while the others glide to make room, and the shelf brightens as it opens; GNOME's reduce-animations setting stills them.
A sidebar that fails while drawing starts over by itself, keeping what it lists; after repeated failures it stops and says to restart `mimux-gui`, with the details in the window's log.
[The panel model](../crates/mimux-gui/src/window_shell/agents.rs) owns the order, answers, pins, and labels, with [the apps' items](../crates/mimux-gui/src/window_shell/agents/app_items.rs) among them, [the panel](../crates/mimux-gui/src/agents_panel.rs) draws it, and [the harness icon](../crates/mimux-gui/src/harness_icon.rs) fills the marks the [shared model](../crates/mimux-models/src/agents/harness_mark.rs) defines.

### Claude and Codex usage

The server keeps each Claude and Codex account's 5-hour and weekly usage on this machine for its clients.
The Agents sidebar shows it pinned at its foot, two accounts to a line: each account's maker's mark and name, or Usage for a lone account, then its fuller window's share tagged `5h` or `wk` and a meter that turns yellow and then orange at [usage thresholds](../crates/mimux-gui/src/agents_panel.rs).
The settings picker's Sidebar choice can show the week's share and meter instead, with the 5-hour share faint before it when the plan has one.
Hover an account for both windows and their resets, or click the foot for a popover with a row per account, each window's meter, share, and time until it resets, or why the account has none; a plan without a 5-hour window reads No limit there.
The foot and its popover share the pet’s per-account [Show, Hide, and Only when current choices](pet.md#usage-widget).
Change them in the [settings picker's](#settings-picker) Usage section or the pet’s **Usage widget** settings; an open Agents sidebar redraws as soon as either saves them, even without a new usage sample, and rereads them on its periodic refresh too.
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
The fetcher reads each listed Claude account's stored login and asks Claude's usage service, which is not a published API; once the login has expired, it asks the account's own `claude`, which renews it.
For a Codex account it asks `codex app-server` under that home for the account's rate limits, as T3 Code does, finding `codex` on the server's `PATH` or where per-user installers put it.
Without a list, the server reads no logins and calls nothing.
Usage stays on its machine and resets with the server.

## Closing tabs and the window

Closing a tab, with its close button, a middle click, or the `close_tab` keybinding, Ctrl+Shift+W by default, removes its saved tab on every client and keeps the session running.
While the window is reconnecting to the server, the saved tab stays and its tab returns once the window reconnects.
When a tab's session exits or detaches, the tab stays, shows why it stopped, and offers Reopen, which attaches the session again or starts it in its project when it is missing; its saved tab stays.
A tab whose connection drops shows that it is disconnected and reattaches on its own; Retry now reattaches at once.
A tab on another host waits to reattach until the server reports that host running again, and while hidden until it is shown.
A tab on another host that stays hidden for [the shared grace period](../crates/mimux-transport/src/pause.rs) detaches, so its output stops crossing the network, and attaches afresh when shown, with its program's current screen and without the scrollback it had.
While the terminal under such a card has the keyboard, Enter runs Reopen or Retry now instead of reaching the terminal; holding Enter runs it once and types nothing until released, Enter with Ctrl, Shift, Alt, or Super keeps its keybindings, and a card that shows the tab connecting offers nothing to run.

When the window loses its server, the header reads Server unreachable beside an amber dot, and a panel over the terminal, after the MUX-0303 status panel pick, replaces the tabs' cards: it counts down to the next attempt, names the machines whose sessions keep running, and shows the error behind Details.
The window tries again after a growing delay, which [the server follower](../crates/mimux-gui/src/desktop/server_updates.rs) bounds, and reattaches every tab once the server answers.
Retry now tries at once; Start server starts the registered Mimux service, as `mimux up` does, then tries at once, or says why it could not, such as a service `mimux setup` never registered.
A host that stops answering while the server does is not a lost server: its tabs show their own cards.
The [quake window](#quake-window) shows the same panel.

Closing the window, `mimux-gui stop`, or losing the server keeps every saved tab and session.
The window closes once its terminals have detached, or after a few seconds.

## Motion

The session palette, the quake's session list, the profile selector, an agent's task and row popovers and its answers' card, and the cards over the terminal, such as a tab's stopped or disconnected card, the drop card, the lost-server panel, the upload status, and the palette's notices and kill confirmation, fade in while rising into place and fade out while sinking back, closing quicker than they open; the scrim behind a card fades with it.
A kill confirmation fades out over the row that returns in its place.
Popovers close at once, since GTK and the compositor dismiss a popup, as on a click outside it, by removing its surface.
A side panel opening the empty slot slides in from the right while it fades in, and the last one closing slides back out before the terminal takes its room back, so the terminal and its session's window resize once each way; a panel replacing another crossfades with it.
The keyboard moves as soon as a surface opens or starts to close, a closing surface takes no clicks, and reopening one while it closes turns it back.
GNOME's reduce animations setting, which GTK reads as `gtk-enable-animations`, shows and hides every surface at once.
[Motion](../crates/mimux-gui/src/motion.rs) owns the timings and the styles that draw them.

Tabs grow into the tab row and shrink out of it over the same timings: a new tab widens from nothing while its neighbors make room and its content fades in once it has some, and a closing tab gives up its clicks, hover, and selected look at once, then fades and narrows away while its neighbors close the gap; a project's underline stretches and shrinks with its tabs.
A tab reopened while it closes, as a stopped session or the Settings tab reopens in a new tab, turns back in place.
Tabs that come or go together, such as a window's restored tabs or a profile switch, and a window's first tabs show at once, as everything does under reduce animations, and the row scrolls along to a newly shown tab while it grows.
[Tab motion](../crates/mimux-gui/src/tab_row/tab_motion.rs) decides where each tab stands and [the strip layout](../crates/mimux-gui/src/tab_row/strip_layout.rs) where it goes.

## Quake window

The quake window is a drop-down terminal docked to the right edge, after the MUX-0269 picks in the MUX-0268 specification.
It is a second window role with its own process, application id `io.github.mimux.Gui.Quake.p<port>`, launcher entry, and log, so GNOME places, raises, and tracks it apart from the session window; [window roles](../crates/mimux-gui/src/window_role.rs) own the names.
GNOME 46 lets no application place its own window or bind a global shortcut, as the [options report](reports/MUX-0268-native-terminal-options.md#upstream-facts) records, so the `quake-terminal` GNOME extension places and toggles it: the extension launches the quake's entry when no quake window runs, docks the window, and hides it by minimizing it.
The quake needs the same running server as the session window and takes no `--profile`.

The quake keeps its own server-backed sessions, independent of every profile's saved tabs and of the session window, and remembers them in `gui/<port>/quake.json`.
At launch it restores those still running and, when none is left, starts a scratch session in the home directory on this machine, named `quake`, then `quake-1`, `quake-2`, and so on.
Its sessions are grouped by machine: this machine's first, then each configured host's in configuration order.
A session leaves the quake when the user closes it or its terminal stops, whether its program exited or its client detached; a session that still runs can be attached again.

The terminal runs to the window's top and side edges, without a title bar, frame, or shadow, above a tab row along the bottom edge, after the bottom tabs pick in the MUX-0268 specification.
The row is the session window's [tab row](#sessions-and-profiles) holding the quake's sessions in order: tabs show project icons, name their sessions and program titles, share project underlines, end with a remote host's monogram, and carry the [marks](#sessions-and-profiles) the main window's tabs do, which the session list's rows show too; a click shows a tab, and the shown tab's close button or a middle click closes it in the quake and keeps it running.
A failed request or a lost server connection is named before the row's new-tab button.

The new-tab button and `toggle_command_palette` [keybinding](#keybindings), Ctrl+Shift+P by default, open and close the session list over the terminal's bottom right corner, and `new_tab`, Ctrl+Shift+T, opens it; the list takes the keyboard while it shows, and clicking a tab closes it.
The list holds the quake's sessions by machine, with their projects' icons and numbered for the digit keys; the `quake` sessions running on any machine that the quake does not show, which Enter attaches; a new session on this machine and on each configured host, where a host that does not answer shows why; and Attach a running session, which opens the [session palette](#session-palette) over the quake.
That palette lists every active project's sessions alike, and opening one adds it to the quake without saving a profile tab or changing the profile; its Profiles page chooses which profile's projects come first, starting from the one the session window remembers.
In the list, Up and Down or `k` and `j` move, Enter runs the row, 1 through 9 show a session, Delete closes the selected session and keeps it running, and Esc closes the list; window keybindings such as `goto_tab`, `next_tab`, and `close_tab` act on the quake's sessions.
While the quake holds no session, the list stays open.
[The quake task](../crates/mimux-gui/src/quake.rs), [its list](../crates/mimux-gui/src/quake/list.rs), and [its keys](../crates/mimux-gui/src/quake_keys.rs) own these rules.

The extension's shortcut hides a quake that has focus, and the application cannot see that key, so pressing the shortcut again while holding its modifier hides the quake instead of opening the session list; use the new-tab button or the keybindings above.

### Pointing quake-terminal at the quake

Do this on each box after `just update` installed a `mimux-gui` with the quake role:

1. Launch the session window, or run `mimux-gui quake` and then `mimux-gui quake stop`, once, so the quake's entry `io.github.mimux.Gui.Quake.p<port>.desktop` exists under `$XDG_DATA_HOME/applications`, where `<port>` is the server's port. The entry stays out of application menus, since only the extension should launch the quake: it tracks only a quake window it launched, so a quake started elsewhere stays unplaced until it closes.
2. Point the extension at the entry. Its preferences list only applications shown in menus, so set the key directly; the schema ships inside the extension:

   ```sh
   gsettings --schemadir ~/.local/share/gnome-shell/extensions/quake-terminal@diegodario88.github.io/schemas \
     set org.gnome.shell.extensions.quake-terminal terminal-id 'io.github.mimux.Gui.Quake.p<port>.desktop'
   ```

3. Keep the right-edge placement, `horizontal-alignment` 1, which the extension calls Right, with `horizontal-size` and `vertical-size` as before, and leave `launch-args-map` without an entry for the quake's id, since its entry already starts the quake.
4. Close a quake window the extension still tracks, such as a system Ghostty quake, so its next toggle launches the new entry.

## Configuration

The window reads the ordinary Ghostty configuration when it starts, so system Ghostty windows and mimux-gui share one set of files.
It loads `config` and then `config.ghostty` from `$XDG_CONFIG_HOME/ghostty`, their `config-file` includes, and the selected theme from that directory's `themes` or the `themes` of the Ghostty installation on `PATH` (or `GHOSTTY_RESOURCES_DIR`).
The window always uses a dark style, so a `light:…,dark:…` theme uses its dark theme.
[The configuration models](../crates/mimux-models/src/ghostty/config.rs) list the supported keys.
The log warns, with file and line, about keys Ghostty 1.3.1 does not know, invalid values, and unreadable files, and names on one line the Ghostty settings the window does not apply, so a full Ghostty configuration does not bury real problems.

The window reloads the configuration once its files stop changing for a moment, and on the `reload_config` keybinding.
It watches every file it read or looked for, including missing default files, optional includes, theme files, and custom shaders, so creating or editing any of them reloads.
A reload applies fonts, colors, the palette, padding, the cursor, background opacity, custom shaders, keybindings, input settings, and the image storage limit to every tab and to tabs opened later, as Ghostty's reload does: programs keep colors they set themselves, a font size a keybinding chose stays, and a key sequence or key table in progress ends.
A reload whose font does not load keeps the previous configuration.
[Configuration reloading](../crates/mimux-gui/src/config_reload.rs) owns the watching.

Fonts and padding follow Ghostty 1.3.1's GTK scaling: the display's scale factor times the desktop's text scaling sets the resolution, so each surface measures its font at its own scale.
Without `font-family`, an installed JetBrains Mono, the face Ghostty builds in, renders text, and fontconfig's monospace family stands in when it is missing.
As in Ghostty, `font-style` and its `-bold`, `-italic`, and `-bold-italic` forms pick a named style of the configured families, or with `false` draw that style in the regular faces, and `freetype-load-flags` sets FreeType's hinting.
Nerd Font icons and emoji come from the Symbols Nerd Font, Noto Color Emoji, and Noto Emoji fonts built into the window, as in Ghostty, so they need no installed fonts; [their provenance](../crates/mimux-terminal-renderer/fonts/PROVENANCE) records sources and licenses.
Box-drawing, block, braille, Powerline, and legacy computing characters, underlines, and cursors are drawn to fit the cell rather than taken from a font, as Ghostty draws them.
Every tab starts with the configured colors, palette, and cursor; programs may override them, and resetting the terminal restores them.
Programs show images through the kitty graphics protocol, as `kitten icat` and yazi do, including Unicode placeholder images that scroll with tmux's grid, and animated images play.
Images arrive only inline: a session runs on the server or another host, so the window refuses file, temporary-file, and shared-memory transmissions, whose paths name files on that machine.
Each image draws beneath the cell backgrounds, between them and the text, or above the text by its z-index, as in Ghostty 1.4.0, whose layout the pinned engine computes.
`image-storage-limit` caps the image bytes each screen keeps, and a tab holds GPU textures only for the images its last drawn frame showed, until it closes.
With `background-opacity` below 1, the window drops its own background, as Ghostty's windows do, so a compositor shows the desktop through the terminal and the empty page.

### Settings

The session window's Settings tab runs the [settings picker](#settings-picker), `mimux ghostty settings --section appearance`, on a pseudo-terminal, with the window's port and Mimux configuration.
Ctrl+Comma, Ghostty's `open_config` binding, or the palette's Settings command opens it after the session tabs, or selects it when open; it is never saved, and the desktop's tab changes leave it alone.
Quitting the picker closes the tab, and closing the tab ends the picker; a picker that fails to start or exits with an error leaves the tab stopped, with its output and Reopen.
[The settings program](../crates/mimux-gui/src/window_shell/settings_program.rs) finds `mimux` beside `mimux-gui`, then on `PATH`.

### Settings picker

`mimux ghostty settings` opens the picker in any terminal; `--section profiles`, `--section appearance`, or `--section usage` opens it on that section.
It reaches the session window through [the settings bus](../crates/mimux-gui/src/desktop_bus.rs), which the window serves on the session bus unless another process already owns its name, and changes server-owned resources, such as profile membership, through the server as the PWA does.
When mimux-gui is not running, the picker offers to open it and connects once the window answers, including a window started elsewhere; [the launcher](../crates/mimux-cli/src/ghostty/gui.rs) finds `mimux-gui` beside `mimux`, then on `PATH`.
Search, navigation, and resizing remain available while a request is pending.
Changes run one at a time; quitting waits for a change already being applied.

The picker opens on Sessions with its search focused.
Each project lists its main session, its numbered sessions that run or have a tab, such as `mimux-4`, and the lowest number neither uses, which Enter starts.
Type part of a session's name, or of its project's name, and press Enter to open the highlighted result; an exact name always ranks first, as the [shared search](../crates/mimux-models/src/terminal_catalog/search.rs) ranks it for the palette too.
The highlighted row shows what Enter does: switch to an open tab, attach a running session, or start one that is not running.
Active projects outside the window's profile follow its members, dimmed and marked `outside profile`; Enter adds their project to the profile and opens the chosen session.
Ctrl+K kills the highlighted running session after a confirmation; Delete closes its tab and keeps the session.
Esc closes the confirmation, then clears the search, then quits.

In Sessions, typed characters and Backspace edit the search, so only keys with Ctrl or Alt, arrows, and other named keys run commands there.
Moving up from the first row selects the tab row, where Left and Right switch between Sessions, Profiles, Appearance, and Usage and Down returns to the section.
Tab and Shift+Tab switch sections anywhere; in Profiles, Appearance, and Usage, 1, 2, 3, and 4 do too.
Footer actions respond to clicks, a click on the selected row performs its Enter action, the row's ✕ closes a tab, and the mouse wheel moves the selection.

In Profiles, Space activates the highlighted profile and returns to its sessions.
Enter, P, Right, or a click on `projects ›` opens the highlighted profile's projects: its members in order, then the active projects outside it, filtered by name, ID, or path.
Enter or the row's + and ✕ adds or removes the highlighted project, and Shift+Up and Shift+Down reorder it.
Ctrl+S saves the membership for every client, as the PWA's project manager does, and the window's sessions follow.
Esc clears the filter, then closes the editor and discards unsaved changes.
A save fails when another client changed the profile's projects after the editor read them; saving again replaces that change.

Appearance holds font, size, theme, padding, opacity, a shader stack, shader animation, and the tab title.
Each value comes from the Ghostty configuration until you change it.
Arrow keys or the row's ◀ and ▶ preview changes after a short debounce; Backspace or a click on `custom ↺` returns a value to the Ghostty configuration.
Ctrl+S saves; R reverts.
Closing the picker reverts unsaved changes, and the preview of a picker that exits without reverting ends.
Tab title applies immediately and has no draft: it is the server's shared tab title setting.

Usage leads with Sidebar, which picks whether the Agents sidebar shows each account's fuller window or its week with the 5-hour share beside it, as [Claude and Codex usage](#claude-and-codex-usage) describes.
It then lists each Claude or Codex account the server tracks, with whether the pet's usage widget and the Agents sidebar show it now and whether it has a current sample.
Arrow keys, Enter, or the row's ◀ and ▶ cycle its choice, an account's being [Show, Hide, or Only when current](pet.md#usage-widget); each saves at once, whether or not the pet runs, without touching the other choices or the pet's other widget settings.
The list follows the server's usage stream and keeps the last accounts while it reconnects; choices saved from the pet's settings appear within a second.

Enter or an arrow on Shaders opens the stack editor.
Left and Right move between roles, Up and Down browse the role's shaders, and Space selects one.
Trail, landscape, typing, and cursor roles hold one shader each and preview the highlighted shader live; overlays compose and apply once selected.
A cursor preview moves the terminal cursor so cursor shaders have motion to draw.
The selected stack joins the appearance draft and previews with it; Enter and Esc return to Appearance and keep the selected stack.

The `[ghostty.settings.keys]` table in Mimux's `config.toml` rebinds picker keys.
Each entry names a picker command and replaces its default keys with one key or a list, such as `save = ["ctrl+s", "f2"]`; an empty list unbinds the command.
[The keymap](../crates/mimux-cli/src/ghostty/ui/keymap.rs) owns command names, default keys, and key syntax.
The picker refuses to start when one key reaches two commands on the same screen.
Ctrl+C always quits.

### Appearance panel

The palette's Appearance command shows or hides the Appearance panel beside the live terminal in the main or quake window; in the quake window, Ctrl+Comma toggles it too.
It opens in the main window's right-side panel slot, while the Agents sidebar stays open beside it.
Closing the slot restores the terminal's full width.

[The grouped editor](../crates/mimux-gui/src/appearance_panel_widget.rs) has Text, Colors, Window, Effects, and Tabs groups.
Font and Theme expand into searchable full lists, themes carry color swatches, and the shader stack lists shaders in execution order with their catalog role and a remove action.
Add shader offers the shared catalog; choosing an exclusive role replaces that role's shader.
A `custom ↺` chip returns a field to the user's Ghostty value, and an amber bar marks an unsaved row.

Font, size, theme, padding, opacity, shader stack, and animation form one draft, previewed after a short debounce.
Save or Ctrl+S keeps all draft values; Revert drops them.
Esc collapses an expanded list, then closes the panel.
Closing or replacing the panel reverts its draft and returns the keyboard to the terminal or the open session palette.
Expanding Font or Theme focuses its search once; later preview and choice-list updates preserve focus the user moved elsewhere.
Tab reaches the native controls, which keep their ordinary keys; Ctrl+S and Esc remain panel shortcuts.
Errors appear in the panel.
Tab title mode applies immediately through the server's shared setting.

### Saved appearance

Saved choices stay in `desktop.json` beside the window's log under `gui/<port>/`, with the current saved or previewed choices generated into `appearance.ghostty`.
The window loads it after the user's Ghostty configuration, so a choice replaces even a list such as `custom-shader`; the user's Ghostty files remain untouched.
Inherited values come from that configuration without the overlay.

[Shared appearance transactions](../crates/mimux-gui/src/desktop/appearance/shared.rs) serialize the main window, the quake, and the settings bus through the port's lock.
Each transaction reads the latest saved values and preview owner; profile saves preserve appearance and appearance saves preserve the selected profile.
The quake edits these values even when the main window is absent.
Peer windows follow the same preview, and startup preserves a live peer's preview.
One editor previews at a time: a panel or picker waits until the other saves or reverts.
A window closing reverts previews it owns, and a preview whose owner, the window or picker process that made it, or whose applying window ended, detected by process identity, no longer applies.

[The appearance editor](../crates/mimux-gui/src/desktop/appearance.rs) runs these transactions in-process, and [the desktop task](../crates/mimux-gui/src/desktop.rs) runs them for the settings bus. [The panel's choice lists](../crates/mimux-gui/src/appearance_choices.rs) include the configuration's theme directories with swatches, monospace fontconfig families, and the shader catalog the picker offers too.

Shader files come from Ghostty's shader directory, `$XDG_CONFIG_HOME/ghostty/shaders`, which the window only reads.
Set `ghostty.shader_catalog` in Mimux's `config.toml` to a catalog that assigns each file a role and description; a relative path resolves beside the configuration file.
Without a catalog, every shader is an overlay.
[The catalog reader](../crates/mimux-client/src/local_server/shader_catalog.rs) owns the format, the shader directory scan, and their bounds, and [the catalog model](../crates/mimux-models/src/ghostty/shader_catalog.rs) owns roles and selection rules.

### Custom shaders

`custom-shader` files run unchanged, as in Ghostty 1.3.1: the window compiles each with Ghostty's prelude and every Ghostty uniform through glslang and SPIRV-Cross, then runs them in configured order after the terminal draws, each reading the previous one's output as `iChannel0`.
It logs each file it translated.
When a file is missing without a `?` prefix, unreadable, or rejected by the compiler, the window logs why and, as Ghostty does, runs no shader at all, so the terminal draws as without them.
A shader that reads `iTime`, `iTimeDelta`, or `iFrame` animates: the window draws frames from its display's frame clock while `custom-shader-animation` allows it, which `true` does while the terminal has focus and `always` does at all times.
`custom-shader-fps`, which Ghostty does not have, sets how often: at most that many frames a second, the default being 60, at the highest rate that divides the display's refresh evenly, so 48 at 144 Hz, or `off` for every frame the clock offers.
Anything that changes the terminal still draws at once, and time-reading uniforms keep real time; `iFrameRate` stays Ghostty's constant 60.
Other shaders, and every shader under `false`, draw only when the terminal changes.
As in Ghostty 1.3.1, `iSelectionForegroundColor` holds the selection background and `iSelectionBackgroundColor` the selection foreground.
While a shader preview asks the window for cursor motion, the cursor uniforms (`iCurrentCursor`, `iPreviousCursor`, their colors, and `iTimeCursorChange`) follow a cursor that hops between cells near the drawn one at a steady interval, typing a few cells and then jumping, so cursor and trail shaders have motion to draw; the window draws each hop and animates as if focused, and the session's cursor, input, and program stay untouched.
Ending the motion returns the uniforms to the drawn cursor.
[Cursor motion](../crates/mimux-terminal-renderer/src/shadertoy/cursor_motion.rs) owns the hops.
[Shader loading](../crates/mimux-gui/src/custom_shaders.rs) and [the renderer's translation](../crates/mimux-terminal-renderer/src/shadertoy.rs) own these rules.

## Logs, settings, and launcher entries

After startup, the window writes its output, including GTK diagnostics, to `gui/<port>/main.log` beside the Mimux configuration, and the quake window to `gui/<port>/quake.log`.
The window remembers its profile in `gui/<port>/desktop.json` there, whether its Agents panel is open and its pinned sessions in `gui/<port>/window.json`, and the quake its sessions and profile in `gui/<port>/quake.json`.
Each launch keeps the previous launch's log as `main.log.1` or `quake.log.1`.

The first launch registers the window with the application launcher under `$XDG_DATA_HOME/applications`, using the window's application id as the entry name, so GNOME Shell shows the Mimux logo and tracks the window as one pinnable app.
The session window also registers the quake's entry, which stays out of application menus, so the quake extension can launch the quake before it ever ran.
The entry runs the launching executable with the same Mimux configuration and port.
A changed entry is rewritten only after the window closes: GNOME Shell keeps an open window bound to the entry it loaded, and a rewrite would separate the window from its pinned launcher.
[Window roles](../crates/mimux-gui/src/window_role.rs) own the application ids, entry names, and log names; [entry encoding](../crates/mimux-wire/src/desktop_entry.rs) owns the entry format.

## Verification

[The GUI integration tests](../crates/mimux-gui-tests/tests) drive the desktop task and a headless window shell against a real server whose multiplexer is a stub executable: [the quake integration tests](../crates/mimux-gui-tests/tests/quake.rs) drive its sessions, [the agents integration tests](../crates/mimux-gui-tests/tests/agents.rs) the Agents panel's rows, answers, tab opening, also for `mimux-gui open`, and usage, and a waiting agent's tab mark, and [the uploads integration tests](../crates/mimux-gui-tests/tests/uploads.rs) drops and picks into projects and pasted paths.
The quake extension's placement and toggling need GNOME Shell, which no test starts.
