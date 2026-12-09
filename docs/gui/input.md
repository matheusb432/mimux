# Input, keybindings, paths, and uploads

## Input

The shown tab takes the keyboard, the mouse, and the clipboard as a Ghostty 1.4.0 surface does, with the configured `copy-on-select`, `click-repeat-interval`, `mouse-scroll-multiplier`, `clipboard-paste-protection`, and `mouse-shift-capture` and Ghostty's defaults for the input settings the window does not read; [terminal input](../../crates/mimux-gui/src/tab_terminal/user_input.rs) lists them.
Keys reach the program in the encoding it asked for: legacy sequences, xterm's modifyOtherKeys form for keys such as Shift+Enter, or the kitty keyboard protocol.
As in Ghostty 1.4.0, a key XKB turns into a modifier Ghostty has no key for, such as AltGr's `ISO_Level3_Shift` on the right Alt key or a Delete key remapped to `Mode_switch`, sends no key of its own rather than the key it sits on, so a program that asks the kitty keyboard protocol to report every key does not read AltGr as Right Alt.
Every key passes through the GTK input method first, so dead keys, compose sequences, Ctrl+Shift+U code points, and input method editors work; text being composed shows underlined at the cursor in place of the cursor, over exactly the cells it takes, shifted left to end on the last column when it would run past it.
As in Ghostty 1.4.0, the input method learns where the cursor's line is at each key press, when a composition starts or changes, and when the terminal gains focus, so candidate lists and pickers, such as IBus's emoji picker, open above or below the line rather than over it.
Typing clears the selection and returns the view to the bottom, and output that rewrites the selected text, as `clear` does, drops the selection.

When the program tracks the mouse, as tmux with `mouse on` does, clicks, drags, and the wheel go to the program; holding Shift selects text over it instead, unless `mouse-shift-capture` sends Shift-modified clicks to the program.
As in Ghostty, `false` and `true` choose for programs that do not ask through XTSHIFTESCAPE, and `never` and `always` ignore what they ask.
Otherwise a drag selects cells, a double click selects a word, a triple click selects a line, or the command's output with Ctrl or Super held, and holding Ctrl or Super with Alt drags a rectangle.
Dragging past the top or bottom edge scrolls the selection along.
A finished selection is copied as `copy-on-select` asks, with Ghostty 1.4.0's values: `primary`, the default, copies it to the primary selection, which a middle click pastes; `clipboard` to the system clipboard; `both` to both; and `none` nowhere, while `true` stands for `primary` and `false` for `none`.
Shift+click extends a selection.
With GNOME's `gtk-enable-primary-paste` off, a middle click goes nowhere, even to a program that tracks the mouse, so no middle click pastes, tmux's default middle-click paste of its buffer included; this differs on purpose from Ghostty 1.4.0, which skips only its own paste and sends the click to such a program.
The wheel scrolls back through the output, or sends arrow keys to a program on the alternate screen, such as a pager.
A wheel notch moves `mouse-scroll-multiplier`'s `discrete` rows and a high-resolution wheel's fraction of a notch that fraction of them, while a touchpad moves by the distance it travels, scaled by `precision`.
A notch moves the same rows at any display scale, unlike in Ghostty 1.4.0, which multiplies notches by the monitor's scale, so that at 200% each moves twice the rows.

A horizontal scroll, such as a tilted wheel's, reaches a program that tracks the mouse as wheel-left and wheel-right presses, as in Ghostty 1.4.0, and does nothing elsewhere.
A touchpad's horizontal swipe switches tabs instead while `gtk-horizontal-tab-scroll` is on, its default, whether or not the program tracks the mouse: leftward to the next tab and rightward to the previous, stopping at the tab row's ends; [the tab swipe](../../crates/mimux-gui/src/terminal_input/tab_swipe.rs) owns how far a swipe travels per tab.
A wheel sends a press per notch, a high-resolution wheel's fractions adding up to one, and with `gtk-horizontal-tab-scroll` off a touchpad sends a press per cell width it travels.
Ghostty 1.4.0 instead rounds each horizontal scroll on its own, multiplied by the monitor's scale, so it drops a high-resolution wheel's fractions below half a notch and sends a touchpad's swipe as a press per pixel, which floods a program such as Neovim with sideways scrolls; mimux-gui counts both as Ghostty's core counts a precision horizontal scroll.

Pastes reach programs that enable bracketed paste framed as pastes.
Unless `clipboard-paste-protection` is `false`, a paste asks for confirmation first and names what it holds: a line break for a program without bracketed paste, which that program may run as it arrives, or else the sequence that ends a bracketed paste.
Ghostty asks about that sequence too, although a paste sends its escape as a space, so it cannot end the brackets early.
Programs may replace the clipboard or the primary selection, through OSC 52 or the writes of Kitty's clipboard protocol (OSC 5522), which store their `text/plain` content and refuse a write without one; `clipboard-write-limit-bytes` caps a Kitty write as in Ghostty 1.4.0.
Programs cannot read the clipboard through either protocol.
Unlike Ghostty 1.4.0, a paste reaches a program that enables Kitty paste events (mode 5522) as ordinary paste input, not as an event whose content the program then reads through Kitty's clipboard protocol: tmux 3.8 passes neither that mode nor the protocol to the window, and herdr-core, which passes both, answers the program's read with a refusal of its own before the window could, so the paste would be lost.
herdr-core also answers a Kitty clipboard write with ENOSYS itself, ahead of the window's answer, although the window still stores the text.
Programs that enable visibility reports (mode 2033) learn when the tab hides and shows, by the same [window visibility](tabs.md#closing-tabs-and-the-window) that stops a hidden tab from sizing its session, as Ghostty 1.4.0 reports its surface's occlusion; tmux 3.8 does not pass the mode to the window, so the reports reach programs on herdr-core tabs, which pass it.
A copy, whether a keybinding's, a finished selection's, a program's, or Copy path's, reaches other applications through [Mimux Shell](quake.md#mimux-shell) when it runs, since GNOME's compositor takes a window's own copy on Wayland only while the window has keyboard focus and input newer than another application's copy, and drops it otherwise: a program's copy while the window is hidden or another application has focus, or after another application copied and focus returned through Alt+Tab or a shortcut, would vanish.
Without Mimux Shell, as on other desktops or until GNOME Shell loads a Mimux Shell that copies, the window copies through GTK, with those limits on GNOME; [the desktop clipboard](../../crates/mimux-gui/src/desktop_clipboard.rs) owns the choice.
Programs that ask for focus reports learn when the window or tab gains and loses focus.
Ctrl+Shift+C copies a selection and Ctrl+Shift+V pastes, as Ghostty's default keybindings do; right clicks show no menu.

## Keybindings

Keys the input method lets through meet Ghostty 1.4.0's keybindings before the program: Ghostty's default Linux bindings with the configuration's `keybind` entries applied as Ghostty applies them, including `unbind`, `clear`, key sequences such as `ctrl+a>n`, key tables, `chain=`, and the `all:`, `global:`, `unconsumed:`, and `performable:` prefixes.
A key no binding claims reaches the program, so tmux receives every key Ghostty passes on, such as its prefix, root-table keys like a scratch popup toggle, and keys a configuration unbinds; a key Ghostty binds does not reach it.
[The keybindings](../../crates/mimux-gui/src/keybindings.rs) own the defaults, the matching, and how each action maps onto the window:

- In the quake window, Ctrl+Shift+Space is a fixed key that jumps to the agent that waited longest, as its [needs-you inbox](quake.md#needs-you-inbox) describes; it acts before the configuration's keybindings, so it shadows any `keybind` entry for the chord and never reaches the program. The sheet's own keys are fixed too.
- `new_tab` and `toggle_command_palette` open the session palette, `new_tab` on the sessions without a tab; the toggle also closes it. In the quake window, the toggle opens and closes its session list, and `new_tab` starts a session beside the shown tab, as [the quake window](quake.md#quake-window) describes. The Ask window does nothing for them, nor for `close_tab` and `open_config`.
- `close_tab` and `close_surface` close tabs, as the close button does; `previous_tab`, `next_tab`, `last_tab`, and `goto_tab` switch tabs, and count as performed only when the shown tab changes, so with one tab a `performable:` binding's key reaches the program.
- `move_tab`, Ctrl+Shift+Page Up and Ctrl+Shift+Page Down by default, moves the shown tab by its offset within its project's run, wrapping around the run's ends, and saves the order as a [drag](tabs.md#sessions-and-profiles) within the run does; it counts as performed only when the tab moves, so the key reaches the program from a tab outside every project, the only tab of its run, the Settings tab, and the quake and Ask windows.
- `copy_to_clipboard` copies the selection as plain text in every format and performs only with a selection, so the default Ctrl+Shift+C, or a `performable:ctrl+c` binding, sends its key otherwise; `paste_from_clipboard` and `paste_from_selection` paste when the clipboard holds text.
- `increase_font_size`, `decrease_font_size`, `reset_font_size`, and `set_font_size` resize the font of every tab in the window.
- `reload_config`, Ctrl+Shift+Comma by default, reloads the [configuration](configuration.md#configuration).
- `open_config`, Ctrl+Comma by default, opens the [Settings tab](configuration.md#settings), or selects it when open; the quake and Ask windows, which have none, toggle their [Appearance panel](configuration.md#appearance-panel) instead.
- `text:`, `csi:`, and `esc:` write their bytes through the [shared input encoder](../../crates/mimux-wire/src/terminal/input.rs), each `\xNN` escape in `text:` as the single byte it names; `select_all`, `scroll_to_top`, `scroll_to_bottom`, `scroll_page_up`, `scroll_page_down`, `scroll_page_lines`, `reset`, and `ignore` act on the shown terminal.
- The key table actions and `end_key_sequence` work as in Ghostty, with one key sequence and key table stack per window: a reload clears both, and switching tabs ends a sequence, sending its keys to the tab they were typed in.
- `toggle_fullscreen` and `toggle_maximize` change the window, and `close_window` and `quit` close it.
- `toggle_tab_overview`, which Ghostty binds to no key by default, opens and closes the [Agents panel](agents.md#agents-panel); the quake and Ask windows ignore it.
- `inspector:toggle`, Ctrl+Shift+I by default, opens and closes the [Branches panel](branches.md) in place of Ghostty's inspector; the quake and Ask windows ignore it.
- `new_split`, in any direction, Ctrl+Shift+O and Ctrl+Shift+E by default, opens and closes the [task picker](task-picker.md#task-picker); the quake and Ask windows ignore it.

Other Ghostty actions, such as the other split actions, search, `jump_to_prompt` on Ctrl+Shift+Up and Ctrl+Shift+Down, and `inspector`'s other parameters, do nothing, and unlike Ghostty a binding made only of them leaves its key to the program as if unbound, so those keys reach tmux.
The log lists the configured ones once on a single line, and notes that `global:` bindings act only while the window has focus.

Plain Enter over a [stopped or disconnected tab's card](tabs.md#closing-tabs-and-the-window) runs the card's action before the input method and keybindings see it.

## Paths in the terminal

Hold Ctrl over a path in the shown session's output and, once the session's machine confirms it, a soft blue box marks its cells and the pointer turns into a hand.
The session's machine resolves the path as [terminal path resolution](../agents/terminal/activity.md#activity-and-quick-read) describes, so relative paths follow the directory of the tmux pane under the pointer, a file named without its folder opens when one file of that name beneath that directory ranks first, sessions on configured hosts resolve on that host, and only files the project's quick-read setting allows are marked; folders are marked unless the project turns quick-read off.
Ctrl+click on a marked path opens it, and Ctrl+right-click opens its folder; neither reaches the terminal.
A file's folder opens in the desktop's file manager with the file selected, and a folder opens in its default application; on a configured host, whose folders this machine's desktop cannot open, the file's folder or the folder opens as a tree in the viewer instead.
The quake marks and opens paths as the session window does; the Ask window marks none.

Other Ctrl+clicks follow the session's machine and multiplexer.
On a tmux tab on this machine they reach tmux, whose configuration answers them: with [Mimux's tmux bindings](../platform-installation.md#tmux-bindings), Ctrl+click opens links as the link opener below does, and Ctrl+Shift+click swaps panes.
On a herdr-core tab on this machine, in any window, a click with Ctrl alone never reaches the program: on its release [the link opener](../../crates/mimux-gui/src/link_opener.rs) opens the hyperlink a program attached to the clicked cell (OSC 8), else the web link, `file:` link, or path written under the pointer, as tmux's `C-MouseUp1Pane` binding does; each click of a double or triple click opens again.
A relative path resolves against the folder of the terminal the tab shows, its session's or, while Alt+w shows it, its [scratch's](tabs.md#sessions-and-profiles), and one starting with `~/` against the home folder; a `:line` or `:line:column` after a path, as compilers and grep print, is left out, and a path opens only when it exists.
Ctrl+Shift+click on a herdr-core tab selects text or reaches the program as Shift+click does, since its tab has no panes to swap.
On a tab on a configured host, whichever multiplexer keeps it there, a click with Ctrl alone never reaches the program either: the link opener opens only web links, on this machine, since that tab's paths and `file:` links name the host's files and only marked paths open them; Ctrl+Shift+click acts as on this machine's tabs of the same multiplexer.

The link opener hands the link or path to the desktop's default application through an opener such as `xdg-open` or `gio open`, or `open` on macOS.
`open_link` under `[gui]` in Mimux's `config.toml` names a command to run instead, a program or a list of a program and its first arguments, which then receives every Ctrl+click the window answers, whether or not it names a link, as [options after those arguments](../../crates/mimux-models/src/terminal/link_click.rs): the cell's hyperlink, the row's text and the clicked column, and the terminal's folder on this machine's tabs, or on another host's tabs a flag saying to open only web links.
A command that hands some clicks back to Mimux passes the options it received to `mimux tmux open-link --platform-opener`, which opens them through the desktop's default application.

```toml
[gui]
open_link = ["my-opener", "open-link"]
```

The window reads the setting at each click, so a change applies to the next one; an invalid setting opens nothing, and the window's log names it, and receives what a failing opener writes to its error output.
[The shared opener](../../crates/mimux-client/src/local_server/open_link.rs) owns both ways of opening, how long a click waits for its opener before leaving it running, and how many configured commands may run inside one another, and `mimux tmux open-link`, which Mimux's tmux bindings run, follows the same setting.

A path opens on a card over the dimmed terminal: a file in the read-only viewer, and a folder as a tree listing its subfolders and the files quick-read allows, folders first.
Clicking a subfolder opens it beneath itself, and clicking a file opens it in the viewer, whose back button and Esc return to the tree.
The viewer shows highlighted text, rendered Markdown or its source, and images; its editor-style tab names the file, and the row below shows its path, kind, and byte length.
Markdown's web links open externally, document anchors scroll within the preview, and relative file links open in the same viewer, following the [shared link rules](../agents/files.md#html-and-markdown-previews).
Copy path copies the shown file's or folder's path; Open in app opens it in its default application, and a file's Open folder opens the desktop's file manager on its folder with the file selected.
Open shell here closes the card and starts a shell in the shown folder, or the shown file's folder, on the session's machine: in the quake, as a tab right after the one the card opened from, and from the session window, in the [quake window](quake.md#quake-window), which keeps the sessions outside every project.
When the application or a web link does not open, the path bar or the tree's header says why while the file or folder still shows.
On another host, Open in app reads the whole file through that host's Mimux, as the viewer reads, into a read-only copy in its own private folder under this machine's cache, and opens the copy; the path bar says it is copying, or why the copy failed, and leaving the file or closing the card cancels it.
[The copies](../../crates/mimux-gui/src/remote_file_copies.rs) own their folder and how many it keeps, and another host's folders offer no Open in app, nor its files Open folder.
Unavailable files show their read error, and files without a preview still offer Open in app and their path.
Esc or the close button closes the card from the tree or from a file opened directly, as does a click outside it; the keyboard returns to the terminal, and showing another tab closes the card.
In a narrow window, such as a narrow quake, the card keeps a slimmer margin, its headers drop the Esc hints, the file's name from its tab, which the path below ends with, the file's kind and size, and the folder's path, which its name's tooltip keeps, and their actions scroll sideways when they still do not fit.

## Uploading files

Drop files from another application on the shown terminal, in the session, quake, or [Ask](ask.md#ask-window) window, or choose them with the palette's Upload files…; the session the tab shows decides where they go:

- A session in a project uploads them one at a time into the project's current upload folder on the session's own machine, through that host's Mimux for a session on another host, as [the Files guide](../agents/files.md#browsing-and-uploads) describes, then pastes their stored paths into that tab.
- A session on this machine outside every project receives the files' own paths at once, without uploading.
- A session on another host outside every project refuses them, since that host has no folder for them.

Paths are pasted shell-escaped and separated by spaces, without a line break, as [any paste](#input), so a path with a line break asks for confirmation first; the terminal that receives them takes the keyboard back when it shows, unless the palette, the quake's session list, or another control holds it.
They reach the tab the files landed on even when another tab shows by the time the upload finishes; a failed file is left out and named in the status.
Only an attached terminal takes them, since a reconnecting one drops input: when the tab closed, stopped, or is reconnecting by then, the status names why and its tooltip lists the stored paths.
Closing that tab stops its upload, since no terminal is left to take the paths: the file uploading and those after it count as stopped.
Folders, files beyond the upload limit, a stopped tab, too many files at once, and a second upload while one runs are refused, and so are files whose own paths a reconnecting terminal would receive.

While files hover over the terminal, the terminal dims under a card in the terminal's colors that counts the files and names the project, its machine, and on this machine the folder they land in; on another host it names only the project and host, since that host resolves its own copy of the project's upload setting; a refused drop turns the card red with the reason.
An upload's progress and then its result show at the tab row's end and fade after a few seconds; the tooltip lists each failure.
[Uploads](../../crates/mimux-gui/src/window_shell/uploads.rs) own the decisions and texts, and [the desktop's uploads](../../crates/mimux-gui/src/desktop/uploads.rs) read the destination and send the files.
