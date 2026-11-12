# mimux-gui

`mimux-gui` is Mimux's native Linux terminal.
On Linux, `just update` installs it beside the CLI.

## Launch

```sh
mimux-gui
mimux-gui open SESSION [--host HOST]
mimux-gui status
mimux-gui stop
```

The workspace uses a local server with the tmux terminal lifecycle and at least one profile.
The window connects with the host credential beside the server's database, as CLI commands do.
When no server answers or its credential file has not been created, the GUI opens its recovery panel with Retry now, Start server, and the error behind Details. It retries and opens the workspace once the server answers, keeping the requested session or Settings tab.
A rejected or invalid credential, a server without tmux or a profile, or an unknown `--profile` still reports a launch error.
[Local server discovery](../crates/mimux-client/src/local_server.rs) owns the configuration, database, and port selection shared with the CLI.

Before GTK starts, the window keeps GDK from choosing OpenGL ES, which the terminal's OpenGL context cannot share, as Ghostty does; [GDK's environment](../crates/mimux-gui/src/gdk_environment.rs) owns the variable it extends.
A terminal without an OpenGL context or a working renderer shows the error in its place, and the [log](#logs-settings-and-launcher-entries) records it.

`--port` selects another local server, with the CLI's precedence: the flag, `MIMUX_PORT`, `server.port` in Mimux's configuration, then the default.
Each port has one window.
Launching again raises the existing window instead of opening another, forwarding the launcher's activation token, so the shell lets the window take focus.
`--profile NAME` also accepts a profile id; launching again with it switches the running window.

`mimux-gui open SESSION` shows the session named `SESSION` on this machine, or with `--host HOST` on that configured host, in the port's session window, as clicking an [Agents panel](#agents-panel) row does, including how it reports a session it cannot open.
It raises a running window as launching again does; without one, it starts the window as `mimux-gui` does, which shows the session once it has restored its saved tabs, and keeps running as that window.
It takes no `--profile`; [the launch](../crates/mimux-gui/src/application.rs) forwards the session to the running window.
`mimux-gui quake open SESSION` does the same for the port's [quake window](#quake-window), adding the session to the quake's own.

`mimux-gui status` reports whether the port's window runs and its process id.
`mimux-gui stop` asks the window to close, waits until it exits, and succeeds when none runs.
Neither opens a display.
`mimux-gui quake`, `mimux-gui quake status`, and `mimux-gui quake stop` do the same for the port's [quake window](#quake-window), and `mimux-gui ask`, `mimux-gui ask status`, and `mimux-gui ask stop` for its [Ask window](#ask-window).

## Sessions and profiles

The window shows the selected profile's saved tabs, the same tabs the phone and other clients open, and follows their changes.
It opens on the session palette and shows the first saved tab once the tabs are restored; with no saved tab, the palette stays.

The window remembers its profile; its first launch uses the server's active profile.
The header's profile selector lists each profile with its projects' colors and its project and open tab counts, and marks the profile in use with a check and In use.
Up and Down choose a profile, Enter or a click uses it, as `--profile` does, and Esc closes the selector; Edit projects… opens the palette's project editor.
The selector counts the open tabs of the other profiles each time it opens, so their counts appear a moment later; [its rows](../crates/mimux-gui/src/window_shell/profile_selector.rs) own what it lists.
The terminal keeps the keyboard after the profile selector closes and after a tab's close button.
Sessions in both profiles keep their tabs and terminals; only sessions entering or leaving the profile open or close tabs.

Each tab names its session and, depending on the shared tab title setting, the title of the program it shows; the PWA's System settings and `mimux settings terminal-tab-title` change that setting.
A project's tabs follow the tab title in its PWA appearance settings, as the PWA's tabs do: the project's icon in its color before the session's or the project's name, either name alone, or the icon alone.
Neighboring tabs of one project share an underline in the project's color.
A tab outside every project shows a terminal glyph where a project tab shows its icon, and the Settings tab a gear.
A tab on another host shows the host's monogram right after its name: a small rounded square holding its initial, or two letters when another configured host or this machine shares the initial, tinted by the host's place in the configuration, as [host monograms](../crates/mimux-gui/src/window_shell/host_monogram.rs) decide; it turns into a dashed gray outline while the host does not answer, and the tab's tooltip names the host.
A tab carries one mark for whatever in its session most needs you:

- An amber spark, with the whole tab tinted and ringed in amber, while a Claude Code agent there waits on you; it stays while you look at the tab, until the agent is answered, and the shown tab drops the ring so it still outranks the tabs asking for you.
- A red spark, with a red tint and ring, while an agent's turn there failed, until it is retried or moves on.
- A green check once an agent there finished its turn while nobody looked at the session.
- The dot, for a session without agents whose program rang the bell or asked for attention since it was last shown.

Working agents mark nothing; the tab's tooltip names an agent's mark, and [the shared rule](../crates/mimux-models/src/agents/session_mark.rs) picks it.
Tabs share the row's whole width equally, so a few tabs stretch across it; a narrow tab first drops its program title, then its host monogram, and only then fades out the end of its name, while its mark, its project icon, and, on the shown tab, the close button keep their room, as [the tab fit](../crates/mimux-gui/src/tab_row/tab_fit.rs) decides.
The shown tab keeps a close button, and the row scrolls once tabs would get less room than the shown tab's close button and mark need.
Another tab shows its close button while the pointer is over it, in room its program title, monogram, and name give up rather than by widening, and goes without one when too narrow for it beside its mark and icon; clicking it closes that tab without showing it, as [the tab content](../crates/mimux-gui/src/tab_row/tab_content.rs) lays out.
Click a tab, or press a tab [keybinding](#keybindings), such as Ctrl+Page Up and Ctrl+Page Down or Alt+1 through Alt+9, to switch tabs.

Drag a project's tab past GTK's drag threshold to move it; the shown tab stays shown and keeps the keyboard, so a drag never redirects typing or a paste, while a click still switches tabs and a middle click still closes one.
While the pointer stays within the tab's run of its project's tabs, the tab follows it and its siblings slide aside.
Once the pointer passes the run's edge, the tab slides back into its slot and the whole run lifts and follows the pointer among the other projects' runs until you let go; a project's only tab moves its run from the start.
Tabs outside every project and the Settings tab stay where they are and do not drag.
Letting go keeps the new order for every client and profile showing the project: a tab's place within its project, or the project's place in the profile, right after the run it now follows, or before the run it now leads; Esc puts everything back.
The row scrolls while the pointer nears either of its ends, and shows the new order at once; when another client changed the tabs or the profile's projects first, the tabs return to the server's order and the row says why at its end for a few seconds.
[The drag](../crates/mimux-gui/src/tab_row/tab_drag.rs) decides which tabs move and where they land.

Right-click a tab for its menu, headed by its session's name and its program's title:

- Reopen or Retry now, while the tab's card offers it.
- New session in the tab's project, which starts the project's lowest numbered session that neither runs nor has a tab on the tab's machine, as the palette's Start new does, and shows it in a new tab right after the clicked one; it says why it waits while the tab's host is offline or has not answered yet.
- Close tab, as its close button does.
- Kill session, while the session runs: the first click turns it into a red Kill ‹session›?, and the second ends the session on its machine, as the palette's kill does; Esc or a click outside keeps it. It waits while the tab's host is offline.
- One section per agent thread in the session, under its title and maker's mark: Show in Agents panel opens the panel at its row, which lights for a moment, unfolding the Closed list when the row sits there; and Pin to top or Unpin pins the session as the row's menu does.

The Settings tab's menu offers Close tab alone.
[The menu's items](../crates/mimux-gui/src/window_shell/tab_menu.rs) derive from the tab's state when it opens.
The shown tab draws its terminal as Ghostty 1.3.1 draws a surface: a blinking cursor blinks while the window is active, and an inactive window shows the cursor hollow.

## Session palette

The header's new-tab and command palette buttons and the `new_tab` and `toggle_command_palette` [keybindings](#keybindings), Ctrl+Shift+T and Ctrl+Shift+P by default, open the palette over the shown terminal, which dims behind it and keeps its size.
The new-tab button and `new_tab` list only sessions without a tab in the window, running or not, and an empty search selects the shown tab's project's first such session, on the shown tab's machine where it has one: with tabs for `mux` and `mux-1` it selects `mux-2`, which Enter attaches while it runs, and with a tab for `pwf` alone New pwf-1.
The palette is a card of the [panels'](#panels) smoked glass, with text in the tab row's sizes and the selected row raised; while it lies over the terminal alone and the terminal runs [custom shaders](#custom-shaders), the window blurs the picture beneath the card, brightened by what the dimming takes, so it glows through the card's tint as through a panel's; elsewhere, such as over the Agents sidebar, the card is opaque.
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

## Task picker

The `new_split` [keybinding](#keybindings), in any direction, Ctrl+Shift+O and Ctrl+Shift+E by default, opens the task picker over the session window's stage, and again closes it; the quake and Ask windows ignore it.
It lists the active pwf tasks of every project, as this machine's `pwf` reports them through the server, and starts `pwf session` on them in a new tab or the shown one.
Its card is the [session palette's](#session-palette) glass, wider, and dims the terminal as the palette does.
Each opening reads the tasks and pwf's session options afresh; the previous ones show meanwhile, a spinner turns beside the search field, and a failed reading says why above the list, such as pwf not being installed or not reaching its server.

The shown tab's project's tasks come first, then the others, newest first; type part of a task's ID or title to narrow them, so `nova266`, `NOVA-0266`, and `nova-266` all find NOVA-0266, as [the task ranking](../crates/mimux-models/src/task_tracker/search.rs) orders them.
Each row shows the task's ID and title with the characters the search matched underlined, its effort and priority, running while an agent claims it, and waiting while a task it is blocked by is listed too; both stay dispatchable.
The highlighted task's preview beside the list shows its metadata and its body as rendered Markdown, saying when pwf's task goes on past what the server read; a card too narrow for both shows the list alone.

While the search has text and pwf's tasks have been read, a New task row ends the list, and is its only row when no task matches: a faint plus, New task, the task's title, and the shown tab's project, which it joins.
Its text goes to `pwf task add` verbatim as shorthand, so ` / `, `/g`, `/c`, `/n`, and `/d` work as in the shell; the row asks for nothing else.
The highlight stays on the row while its text is typed, and its preview echoes the text above the task pwf drafts from it once typing pauses, rendered as a task's preview.
On the Settings tab or a tab outside every project, the row stays but adds nothing, and the command box says why; a tab on another host adds to its project.
The picker takes the keyboard while it shows and gives it back to the terminal once it closes; its keys act before window keybindings, which Ghostty's defaults give some of them, such as Alt+1 and Ctrl+Enter, and other keybindings still act, so the chord that opened it closes it.

- In the search, Up and Down move the highlight, and Page Up and Page Down move it to the first and last row; a click on a row highlights it.
- Tab marks the highlighted task for a session of several tasks, or unmarks it, then moves down to the next task; marks stay within one pwf project, and marking another project's task says why it cannot.
- Alt+Enter adds the search text as a task without starting it: the search clears unless it changed meanwhile, the picker stays and reads the tasks again, the notice names the new task's ID, and the marks stay as they were.
- Alt+1 through Alt+9 turn pwf's snippets on and off in pwf's order, as a click on their chips does, and a chip's tooltip shows what its snippet adds.
- Alt+A cycles the agent through pwf's default and each agent and agent:account, and Alt+E the effort through pwf's default and each effort; Shift goes back, as a right click on the chip does.
- Alt+M and Alt+P move to the model and prompt fields, as a click does, where Up and Down walk earlier values and Esc returns to the search.
- Alt+R returns the snippets, agent, effort, and model to pwf's defaults.
- Esc in the search, or a click outside the card, closes the picker.

The card shows the exact command line Enter runs, `pwf session` with the marked tasks, or else the highlighted one, and `-y`, since Enter is the confirmation, or why nothing runs, such as a model starting with `-`:

- Enter runs it in a new session of the task's project on this machine and shows that session's tab right after the shown one, or after the project's other tabs when the shown tab is another project's, adding the project to the profile when needed; the picker then closes.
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
[The picker's model](../crates/mimux-gui/src/window_shell/task_picker.rs) owns these decisions and texts, [its keys](../crates/mimux-gui/src/task_picker_keys.rs) the fixed key map, and [the desktop's picker requests](../crates/mimux-gui/src/desktop/task_picker.rs) the reading and running.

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
Unless `clipboard-paste-protection` is `false`, a paste asks for confirmation first and names what it holds: a line break for a program without bracketed paste, which that program may run as it arrives, or else the sequence that ends a bracketed paste.
Ghostty asks about that sequence too, although a paste sends its escape as a space, so it cannot end the brackets early.
Programs may replace the clipboard or the primary selection (OSC 52); they cannot read them.
Programs that ask for focus reports learn when the window or tab gains and loses focus.
Ctrl+Shift+C copies a selection and Ctrl+Shift+V pastes, as Ghostty's default keybindings do; right clicks show no menu.

## Keybindings

Keys the input method lets through meet Ghostty 1.3.1's keybindings before the program: Ghostty's default Linux bindings with the configuration's `keybind` entries applied as Ghostty applies them, including `unbind`, `clear`, key sequences such as `ctrl+a>n`, key tables, `chain=`, and the `all:`, `global:`, `unconsumed:`, and `performable:` prefixes.
A key no binding claims reaches the program, so tmux receives every key Ghostty passes on, such as its prefix, root-table keys like a scratch popup toggle, and keys a configuration unbinds; a key Ghostty binds does not reach it.
[The keybindings](../crates/mimux-gui/src/keybindings.rs) own the defaults, the matching, and how each action maps onto the window:

- `new_tab` and `toggle_command_palette` open the session palette, `new_tab` on the sessions without a tab; the toggle also closes it. In the quake window, the toggle opens and closes its session list, and `new_tab` starts a session beside the shown tab, as [the quake window](#quake-window) describes. The Ask window does nothing for them, nor for `close_tab` and `open_config`.
- `close_tab` and `close_surface` close tabs, as the close button does; `previous_tab`, `next_tab`, `last_tab`, and `goto_tab` switch tabs, and count as performed only when the shown tab changes, so with one tab a `performable:` binding's key reaches the program.
- `copy_to_clipboard` copies the selection as plain text in every format and performs only with a selection, so the default Ctrl+Shift+C, or a `performable:ctrl+c` binding, sends its key otherwise; `paste_from_clipboard` and `paste_from_selection` paste when the clipboard holds text.
- `increase_font_size`, `decrease_font_size`, `reset_font_size`, and `set_font_size` resize the font of every tab in the window.
- `reload_config`, Ctrl+Shift+Comma by default, reloads the [configuration](#configuration).
- `open_config`, Ctrl+Comma by default, opens the [Settings tab](#settings), or selects it when open; the quake and Ask windows, which have none, toggle their [Appearance panel](#appearance-panel) instead.
- `text:`, `csi:`, and `esc:` write their bytes through the [shared input encoder](../crates/mimux-wire/src/terminal/input.rs); `select_all`, `scroll_to_top`, `scroll_to_bottom`, `scroll_page_up`, `scroll_page_down`, `scroll_page_lines`, `reset`, and `ignore` act on the shown terminal.
- The key table actions and `end_key_sequence` work as in Ghostty, with one key sequence and key table stack per window: a reload clears both, and switching tabs ends a sequence, sending its keys to the tab they were typed in.
- `toggle_fullscreen` and `toggle_maximize` change the window, and `close_window` and `quit` close it.
- `toggle_tab_overview`, which Ghostty binds to no key by default, opens and closes the [Agents panel](#agents-panel); the quake and Ask windows ignore it.
- `new_split`, in any direction, Ctrl+Shift+O and Ctrl+Shift+E by default, opens and closes the [task picker](#task-picker); the quake and Ask windows ignore it.

Other Ghostty actions, such as the other split actions, search, and the inspector, do nothing, and unlike Ghostty a binding made only of them leaves its key to the program as if unbound, so those keys reach tmux.
The log lists the configured ones once on a single line, and notes that `global:` bindings act only while the window has focus.

Plain Enter over a [stopped or disconnected tab's card](#closing-tabs-and-the-window) runs the card's action before the input method and keybindings see it.

## Paths in the terminal

Hold Ctrl over a path in the shown session's output and, once the session's machine confirms it, a soft blue box marks its cells and the pointer turns into a hand.
The session's machine resolves the path as [terminal path resolution](agents/terminal.md#activity-and-quick-read) describes, so relative paths follow the directory of the tmux pane under the pointer, a file named without its folder opens when one file of that name beneath that directory ranks first, sessions on configured hosts resolve on that host, and only files the project's quick-read setting allows are marked; folders are marked unless the project turns quick-read off.
Ctrl+click on a marked path opens it and never reaches the terminal; every other Ctrl+click still does.
The quake and Ask windows mark no paths.

A path opens on a card over the dimmed terminal, after the Centered card pick: a file in the read-only viewer, and a folder as a tree, after the Tree pick, listing its subfolders and the files quick-read allows, folders first.
Clicking a subfolder opens it beneath itself, and clicking a file opens it in the viewer, whose back button and Esc return to the tree.
The viewer shows highlighted text, rendered Markdown or its source, and images; its editor-style tab names the file, and the row below shows its path, kind, and byte length.
Markdown's web links open externally, document anchors scroll within the preview, and relative file links open in the same viewer, following the [shared link rules](agents/files.md#html-and-markdown-previews).
Copy path copies the shown file's or folder's path; Open in app opens it in its default application.
When the application or a web link does not open, the path bar or the tree's header says why while the file or folder still shows.
On another host, Open in app reads the whole file through that host's Mimux, as the viewer reads, into a read-only copy in its own private folder under this machine's cache, and opens the copy; the path bar says it is copying, or why the copy failed, and leaving the file or closing the card cancels it.
[The copies](../crates/mimux-gui/src/remote_file_copies.rs) own their folder and how many it keeps, and another host's folders offer no Open in app.
Unavailable files show their read error, and files without a preview still offer Open in app and their path.
Esc or the close button closes the card from the tree or from a file opened directly, as does a click outside it; the keyboard returns to the terminal, and showing another tab closes the card.

## Uploading files

Drop files from another application on the shown terminal, in the session, quake, or [Ask](#ask-window) window, or choose them with the palette's Upload files…; the session the tab shows decides where they go:

- A session in a project uploads them one at a time into the project's current upload folder on the session's own machine, through that host's Mimux for a session on another host, as [the Files guide](agents/files.md#browsing-and-uploads) describes, then pastes their stored paths into that tab.
- A session on this machine outside every project receives the files' own paths at once, without uploading.
- A session on another host outside every project refuses them, since that host has no folder for them.

Paths are pasted shell-escaped and separated by spaces, without a line break, as [any paste](#input), so a path with a line break asks for confirmation first; the terminal that receives them takes the keyboard back when it shows, unless the palette, the quake's session list, or another control holds it.
They reach the tab the files landed on even when another tab shows by the time the upload finishes; a failed file is left out and named in the status.
Only an attached terminal takes them, since a reconnecting one drops input: when the tab closed, stopped, or is reconnecting by then, the status names why and its tooltip lists the stored paths.
Closing that tab stops its upload, since no terminal is left to take the paths: the file uploading and those after it count as stopped.
Folders, files beyond the upload limit, a stopped tab, too many files at once, and a second upload while one runs are refused, and so are files whose own paths a reconnecting terminal would receive.

While files hover over the terminal, the terminal dims under a card in the terminal's colors that counts the files and names the project, its machine, and on this machine the folder they land in; on another host it names only the project and host, since that host resolves its own copy of the project's upload setting; a refused drop turns the card red with the reason.
An upload's progress and then its result show at the tab row's end and fade after a few seconds; the tooltip lists each failure.
[Uploads](../crates/mimux-gui/src/window_shell/uploads.rs) own the decisions and texts, and [the desktop's uploads](../crates/mimux-gui/src/desktop/uploads.rs) read the destination and send the files.

## Agents panel

The header stays across the window's full width above the tab row: its Agents button at the left end, then the profile selector and new tab, and the command palette button before the window controls, which shows the [session palette](#session-palette) with every session, as `toggle_command_palette` does, or hides it.
The tab row holds no button, so its tabs take its whole width.
Its middle stays empty, since each tab names its session, unless the window lost its server or connection.
The Agents button opens the Agents sidebar along the window's left edge below the header and tab row, listing every Claude Code and Codex agent thread the server reports on this machine and on each configured host until you close it; [agent status](agents/terminal.md#agent-status) describes reporting and thread history.
The button counts the agents and [local apps'](apps.md) items that need you, its tooltip adds how many threads wait for your review, and the `toggle_tab_overview` [keybinding](#keybindings) also opens and closes the sidebar.
The window remembers whether the sidebar is open and how wide; the quake window has none.
The sidebar is glass over the terminal: the terminal's [custom shader](#custom-shaders) picture runs on beneath it, blurred, tinted, and darkened as [the glass look](../crates/mimux-gui/src/glass_look.rs) sets, while the terminal's text and its cards keep beside it.
Without a custom shader the glass tints the terminal's flat background, and with `background-opacity` below 1 the desktop shows through the tint without blur.
The header and tab row are one band of the same glass along the window's top edge, which [the top bar](../crates/mimux-gui/src/top_bar.rs) lays out: the terminal's picture runs on beneath the band, while the terminal's text and cards, the sidebar, and the right-side panel slot keep below it.
While the keyboard is in the sidebar, the terminal animates its shader as if it had the keyboard, so the picture behind the glass keeps moving.
Drag the sidebar's right edge to resize it; the terminal keeps at least its minimum width, and its text moves once, as the drag ends.
Closing the sidebar gives the terminal its width back; resizing the window gives the terminal the extra room, and a window too narrow for both narrows the sidebar first.
The sidebar opens beside the right-side panel slot, so Agents and the Appearance panel can show at once; the file viewer, the drop card, the session palette, and the Resume confirmation cover it.

The sidebar sorts agent threads by what they need from you into four zones, above usage at its foot, as [Claude and Codex usage](#claude-and-codex-usage) describes: needs you, to review, working, and Closed, each under a small, dim heading that counts it.
Its rows are glass, with no shelf: rows that need you are raised cards lit amber behind their icon while they wait and coral once they failed, working rows carry a faint blue light, rows to review are plain glass, and closed rows are dim and unlit.

Agents that wait on you or failed lead, each card showing its project's icon, session, and time, what it asks in up to eight lines, with the whole of it in its tooltip, and its answers: a permission's pending call with Allow once and Deny, a single-select question's Answer button, which opens its options beside the sidebar at the card, or a failed turn's error with Retry turn.
Other questions and requests, and every Codex agent's, offer no answers, since only the session can answer them.
The zone also lists what [local apps](apps.md) report waiting on you, such as Heron's rounds waiting for picks, among the waiting agents by how long each has waited and before failed turns: each with its project's icon, title, the app's mark, how long it has waited, and its detail.
Clicking one asks the app to show it in its own window on this computer, raising the window or opening it; if it cannot, the row says why for a few seconds, such as that the app isn't running or that Mimux's server needs a restart.
With nothing waiting the sidebar says Nothing needs you.
An answer names the state it answers, so an agent that moved on reports that instead of typing into the dialog; an answer's failure shows on its row for a few seconds.

Threads to review follow, most recent first: an agent whose turn finished or stopped with no subagent left running, and a thread whose agent no longer runs, which says why it ended: its session ended, its pane closed, its shell returned, or its process is gone.
A thread closes by itself when cleared or when its agent exits after finishing its turn, while an exit mid-turn or after a stopped or failed turn, a crash, or a lost process leaves it to review.
A row to review closes with its quiet ✓ or Close in its right-click menu, and a failed agent's menu offers Close too; the row moves to Closed immediately while this machine's server saves the review, including when the thread's host is offline.
Close and Reopen wait for that save before accepting another review of the same thread; a failure restores the row's confirmed state and says why.
A thread that ended offers Resume… in its row's menu while its host is connected, even when its last session still runs, since its agent left that session.
Resume… asks first on a card in the sidebar's glass over the whole stage naming the host, the directory, and the exact command it types there.
The card holds the keyboard until it closes, then gives it back where it was: Tab and the arrows move between its buttons, Enter presses the focused one, and Esc, Cancel, or a click beside the card keeps the thread as it was.
Confirming starts a new session there that takes up the same thread, as [the resume use case](../crates/mimux-application/src/agents/resume_agent_thread.rs) names it, and shows it: a project's session as its tab, and a session outside every project in the port's [quake window](#quake-window), which raises or starts; a failed resume says why on the card.

Working agents follow, longest running first, including an agent whose turn ended while its subagents run, which says how many run and the types their hooks named and counts its time from its turn's start; a thread is never shown as done while its subagents run.
A host that isn't connected keeps its last known threads, marked stale, among the working ones or those to review.

Closed lists the newest closed threads, which [the thread history](../crates/mimux-models/src/agents/thread_history.rs) bounds, most recently closed first, folded until you open its heading; the window remembers whether it is open.
A closed row's menu offers Reopen, which returns the thread to review, and Resume… once its thread ended; a new turn returns it by itself, and `mimux agents history` lists older closed threads.

Rows are Detailed or Compact, as the [settings picker's](#settings-picker) Agent rows chooses, and the sidebar switches as soon as the picker saves; neither unfolds on hover.
Detailed rows always show what the agent does now and a row to review how its thread ended, with the row's first task at the end of its last line; Compact rows show the session, time, and title, and fold rows to review into one line, as [the rows](../crates/mimux-gui/src/window_shell/agents/rows.rs) decide.
In both, a ring around each row's project icon fills to the share of its context window the agent used, turning yellow and then orange at the usage meter's thresholds, with the share in its tooltip; a row whose share is unknown has no ring.
A row names another host's session by host, and shows its maker's mark.

Clicking a row anywhere but a button shows the session's tab and gives it the keyboard, opening the session as the palette does when the tab is missing or stopped and adding its project to the profile when needed; a session outside every project says it cannot open there, opening the sidebar when it was closed.
Right-click a row to pin its session to the top of its zone, in the order you pinned, or unpin it, or to close, reopen, or resume its thread; the window remembers its pins, and a pinned session's row shows while it has an agent.
A Detailed row's task ID is context: its tooltip adds the task's title once the agent's machine resolved it, and clicking it acts as clicking the row.
To read an active task's body, find it in the [task picker](#task-picker), whose preview shows it.
A host whose agents cannot be observed is listed with the reason.
A row that changes zone moves at once and fades in at its new place, while the others close up without motion; GNOME's reduce-animations setting stills the fade.
A sidebar that fails while drawing starts over by itself, keeping what it lists; after repeated failures it stops and says to restart `mimux-gui`, with the details in the window's log.
[The panel model](../crates/mimux-gui/src/window_shell/agents.rs) owns the order, answers, reviews, resumes, pins, and labels, with [the shared zones](../crates/mimux-models/src/agents/thread_zones.rs), which join the live agents with the thread history, and [the apps' items](../crates/mimux-gui/src/window_shell/agents/app_items.rs) among them; [the panel](../crates/mimux-gui/src/agents_panel.rs) draws it, [the Resume confirmation](../crates/mimux-gui/src/agents_resume_modal.rs) asks before a resume, and [the harness icon](../crates/mimux-gui/src/harness_icon.rs) fills the marks the [shared model](../crates/mimux-models/src/agents/harness_mark.rs) defines.

### Claude and Codex usage

The server keeps each Claude and Codex account's 5-hour and weekly usage on this machine for its clients.
The Agents sidebar shows it pinned at its foot, two accounts to a line: each account's maker's mark and name, or Usage for a lone account, then its fuller window's share tagged `5h` or `wk` and a meter that turns yellow and then orange at [usage thresholds](../crates/mimux-gui/src/agents_panel/usage.rs).
The settings picker's Sidebar usage choice can show the week's share and meter instead, with the 5-hour share faint before it when the plan has one.
Hover an account for both windows and their resets, or click the foot for a panel beside the sidebar with a row per account, each window's meter, share, and time until it resets, or why the account has none; a plan without a 5-hour window reads No limit there.
The foot and its panel share the pet’s per-account [Show, Hide, and Only when current choices](pet.md#usage-widget).
Change them in the [settings picker's](#settings-picker) Usage section; an open Agents sidebar redraws when the picker saves them, even without a new usage sample, and rereads them on its periodic refresh too.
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

## Panels

Menus, lists, and details open as panels inside their window, on one overlay layer over the whole window, rather than as separate popup surfaces: the profile selector, a tab's and an Agents row's menus, a question's options, the usage details, an agent's task, the [Appearance panel's](#appearance-panel) Animation and Shader rate choices, and the menu of text.
A panel takes no grab, so screenshots and the rest of the window keep working while it shows; one panel shows at a time, and opening another closes it.
A choice list opens below its button, marks the chosen choice and starts the keyboard there, and closes once a choice is made.
Right-clicking a text field or selectable text while no panel shows, or pressing the Menu key or Shift+F10 there, opens its menu with Cut, Copy, Paste, Delete, and Select all, or Copy and Select all for text that cannot be edited, in place of GTK's own menu; within a panel or the paste confirmation's preview it opens none, and Ctrl+C copies a selection.
Ctrl+. and Ctrl+; open no emoji chooser.

A press outside the panel closes it and still reaches what it pressed, so clicking another tab closes a menu and selects that tab; a press on the terminal or on the button that opened the panel only closes it, as does a right-click outside the panel.
Esc closes it too, as does moving the keyboard elsewhere, such as to the session palette.
While a panel shows it holds the keyboard and the terminal takes no input: Up and Down, or Tab and Shift+Tab, move between its items, wrapping around, Home and End reach the first and last, Enter runs an item, and the window's keybindings wait until it closes.
Hovering an item moves the keyboard there too, and closing the panel returns the keyboard to where it was.
Headers, details, usage figures, and task text can be selected and copied; items are buttons.

A panel opens beside what opened it, toward the terminal: below a tab or the profile button, above a quake tab, at the pointer for an Agents row's menu, and beside the sidebar for its options, usage, and tasks.
Near the window's edges it opens on the side with more room and shifts to stay inside the window, and taller than its room, as in a short quake window, its body scrolls under its header.
Panels draw the smoked glass the Agents sidebar uses, with text in the tab row's sizes; Kill asking to confirm glows coral.
A panel that lies over the terminal alone, while the terminal runs [custom shaders](#custom-shaders), blurs the picture beneath it so widely that no text there reads, and turns its violet to a tint over the blur; elsewhere, such as over the sidebar or the tab row, or while the terminal runs no custom shader, the panel is opaque.
[The overlay layer](../crates/mimux-gui/src/overlay_layer.rs) owns these rules, with [placement](../crates/mimux-gui/src/overlay_layer/placement.rs), [pointer routing](../crates/mimux-gui/src/overlay_layer/pointer_gate.rs), [item keys](../crates/mimux-gui/src/overlay_layer/item_keys.rs), [the text menu](../crates/mimux-gui/src/overlay_layer/text_menu.rs), and [choice lists](../crates/mimux-gui/src/choice_button.rs).

## Closing tabs and the window

Closing a tab, with its close button, a middle click, or the `close_tab` keybinding, Ctrl+Shift+W by default, removes its saved tab on every client and keeps the session running.
While the window is reconnecting to the server, the saved tab stays and its tab returns once the window reconnects.
When a tab's session exits or detaches, the tab stays, shows why it stopped, and offers Reopen, which attaches the session again or starts it in its project when it is missing; its saved tab stays.
A tab whose connection drops shows that it is disconnected and reattaches on its own; Retry now reattaches at once.
A tab on another host waits to reattach until the server reports that host running again, and in the session window, while hidden, until it is shown.
In the session window, a tab on another host that stays hidden for [the shared grace period](../crates/mimux-transport/src/pause.rs) detaches, so its output stops crossing the network, and attaches afresh when shown, with its program's current screen and without the scrollback it had; the [quake](#quake-window) keeps such tabs attached.
A hidden tab stops sizing its session's windows, on this machine or the host, until it shows again, so the clients that show the session size it.
A window counts as hidden while it is unmapped, minimized, or suspended, and once its compositor has kept it off every monitor for a moment, as GNOME under Wayland does with a minimized window, which GTK there can go on reporting as shown, and with a window on another workspace; under X11, a window on another workspace counts as shown.
[Window visibility](../crates/mimux-gui/src/session_window/visibility.rs) decides this for the session, quake, and Ask windows.
While the terminal under such a card has the keyboard, Enter runs Reopen or Retry now instead of reaching the terminal; holding Enter runs it once and types nothing until released, Enter with Ctrl, Shift, Alt, or Super keeps its keybindings, and a card that shows the tab connecting offers nothing to run.

When the window loses its server, the header reads Server unreachable beside an amber dot, and a panel over the terminal replaces the tabs' cards: it counts down to the next attempt, names the machines whose sessions keep running, and shows the error behind Details.
The window tries again after a growing delay, which [the server follower](../crates/mimux-gui/src/desktop/server_updates.rs) bounds, and reattaches every tab once the server answers.
Retry now tries at once; Start server starts the registered Mimux service, as `mimux up` does, then tries at once, or says why it could not, such as a service `mimux setup` never registered.
A host that stops answering while the server does is not a lost server: its tabs show their own cards.
The [quake](#quake-window) and [Ask](#ask-window) windows show the same panel; once the server answers, they reconnect their own requests too, and when that fails, their notice names why while they try again after a growing delay, which [their shared connection](../crates/mimux-gui/src/controller.rs) bounds.

Closing the window, `mimux-gui stop`, or losing the server keeps every saved tab and session.
The window closes once its terminals have detached, or after a few seconds.

## Motion

The session palette, the [task picker](#task-picker), the quake's session list, the [panels](#panels), and the cards over the terminal, such as a tab's stopped or disconnected card, the drop card, the lost-server panel, the upload status, the notices of the palette, the task picker, and the quake's session list, and the palette's kill confirmation, fade in while rising into place and fade out while sinking back, closing quicker than they open; the scrim behind a card fades with it.
A kill confirmation fades out over the row that returns in its place.
A side panel opening the empty slot slides in from the right while it fades in, and the last one closing slides back out before the terminal takes its room back, so the terminal and its session's window resize once each way; a panel replacing another crossfades with it.
The Agents sidebar slides in from the left the same way while its glass fades in with it, and the terminal's text makes room as it starts to open and takes the room back once it has closed.
The keyboard moves as soon as a surface opens or starts to close, a closing surface takes no clicks, and reopening one while it closes turns it back.
GNOME's reduce animations setting, which GTK reads as `gtk-enable-animations`, shows and hides every surface at once.
[Motion](../crates/mimux-gui/src/motion.rs) owns the timings and the styles that draw them.

Tabs grow into the tab row and shrink out of it over the same timings: a new tab widens from nothing while its neighbors make room and its content fades in once it has some, and a closing tab gives up its clicks, hover, and selected look at once, then fades and narrows away while its neighbors close the gap; a project's underline stretches and shrinks with its tabs.
A tab reopened while it closes, as a stopped session or the Settings tab reopens in a new tab, turns back in place.
Tabs that come or go together, such as a window's restored tabs or a profile switch, and a window's first tabs show at once, as everything does under reduce animations, and the row scrolls along to a newly shown tab while it grows.
[Tab motion](../crates/mimux-gui/src/tab_row/tab_motion.rs) decides where each tab stands and [the strip layout](../crates/mimux-gui/src/tab_row/strip_layout.rs) where it goes.

## Quake window

The quake window is a drop-down terminal docked to a screen edge, the right one unless [configured](#docking).
It is a second window role with its own process, application id `io.github.mimux.Gui.Quake.p<port>`, launcher entry, and log, so GNOME places, raises, and tracks it apart from the session window; [window roles](../crates/mimux-gui/src/window_role.rs) own the names.
Under Wayland, GNOME 46 lets no application place its own window or bind a global shortcut, and GNOME 49 and 50 retire the X11 sessions where an application could, as the [options report](reports/MUX-0268-native-terminal-options.md#upstream-facts) records, so Mimux's GNOME Shell extension, [Mimux Shell](#mimux-shell), docks, shows, and hides it.
The quake decides where it docks, and asks the extension to show it whenever it is raised, as by `mimux-gui quake`.
The quake needs the same running server as the session window and takes no `--profile`.

The quake keeps its own server-backed sessions, independent of every profile's saved tabs and of the session window, and remembers them and the one it showed last in `gui/<port>/quake.json`.
At launch it opens its [startup projects](#startup-projects), then restores those still running, including those on a host whose latest listing is pending or failed, whose tabs wait for the host.
It opens their tabs before its window maps, starting the terminal of the session it shows first, so they attach while the window and its renderer start.
It shows the one it showed last while it is still there, and otherwise the first startup project; when it holds no session, it starts a scratch session in the home directory on this machine, named `quake`, then `quake-1`, `quake-2`, and so on.
Its sessions are grouped by machine: this machine's first, then each configured host's in configuration order.
A session leaves the quake when the user closes it, kills it, or it ends on its machine.
When its terminal stops while its machine still runs it, such as after its client detached or an attach failed, its tab stays, shows why it stopped, and offers Reopen, which attaches it again; the session leaves once its machine's listing shows it ended.
The session window shows the session an [agent thread resumed in](#agents-panel), when that session belongs to no project, by running the quake's entry as `mimux-gui quake open` with its activation token: a running quake adds it and shows itself, and otherwise a new quake starts with it, which the extension docks and slides in.

The terminal runs to the window's top and side edges, without a title bar, frame, or shadow, above a tab row along the bottom edge.
The row is the session window's [tab row](#sessions-and-profiles) holding the quake's sessions in order: tabs show project icons, name their sessions, remote hosts' monograms, and program titles, share project underlines, and carry the [marks](#sessions-and-profiles) the main window's tabs do, which the session list's rows show too; a click shows a tab, and the shown tab's close button or a middle click closes it in the quake and keeps it running.
A tab's right-click menu opens above it and offers Reopen or Retry now, Close tab, and Kill session, as the session window's does, without a new session or agent sections; its tabs do not drag.
While the shown tab's session runs on another host, a thin band in that host's monogram tint runs down the quake's inner, left edge from the window's top through the tab row; it lies over the terminal, which keeps its columns, and follows the shown tab, so a tab on this machine and a quake showing no tab have none, as [the host edge](../crates/mimux-gui/src/host_edge.rs) decides.
A failed request or a lost server connection is named in a notice over the terminal's bottom left corner, just above the row, so the tabs keep their width.
While the quake runs, its tabs on other hosts stay attached when it is hidden, so summoning it shows them at once rather than reattaching; their programs' output keeps crossing the network meanwhile, and a tab that loses its host reattaches while hidden.
A hidden quake shows no session: its tabs collect marks and their sessions' Web Push notifications go out as if no window showed them, until it shows them again.

The new-tab button and `toggle_command_palette` [keybinding](#keybindings), Ctrl+Shift+P by default, open and close the session list over the terminal's bottom right corner; the list takes the keyboard while it shows, and clicking a tab closes it.
The list keeps one width whichever row is selected, and grows up the terminal until a strip of the terminal is left above it, then scrolls, keeping the selected row in view.
`new_tab`, Ctrl+Shift+T, starts a session right after the shown tab, on the shown tab's machine: the next free numbered session of the tab's project, or on a tab outside every project a scratch session in the home directory; while no tab shows, it opens the list.
A project's next free numbered session is the lowest `<session>-N` that its machine does not run and that no active project takes as its own session name, started in the project's folder there.
The list leads with a New shell in ‹project› row for each project of the quake's profile, in profile order, under a Projects header; Enter starts the project's next free numbered session on the row's machine, after that machine's other sessions, and Left and Right move the row between this machine and each configured host whose latest listing answered; the quake keeps each project's machine until it stops.
On one of the quake's session rows, Left and Right move the row's host marker along the same machines, and Enter then goes there in a new tab, leaving the row's tab in place: for a session in a project, to the quake's tab of that project there, or else to the project's own session there, attached when the machine's latest listing runs it and otherwise started in the project's folder there; for a session outside every project, to a new scratch session there.
The marker returns to the session's own machine once the selection leaves the row or the list closes.
The list opens on the shown session, and below the project rows holds the quake's sessions under a header per machine, with their projects' icons, their projects' names unless a name only repeats the session's, and numbered for the digit keys; the sessions running on any machine that the quake does not show and that belong to no project, other than tmux's `scratch-<name>` companions, which Enter attaches; a new session on this machine and on each configured host whose latest listing answered; and Attach a running session, which opens the [session palette](#session-palette) over the quake.
Opening the list asks the server for fresh host listings and reads every machine's sessions again, so its rows change as hosts answer.
That palette lists every active project's sessions alike, and opening one adds it to the quake without saving a profile tab or changing the profile; its Profiles page chooses which profile's projects come first, starting from the one the session window remembers.
In the list, Up and Down or `k` and `j` move, Enter runs the row, 1 through 9 show a session, Delete closes the selected session and keeps it running, Ctrl+Delete or Ctrl+K asks inline before killing the selected session on its machine, where Enter kills it and Esc keeps it, and Esc closes the list, as does a click outside it; after a close or a kill the selection moves to the session after it, else the one before it, so pressing Delete again closes the next session; window keybindings such as `goto_tab`, `next_tab`, and `close_tab` act on the quake's sessions.
Each row's host marker, what Enter does, and its digit line up in columns, and rows under their machine's header name no host.
While the quake holds no session, the list stays open and the empty terminal says how to start or attach one.
[The quake task](../crates/mimux-gui/src/quake.rs), [its list](../crates/mimux-gui/src/quake/list.rs), [the list's drawing](../crates/mimux-gui/src/quake_overlay.rs), and [its keys](../crates/mimux-gui/src/quake_keys.rs) own these rules.

### Startup projects

`startup_projects` under `[quake]` in Mimux's `config.toml` lists the projects whose sessions the quake opens first at launch, in order, [up to a limit](../crates/mimux-models/src/quake.rs).
An entry names a project by its ID, in any case, or else by its name, ignoring case.
For each active project it names, the quake opens the session named as the project's on this machine, attaching it when it runs and otherwise starting it in the project's folder.
It skips an entry that names a paused project, no project, or a name more than one project goes by, and writes why in `quake.log`; an ID names one of the projects sharing a name.
A startup project's tab that you closed opens again at the next launch.

```toml
[quake]
startup_projects = ["work", "notes"]
```

The quake reads the list once, when it starts, so a change applies after `mimux-gui quake stop` and the next launch.
An invalid list opens no startup project, and the quake names it over the terminal.
[Resolving the entries](../crates/mimux-application/src/ghostty/resolve_quake_startup_projects.rs) and [reading the list](../crates/mimux-client/src/local_server/quake.rs) own these rules.

### Docking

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
[Reading them](../crates/mimux-client/src/local_server/quake/placement.rs) owns their bounds.

- **Monitor.** A hidden quake shows on the primary monitor, the pointer's, or the one whose window has focus; a quake that shows stays on its monitor.
- **Size.** Drag the quake's inner edge, or resize it as any window, and it remembers that size for the monitor, by its connector such as `DP-1`, in `gui/<port>/quake-sizes.json`, and docks at it there afterwards; [the dock](../crates/mimux-gui/src/quake/dock.rs) owns how many monitors it remembers.
- **Autohide.** With `autohide` on, the quake hides a moment after focus moves to another window on its monitor, but not to one of its own dialogs or windows, a clipboard helper, or Clawd, and not while a pointer button is held, since a drag may drop files on it; it hides once the button is released elsewhere.
  Ghostty's `toggle_window_float_on_top` keybinding pins the quake so autohide leaves it shown, and unpins it again; GNOME shows Quake pinned or Quake unpinned.

### Mimux Shell

Mimux Shell, the GNOME Shell extension in [`gnome-shell/`](../gnome-shell), docks, shows, and hides the quake on X11 and Wayland:

- **Toggle shortcut**, Ctrl+Space by default: starts the quake when none runs, slides a hidden one in from its edge and gives it focus, focuses one that shows without focus, and hides one that has focus, so holding Ctrl and tapping Space shows and hides the quake in turn.
- **Waiting-agent shortcut**, Ctrl+Shift+Space by default: shows the quake as the toggle does, never hiding it, and asks it for the agent that waited longest; the quake does not find that agent yet, so it shows where it was.
- **Docking.** It docks each quake window of any port, whoever launched it, once the quake names the window as its own, so the recovery window and dialogs stay ordinary windows. It keeps the quake on every workspace and out of the taskbar, the overview, and Alt+Tab, and draws a soft shadow along its inner edge.
- **Motion.** Showing slides the quake in from its edge, hiding slides it out and minimizes it without GNOME's minimize animation, and either reverses the other midway; with GNOME's animations off, both are instant.
- **Starting.** A few seconds after login, and whenever the quake exits, as after `mimux-gui quake stop` or `just update`, it starts the quake in the background, hidden, through its entry's `mimux-gui quake --background`, which leaves a running quake as it is and exits without the recovery window while the server does not answer. It waits for a slow start rather than stopping it, retries failed starts less and less often, and after many in a row waits for the next toggle, which starts the quake shown.

Its shortcuts and the port of the quake they summon, when quakes of several ports have entries, are settings of its own:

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

1. `just update`, or `just gui shell-install` alone, installs it into `~/.local/share/gnome-shell/extensions/` and says whether the running GNOME Shell loaded this build.
2. Replace `quake-terminal` with it, then log out and back in, since GNOME Shell loads extension code at login:

   ```sh
   gnome-extensions disable quake-terminal@diegodario88.github.io
   gnome-extensions enable mimux-shell@mimux.github.io
   ```

3. After a later `just update` reports that GNOME Shell keeps running an older build, log out and back in to load the new one.

To go back, disable `mimux-shell@mimux.github.io` and enable `quake-terminal@diegodario88.github.io` again; its settings stay as they were.
[The extension's guide](agents/gnome-shell.md) owns its contract with the quake and its checks.

## Ask window

The Ask window holds Claude Code conversations about what you are looking at: one for each project you summoned it from, and a plain one.
It is a third window role with its own process, application id `io.github.mimux.Gui.Ask.p<port>`, launcher entry, and log, and takes no `--profile`.
As the quake, it draws its terminal without a title bar, frame, or shadow, below a slim row naming the conversation it shows, such as `ask · Mimux`; drag that row to move the window.
It has no tab row, palette, or Agents sidebar, and Ctrl+Comma toggles its [Appearance panel](#appearance-panel); a failed summon or a lost server connection is named over the terminal's bottom left corner, and losing the server shows the [same panel](#closing-tabs-and-the-window) as the other windows.

`mimux-gui ask toggle` shows and hides it:

- While the Ask window has focus, it minimizes.
- Otherwise it reads, through the `context` action each session and quake window publishes on the session bus, which of the port's windows has focus and the session its shown tab shows. When that tab belongs to a project, the Ask window shows the project's conversation; when it does not, or no Mimux window has focus, it shows the plain one. It raises the window with the launcher's activation token, starting the Ask window when none runs.

`mimux-gui ask` raises a running Ask window as it is, and starts one on the plain conversation.

Each conversation runs Claude Code in a session outside every project on this machine, named `ask` for the plain one and `ask-<session>` after a project's main session, with a number added while that name runs, in the Ask home.
[The launch command](../crates/mimux-models/src/ask.rs) runs the `claude-ask` launcher there, which Harbor installs and which starts Claude Code under the default Claude home without permission prompts, with the configured model and named after the conversation's label; a project's conversation also mounts the project's directory, whose `CLAUDE.md` loads.
The line starts with a space, so shells that ignore such lines, as zsh with `HIST_IGNORE_SPACE` does, keep it out of their history.
The window remembers each conversation's session in `gui/<port>/ask.json` and keeps it while the session runs, so a restarted window, as after `just update`, shows it again.
A conversation lasts until Claude Code exits, which ends its session: the window minimizes when it showed that conversation, and the next summon for it starts a fresh one, in a tab of its own even when the ended conversation's terminal had not stopped yet.
A start whose launch line the server could not type ends the session it created, so a retry takes the same name, and says why over the terminal.
Its agent appears in the [Agents panel](#agents-panel) like any other.

Each summon writes what you viewed to the conversation's context pointer, `gui/<port>/ask/<session name base>.json`: the project, and the session and host of the tab you came from.
The conversation's `UserPromptSubmit` hook, `mimux ask context`, hands it to Claude Code with your next prompt after it changed, and with the first prompt of each new conversation, such as after `/clear`, so "this session" means that tab.

The Ask home, `ask` beside the server's database, is the conversations' working directory and holds the persona as `CLAUDE.md` and Claude Code settings as `.claude/settings.json`, which register the hook.
[The persona and the settings](../crates/mimux-gui/src/ask) are built into `mimux-gui`, which writes either file that is missing or differs before each conversation starts, so change them in the repository rather than in the Ask home.

`model` under `[ask]` in Mimux's `config.toml` sets the conversations' model, which the Ask window reads before each conversation starts, so a change applies to the next conversation; [`ASK_MODEL_DEFAULT`](../crates/mimux-models/src/ask.rs) names the model it runs without one.
An invalid `model` starts no conversation until it is corrected, and the window names it over the terminal meanwhile; the conversations already running still show.

```toml
[ask]
model = "claude-opus-5-5"
```

To toggle the Ask window with a key in GNOME, add a custom keybinding in Settings, Keyboard, View and Customize Shortcuts, Custom Shortcuts, whose command is:

```sh
sh -lc 'exec mimux-gui ask toggle'
```

The login shell finds `mimux-gui` on the `PATH` your profile sets, which GNOME's own environment may lack.

The first conversation in a fresh Ask home shows Claude Code's workspace trust dialog with "No, exit" preselected: choose Yes, once on each box, since Enter exits Claude Code, which ends the conversation and minimizes the window.
On an account whose Claude Code settings lack `skipDangerousModePermissionPrompt`, Claude Code may also ask you to acknowledge running without permission prompts.

`just update` stops the quake and Ask windows but leaves the session window running.
A session or quake window from a build older than the `context` action answers no context, so Ask shows the plain conversation for it until that window restarts; the Ask window's log names each window whose context it did not read.
A corrupt `gui/<port>/ask.json` stops the Ask window from starting, as a corrupt `quake.json` stops the quake, and the launch's notification names the file.
Under Wayland, the Ask window can raise itself only with an activation token, and whether GNOME hands one to a custom keybinding's command is untested; the Ask window's log says whether each raise had one.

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
[Configuration reloading](../crates/mimux-gui/src/config_reload.rs) owns the watching, and [its schedule](../crates/mimux-gui/src/config_reload/reload_schedule.rs) decides when a reload runs and whether it applies.

Fonts and padding follow Ghostty 1.3.1's GTK scaling: the display's scale factor times the desktop's text scaling sets the resolution, so each surface measures its font at its own scale.
As in Ghostty, [the surface layout](../crates/mimux-gui/src/surface_layout.rs) leaves the height left after whole rows below the grid unless `window-padding-balance` centers the grid: the first row sits on the top padding, just under the tab row or the Ask window's label row, and the last row stops short of the bottom edge, or of the quake's tab row, by less than a row, so a bar that `window-padding-color` extends to the window's edge, such as a tmux status line, keeps one row's height only at the top.
Without `font-family`, an installed JetBrains Mono, the face Ghostty builds in, renders text, and fontconfig's monospace family stands in when it is missing.
As in Ghostty, `font-style` and its `-bold`, `-italic`, and `-bold-italic` forms pick a named style of the configured families, or with `false` draw that style in the regular faces, and `freetype-load-flags` sets FreeType's hinting.
Nerd Font icons and emoji come from the Symbols Nerd Font, Noto Color Emoji, and Noto Emoji fonts built into the window, as in Ghostty, so they need no installed fonts; [their provenance](../crates/mimux-terminal-renderer/fonts/PROVENANCE) records sources and licenses.
Box-drawing, block, braille, Powerline, and legacy computing characters, underlines, and cursors are drawn to fit the cell rather than taken from a font, as Ghostty draws them.
Every tab starts with the configured colors, palette, and cursor; programs may override them, and resetting the terminal restores them.
Programs show images through the kitty graphics protocol, as `kitten icat` and yazi do, including Unicode placeholder images that scroll with tmux's grid, and animated images play.
Images arrive only inline: a session runs on the server or another host, so the window refuses file, temporary-file, and shared-memory transmissions, whose paths name files on that machine.
Each image draws beneath the cell backgrounds, between them and the text, or above the text by its z-index, as in Ghostty 1.4.0, whose layout the pinned engine computes.
`image-storage-limit` caps the image bytes each screen keeps, and a tab holds GPU textures only for the images its last drawn frame showed, until it closes.
With `background-opacity` below 1, the window drops its own background, as Ghostty's windows do, so a compositor shows the desktop through the terminal, the empty page, the quake's tab row, and the Ask window's label row, which take the same opacity, and through the session window's header and tab row, which are [glass](#agents-panel) over the terminal.
The header, the tab row, the quake's list and notice, the Ask window's label row, and the cards over the terminal take their colors from the configuration rather than the GTK theme, so they read as part of the terminal: the quake's tab row and the Ask window's label row continue its background, at its opacity, cards and lists lift it toward the foreground, text fades the foreground, and the palette's blue, entry 4, marks current and offered rows, as [the window's stylesheet](../crates/mimux-gui/src/style.rs) derives them; a reload restyles them.
The GTK theme still draws stock widgets, such as file dialogs, and the panels, the Agents sidebar, the session window's header and tab row, the session palette, and the task picker keep their smoked glass.

### Settings

The session window's Settings tab runs the [settings picker](#settings-picker), `mimux ghostty settings --section appearance`, on a pseudo-terminal, with the window's port and Mimux configuration.
Ctrl+Comma, Ghostty's `open_config` binding, or the palette's Settings command opens it after the session tabs, or selects it when open; it is never saved, and the desktop's tab changes leave it alone.
Quitting the picker closes the tab, and closing the tab ends the picker; a picker that fails to start or exits with an error leaves the tab stopped, with its output and Reopen.
[The settings program](../crates/mimux-gui/src/window_shell/settings_program.rs) finds `mimux` beside `mimux-gui`, then on `PATH`.

### Settings picker

`mimux ghostty settings` opens the picker in any terminal; `--section profiles`, `--section appearance`, `--section usage`, or `--section pet` opens it on that section.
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
Moving up from the first row selects the tab row, where Left and Right switch between Sessions, Profiles, Appearance, Usage, and Pet and Down returns to the section.
Tab and Shift+Tab switch sections anywhere; outside the Sessions search, 1, 2, 3, 4, and 5 select those sections.
Footer actions respond to clicks, a click on the selected row performs its Enter action, the row's ✕ closes a tab, and the mouse wheel moves the selection.

In Profiles, Space activates the highlighted profile and returns to its sessions.
Enter, P, Right, or a click on `projects ›` opens the highlighted profile's projects: its members in order, then the active projects outside it, filtered by name, ID, or path.
Enter or the row's + and ✕ adds or removes the highlighted project, and Shift+Up and Shift+Down reorder it.
Ctrl+S saves the membership for every client, as the PWA's project manager does, and the window's sessions follow.
Esc clears the filter, then closes the editor and discards unsaved changes.
A save fails when another client changed the profile's projects after the editor read them; saving again replaces that change.

Appearance holds font, size, theme, padding, opacity, a shader stack, shader animation, and the tab title.
Each value comes from the Ghostty configuration until you change it.
Every value but the tab title belongs to one window, as [Saved appearance](#saved-appearance) describes: Editing, the first row, picks whether the rows below it edit the main, quake, or Ask window's, starting with the main window's.
Arrow keys or the row's ◀ and ▶ preview changes after a short debounce; Backspace or a click on `custom ↺` returns a value to the Ghostty configuration.
Ctrl+S saves; R reverts.
Closing the picker reverts unsaved changes, and the preview of a picker that exits without reverting ends.
Tab title applies immediately and has no draft: it is the server's shared tab title setting.

Usage leads with Agent rows, Detailed or Compact, how much the Agents sidebar's rows show; it shows whether or not the server tracks any account.
Once accounts are tracked, Sidebar usage follows, which picks whether the Agents sidebar shows each account's fuller window or its week with the 5-hour share beside it, as [Claude and Codex usage](#claude-and-codex-usage) describes.
It then lists each Claude or Codex account the server tracks, with whether the pet's usage widget and the Agents sidebar show it now and whether it has a current sample.
Arrow keys, Enter, or the row's ◀ and ▶ cycle its choice, an account's being [Show, Hide, or Only when current](pet.md#usage-widget); each saves at once, whether or not the pet runs, without touching the other choices or the pet's other widget settings.
The list follows the server's usage stream and keeps the last accounts while it reconnects; choices saved by another picker appear within a second.

The Pet section controls the running [desktop pet](pet.md#settings-in-mimux-gui): visibility, size, floor, walking range, placement resets, and the usage widget’s appearance and placement.
Changes apply at once; stopped pets are reported in the picker.
`mimux-gui settings` opens or raises the main window on its Settings tab, including when it first restores saved sessions.

Enter or an arrow on Shaders opens the stack editor for the window Editing names.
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

The palette's Appearance command shows or hides the Appearance panel beside the live terminal in the main or quake window; in the quake and Ask windows, Ctrl+Comma toggles it too.
It opens in the window's right-side panel slot; in the main window, the Agents sidebar stays open beside it.
Closing the slot restores the terminal's full width.

Its heading names the window that shows it.
[The grouped editor](../crates/mimux-gui/src/appearance_panel_widget.rs) leads with the Editing row, then the Shaders, Text, Colors, Window, and Tabs groups.
Editing picks the main, quake, or Ask window whose values the groups below it edit, except the tab title every window shares; each opening of the panel starts with the window that shows it, and `•` marks each window whose values the draft changes.
The Shaders group's Stack row reads None while the window runs no shader.
Font and Theme expand into searchable full lists, themes carry color swatches, and the shader stack lists shaders in execution order with their catalog role and a remove action.
Add shader offers the shared catalog; choosing an exclusive role replaces that role's shader.
A stack the panel changes keeps the Ghostty configuration's shaders outside the catalog after the catalog's, each once and as many as fit, except optional (`?`) ones: the chosen stack lists every shader as required, so one whose file went missing would stop them all.
A font, theme, or shader list that fails to read says why and keeps the list read before, when one was.
A `custom ↺` chip returns a field to the user's Ghostty value, and an amber bar marks an unsaved row.

Font, size, theme, padding, opacity, shader stack, and animation form one draft, previewed after a short debounce.
Save or Ctrl+S keeps all draft values; Revert drops them.
Esc collapses an expanded list, then closes the panel.
Closing or replacing the panel reverts its draft as it starts to close and returns the keyboard to the terminal or the open session palette; a closed panel whose revert fails tries it again a few times.
Expanding Font or Theme focuses its search once; later preview and choice-list updates preserve focus the user moved elsewhere.
Tab reaches the native controls, which keep their ordinary keys; Ctrl+S and Esc remain panel shortcuts.
Errors appear in the panel.
Tab title mode applies immediately through the server's shared setting.

### Saved appearance

Saved choices stay in `desktop.json` beside the window's log under `gui/<port>/`, with the current saved or previewed choices generated into one Ghostty configuration for each window: `appearance-main.ghostty`, `appearance-quake.ghostty`, and `appearance-ask.ghostty`.
Each file holds its own window's font, size, theme, padding, opacity, shader stack, animation, and shader rate.
Each window loads its file after the user's Ghostty configuration, so a choice replaces even a list such as `custom-shader`; the user's Ghostty files remain untouched.
A window's value left unset keeps the Ghostty configuration's, and settings saved before each window had its own values apply them to every window.
Inherited values come from that configuration without the overlay.

[Shared appearance transactions](../crates/mimux-gui/src/desktop/appearance/shared.rs) serialize the main window, the quake, the Ask window, and the settings bus through the port's lock.
Each transaction reads the latest saved values and preview owner; profile saves preserve appearance and appearance saves preserve the selected profile.
The quake and Ask windows edit these values even when the main window is absent.
Peer windows follow the same preview, and startup preserves a live peer's preview.
One editor previews at a time: a panel or picker waits until the other saves or reverts.
A window closing reverts previews it owns, and a preview whose owner, the window or picker process that made it, or whose applying window ended, detected by process identity, no longer applies.
A preview file that holds no preview counts as none, and the next transaction removes it.

[The appearance editor](../crates/mimux-gui/src/desktop/appearance.rs) runs these transactions in-process, and [the desktop task](../crates/mimux-gui/src/desktop.rs) runs them for the settings bus. [The panel's choice lists](../crates/mimux-gui/src/appearance_choices.rs) include the configuration's theme directories with swatches, monospace fontconfig families, and the shader catalog the picker offers too.

Shader files come from Ghostty's shader directory, `$XDG_CONFIG_HOME/ghostty/shaders`, which the window only reads.
Set `ghostty.shader_catalog` in Mimux's `config.toml` to a catalog that assigns each file a role and description; a relative path resolves beside the configuration file.
Without a catalog, every shader is an overlay.
[The catalog reader](../crates/mimux-client/src/local_server/shader_catalog.rs) owns the format, the shader directory scan, and their bounds, and [the catalog model](../crates/mimux-models/src/ghostty/shader_catalog.rs) owns roles and selection rules.

### Custom shaders

`custom-shader` files run unchanged, as in Ghostty 1.3.1: the window compiles each with Ghostty's prelude and every Ghostty uniform through glslang and SPIRV-Cross, then runs them in configured order after the terminal draws, each reading the previous one's output as `iChannel0`.
A launch translates the shaders the configuration names while GTK starts, and its configuration's load takes those translations for files whose contents it reads unchanged.
It logs each file it translated.
When a file is missing without a `?` prefix, unreadable, or rejected by the compiler, the window logs why and, as Ghostty does, runs no shader at all, so the terminal draws as without them.
A shader that reads `iTime`, `iTimeDelta`, or `iFrame` animates: the window draws frames from its display's frame clock while `custom-shader-animation` allows it, which `true` does while the terminal has focus and `always` does at all times.
`custom-shader-fps`, which Ghostty does not have, sets how often: at most that many frames a second, the default being 60, at the highest rate that divides the display's refresh evenly, so 48 at 144 Hz, or `off` for every frame the clock offers.
Ghostty has no [Agents sidebar](#agents-panel), [panels](#panels), or glass cards either: while the sidebar, a panel, the [session palette](#session-palette), or the [task picker](#task-picker) shows over the terminal, the window blurs the last shader's picture beneath it every frame, with [the glass passes](../crates/mimux-terminal-renderer/src/opengl/glass.rs), and shaders still see the whole surface as `iResolution`, the grid lying beside the sidebar.
Anything that changes the terminal still draws at once, and time-reading uniforms keep real time; `iFrameRate` stays Ghostty's constant 60.
Other shaders, and every shader under `false`, draw only when the terminal changes.
As in Ghostty 1.3.1, `iSelectionForegroundColor` holds the selection background and `iSelectionBackgroundColor` the selection foreground.
While a shader preview asks the window for cursor motion, the cursor uniforms (`iCurrentCursor`, `iPreviousCursor`, their colors, and `iTimeCursorChange`) follow a cursor that hops between cells near the drawn one at a steady interval, typing a few cells and then jumping, so cursor and trail shaders have motion to draw; the window draws each hop and animates as if focused, and the session's cursor, input, and program stay untouched.
Ending the motion returns the uniforms to the drawn cursor.
[Cursor motion](../crates/mimux-terminal-renderer/src/shadertoy/cursor_motion.rs) owns the hops.
[Shader loading](../crates/mimux-gui/src/custom_shaders.rs) and [the renderer's translation](../crates/mimux-terminal-renderer/src/shadertoy.rs) own these rules.

## Logs, settings, and launcher entries

After startup, the window writes its output, including GTK diagnostics and the warnings its code and libraries trace, to `gui/<port>/main.log` beside the Mimux configuration, the quake window to `gui/<port>/quake.log`, and the Ask window to `gui/<port>/ask.log`.
`MIMUX_LOG`, in the filter syntax the server reads it in, selects more, such as `mimux_gui=info`, which logs each terminal attachment's steps with their durations and each change in whether the window shows; an attachment that is [slow to bring output](../crates/mimux-gui/src/tab_terminal/attachment_timing.rs) logs its steps as a warning without it.
Once a frame first paints the output of a session the window shows, the window logs one line with the milliseconds from its process's start to the end of each launch step, such as GTK's start, reading its sessions, loading the terminal configuration, mapping, starting the renderer, its terminal attaching, and that frame, beside how long loading the configuration, translating custom shaders while GTK starts and within the load, compiling them, and starting the renderer took; a launch [slow to draw that session](../crates/mimux-gui/src/launch_timing.rs) logs it as a warning, which the default filter keeps.
The window remembers its profile in `gui/<port>/desktop.json` there, whether its Agents panel is open, its width, its pinned sessions, and whether its Closed list is open in `gui/<port>/window.json`, and the quake its sessions, the one it showed last, and its profile in `gui/<port>/quake.json`, which a quake reads while ignoring fields it does not know.
The Ask window keeps its conversations' sessions in `gui/<port>/ask.json` and their context pointers in `gui/<port>/ask/`, and the [task picker](#task-picker) its last options and recent values in `gui/<port>/task_picker.json`.
Each launch keeps the previous launch's log as `main.log.1`, `quake.log.1`, or `ask.log.1`.
A window launched without a terminal, as the application launcher, [Mimux Shell](#mimux-shell), and a keybinding launch it, shows a desktop notification with the error that stopped it from starting.

The first launch registers the window with the application launcher under `$XDG_DATA_HOME/applications`, using the window's application id as the entry name, so GNOME Shell shows the Mimux logo and tracks the window as one pinnable app.
The session window also registers the quake's entry, so [Mimux Shell](#mimux-shell) can launch the quake before it ever ran; the quake's and the Ask window's entries stay out of application menus.
The entry runs the launching executable with the same Mimux configuration and port.
A changed entry is rewritten only after the window closes: GNOME Shell keeps an open window bound to the entry it loaded, and a rewrite would separate the window from its pinned launcher.
[Window roles](../crates/mimux-gui/src/window_role.rs) own the application ids, entry names, and log names; [entry encoding](../crates/mimux-wire/src/desktop_entry.rs) owns the entry format.

## Verification

[The GUI integration tests](../crates/mimux-gui-tests/tests) drive the desktop task and a headless window shell against a real server whose multiplexer is a stub executable: [the quake integration tests](../crates/mimux-gui-tests/tests/quake.rs) drive its sessions, [the Ask integration tests](../crates/mimux-gui-tests/tests/ask.rs) its conversations' starts, reuse, ends, context pointers, and home, failed starts and summons, an invalid model, and a server restart and a failed reconnect after it, [the task picker integration tests](../crates/mimux-gui-tests/tests/task_picker.rs) its tasks, each Enter's command and tab, a busy tab, a failing pwf, its remembered options, and the New task row's drafts, adds, retried adds, and adds that outlive their opening, [the agents integration tests](../crates/mimux-gui-tests/tests/agents.rs) the Agents panel's rows, answers, closing and reopening threads, tab opening, also for `mimux-gui open`, and usage, a waiting agent's tab mark, and a tab menu's pin and Show in Agents panel, and [the uploads integration tests](../crates/mimux-gui-tests/tests/uploads.rs) drops and picks into projects and pasted paths.
[The summon context's tests](../crates/mimux-gui/src/summon_context.rs) cover what the session and quake windows publish for the Ask window, and [the tab menu's tests](../crates/mimux-gui/src/window_shell/tab_menu/tests.rs) what each item runs, on a headless window shell.
[The quake dock tests](../crates/mimux-gui-tests/tests/quake_dock.rs) call the quake's dock interface on a private session bus as Mimux Shell does, and `just gui shell-check` drives [Mimux Shell](#mimux-shell) in private headless GNOME Shells; the Ask window's toggle, which reads which window has focus and minimizes, needs a display and a session bus, which the tests do not open; `just gui ask-chrome` draws its label row over invented text on a private display.
