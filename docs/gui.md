# mimux-gui

`mimux-gui` is the native Linux terminal that replaces the [Ghostty desktop](ghostty.md); the [specification](planning/specs/MUX-0268-mimux-gui.md) describes its scope.
On Linux, `just update` installs it beside the CLI.

## Launch

```sh
mimux-gui
mimux-gui status
mimux-gui stop
```

Launching requires a running local server, as `mimux up` starts it, using the tmux terminal lifecycle and holding at least one profile.
The window connects with the host credential beside the server's database, as CLI commands do.
When the credential is missing, no server answers on the port, the server rejects the credential, the server does not use tmux, it has no profile, or `--profile` names no profile, the launch prints the reason and exits with a failure status before opening a window.
[Local server discovery](../crates/mimux-client/src/local_server.rs) owns the configuration, database, and port selection shared with the CLI.

`--port` selects another local server, with the CLI's precedence: the flag, `MIMUX_PORT`, `server.port` in Mimux's configuration, then the default.
Each port has one window.
Launching again raises the existing window instead of opening another, forwarding the launcher's activation token, so the shell lets the window take focus.
`--profile NAME` also accepts a profile id; launching again with it switches the running window.

`mimux-gui status` reports whether the port's window runs and its process id.
`mimux-gui stop` asks the window to close, waits until it exits, and succeeds when none runs.
Neither opens a display.
`mimux-gui quake`, `mimux-gui quake status`, and `mimux-gui quake stop` do the same for the port's [quake window](#quake-window).

## Sessions and profiles

The window shows the selected profile's saved tabs, the same tabs the phone and other clients open, and follows their changes.
It opens on the session palette and shows the first saved tab once the tabs are restored; with no saved tab, the palette stays.

The window remembers its profile; its first launch uses the server's active profile.
The header's profile menu switches profiles, as `--profile` does, and its Edit projects item opens the palette's project editor.
Sessions in both profiles keep their tabs and terminals; only sessions entering or leaving the profile open or close tabs.

Each tab names its session and, depending on the shared tab title setting, the title of the program it shows; the PWA's System settings and `mimux settings terminal-tab-title` change that setting.
Neighboring tabs of one project share an underline in the project's color.
A tab on another host carries a badge with the host's name, dimmed while the host does not answer.
A dot marks a tab whose program rang the bell or asked for attention since it was last shown.
Click a tab, or press a tab [keybinding](#keybindings), such as Ctrl+Page Up and Ctrl+Page Down or Alt+1 through Alt+9, to switch tabs.
The shown tab draws its terminal as Ghostty 1.3.1 draws a surface: a blinking cursor blinks while the window is active, and an inactive window shows the cursor hollow.

## Session palette

The new-tab buttons and the `new_tab` and `toggle_command_palette` [keybindings](#keybindings), Ctrl+Shift+T and Ctrl+Shift+P by default, open the palette over the shown terminal, which dims behind it and keeps its size.
The palette takes the keyboard while it shows; the terminal takes it back once the palette closes.
Type part of a session's, project's, or host's name; an exact session name is selected first, then prefixes, other matches in the name, project names, host names, and scattered letters, as in the [Ghostty picker](ghostty.md#profiles-sessions-and-settings), whose [search ranking](../crates/mimux-models/src/terminal_catalog/search.rs) the palette shares.
Sessions lists sessions with a tab or a running multiplexer session; Start new lists sessions Enter would start, such as a project's lowest free numbered session.
Each row names its host, this machine by its host name, and what Enter does: Switch to tab, Reattach a stopped tab, Attach a running session, Start session, or Start on another host.
Each project offers a session on one configured host; Left and Right, or the chip's arrows, move the offer between hosts, and the window remembers the choice for the project.
An offer on a host that stopped answering reads Offline, and Enter shows the SSH error instead of starting it.
Active projects outside the profile follow its members, dimmed and marked outside this profile; Enter adds the project to the profile and opens the session.
Ctrl+Delete or Ctrl+K asks inline before killing a running session, on this machine or through its host's Mimux; Enter or Kill session confirms and Esc keeps it.
Delete, or the row's close button, closes the session's tab and keeps the session.
Esc closes the confirmation, then clears the search, then closes the palette, which stays while no session tab can take its place.
A click runs a row's Enter action, and a click outside the palette acts as Esc.
F5 asks the server for fresh host listings.
Changes run one at a time; searching and moving stay available meanwhile.

Tab switches to Profiles, where Enter uses the highlighted profile and returns to its sessions.
Right, or the row's edit button, opens the profile's projects: its members in order, then active projects outside it, filtered by name, ID, or path.
Enter adds or removes the highlighted project, Shift+Up and Shift+Down reorder members, and Ctrl+S saves them for every client, as the PWA's project manager does.
A save fails when another client changed the members since the editor read them; the editor then reads them again and keeps its changes, so saving again replaces that change.
Esc clears the filter, then leaves the editor and discards unsaved changes.
[The palette keys](../crates/mimux-gui/src/palette_keys.rs) are fixed, since Ghostty has no keybinding actions for them; window keybindings, such as switching tabs, still act while the palette shows.

## Input

The shown tab takes the keyboard, the mouse, and the clipboard as a Ghostty 1.3.1 surface does, with the configured `copy-on-select`, `click-repeat-interval`, `mouse-scroll-multiplier`, and `clipboard-paste-protection` and Ghostty's defaults for the input settings the window does not read; [terminal input](../crates/mimux-gui/src/tab_terminal/user_input.rs) lists them.
Keys reach the program in the encoding it asked for: legacy sequences, xterm's modifyOtherKeys form for keys such as Shift+Enter, or the kitty keyboard protocol.
Every key passes through the GTK input method first, so dead keys, compose sequences, Ctrl+Shift+U code points, and input method editors work; text being composed shows underlined at the cursor in place of the cursor.
Typing clears the selection and returns the view to the bottom.

When the program tracks the mouse, as tmux with `mouse on` does, clicks, drags, and the wheel go to the program; holding Shift selects text over it instead.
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
- `text:`, `csi:`, and `esc:` write their bytes through the [shared input encoder](../crates/mimux-wire/src/terminal/input.rs); `select_all`, `scroll_to_top`, `scroll_to_bottom`, `scroll_page_up`, `scroll_page_down`, `scroll_page_lines`, `reset`, and `ignore` act on the shown terminal.
- The key table actions and `end_key_sequence` work as in Ghostty, with one key sequence and key table stack per window: a reload clears both, and switching tabs ends a sequence, sending its keys to the tab they were typed in.
- `toggle_fullscreen` and `toggle_maximize` change the window, and `close_window` and `quit` close it.

Other Ghostty actions, such as splits, search, and the inspector, do nothing, and unlike Ghostty a binding made only of them leaves its key to the program as if unbound, so those keys reach tmux.
The log lists the configured ones once on a single line, and notes that `global:` bindings act only while the window has focus.

## Closing tabs and the window

Closing a tab, with its close button, a middle click, or the `close_tab` keybinding, Ctrl+Shift+W by default, removes its saved tab on every client and keeps the session running.
While the window is reconnecting to the server, the saved tab stays and its tab returns once the window reconnects.
When a tab's session exits or detaches, the tab stays, shows why it stopped, and offers Reopen, which attaches the session again or starts it in its project when it is missing; its saved tab stays.
A tab whose connection drops shows that it is disconnected and reattaches on its own; Retry now reattaches at once.

Closing the window, `mimux-gui stop`, or losing the server keeps every saved tab and session.
The window closes once its terminals have detached, or after a few seconds.

## Quake window

The quake window is a drop-down terminal docked to the right edge, after the MUX-0269 picks in the [specification](planning/specs/MUX-0268-mimux-gui.md#design).
It is a second window role with its own process, application id `io.github.mimux.Gui.Quake.p<port>`, launcher entry, and log, so GNOME places, raises, and tracks it apart from the session window; [window roles](../crates/mimux-gui/src/window_role.rs) own the names.
GNOME 46 lets no application place its own window or bind a global shortcut, as the [options report](reports/MUX-0268-native-terminal-options.md#upstream-facts) records, so the `quake-terminal` GNOME extension places and toggles it: the extension launches the quake's entry when no quake window runs, docks the window, and hides it by minimizing it.
The quake needs the same running server as the session window and takes no `--profile`.

The quake keeps its own server-backed sessions, independent of every profile's saved tabs and of the session window, and remembers them in `gui/<port>/quake.json`.
At launch it restores those still running and, when none is left, starts a scratch session in the home directory on this machine, named `quake`, then `quake-1`, `quake-2`, and so on.
Its sessions are grouped by machine: this machine's first, then each configured host's in configuration order.
A session leaves the quake when the user closes it or its terminal stops, whether its program exited or its client detached; a session that still runs can be attached again.

The terminal runs to the window's edges, without a title bar, frame, or shadow.
A chip in the top right corner names the shown session's project, session, and machine as a breadcrumb, then its position among the quake's sessions, such as `1 of 3`; an amber dot marks another session that asks for attention, and the chip names a lost server connection or a failed request.
The agent pill the picks place in the chip stays hidden until sessions report agent state ([MUX-0292](planning/plans/MUX-0268.plan.md#after-01)).

Hovering the chip opens the session list in its place, and moving the pointer away closes it, while the terminal keeps the keyboard.
The `new_tab` [keybinding](#keybindings), Ctrl+Shift+T by default, opens the list for the keyboard, and `toggle_command_palette`, Ctrl+Shift+P, opens or closes it.
The list holds the quake's sessions by machine, numbered for the digit keys; the `quake` sessions running on any machine that the quake does not show, which Enter attaches; a new session on this machine and on each configured host, where a host that does not answer shows why; and Attach a running session, which opens the [session palette](#session-palette) over the quake.
That palette lists every active project's sessions alike, and opening one adds it to the quake without saving a profile tab or changing the profile; its Profiles page chooses which profile's projects come first, starting from the one the session window remembers.
In the list, Up and Down or `k` and `j` move, Enter runs the row, 1 through 9 show a session, Delete closes the selected session and keeps it running, and Esc closes the list; window keybindings such as `goto_tab`, `next_tab`, and `close_tab` act on the quake's sessions.
While the quake holds no session, the list stays open.
[The quake task](../crates/mimux-gui/src/quake.rs), [its list](../crates/mimux-gui/src/quake/list.rs), and [its keys](../crates/mimux-gui/src/quake_keys.rs) own these rules.

The extension's shortcut hides a quake that has focus, and the application cannot see that key, so pressing the shortcut again while holding its modifier hides the quake instead of opening the session list as the pick describes; hover the chip or use the keybindings above.

### Pointing quake-terminal at the quake

Do this on each box after `just update` installed a `mimux-gui` with the quake role:

1. Launch the session window, or run `mimux-gui quake` and then `mimux-gui quake stop`, once, so the quake's entry `io.github.mimux.Gui.Quake.p<port>.desktop` exists under `$XDG_DATA_HOME/applications`, where `<port>` is the server's port. The entry stays out of application menus, since only the extension should launch the quake: it tracks only a quake window it launched, so a quake started elsewhere stays unplaced until it closes.
2. Point the extension at the entry. Its preferences list only applications shown in menus, so set the key directly; the schema ships inside the extension:

   ```sh
   gsettings --schemadir ~/.local/share/gnome-shell/extensions/quake-terminal@diegodario88.github.io/schemas \
     set org.gnome.shell.extensions.quake-terminal terminal-id 'io.github.mimux.Gui.Quake.p<port>.desktop'
   ```

3. Keep the right-edge placement, `horizontal-alignment` 2 with `horizontal-size` and `vertical-size` as before, and leave `launch-args-map` without an entry for the quake's id, since its entry already starts the quake.
4. Close a quake window the extension still tracks, such as a system Ghostty quake, so its next toggle launches the new entry.

## Configuration

The window reads the ordinary Ghostty configuration when it starts, so system Ghostty windows and mimux-gui share one set of files.
It loads `config` and then `config.ghostty` from `$XDG_CONFIG_HOME/ghostty`, their `config-file` includes, and the selected theme from that directory's `themes` or the `themes` of the Ghostty installation on `PATH` (or `GHOSTTY_RESOURCES_DIR`).
The window always uses a dark style, so a `light:…,dark:…` theme uses its dark theme.
[The configuration models](../crates/mimux-models/src/ghostty/config.rs) list the supported keys.
The log warns, with file and line, about keys Ghostty 1.3.1 does not know, invalid values, and unreadable files, and names on one line the Ghostty settings the window does not apply, so a full Ghostty configuration does not bury real problems.

The window reloads the configuration once its files stop changing for a moment, and on the `reload_config` keybinding.
It watches every file it read or looked for, including missing default files, optional includes, theme files, and custom shaders, so creating or editing any of them reloads.
A reload applies fonts, colors, the palette, padding, the cursor, background opacity, custom shaders, keybindings, and input settings to every tab and to tabs opened later, as Ghostty's reload does: programs keep colors they set themselves, a font size a keybinding chose stays, and a key sequence or key table in progress ends.
A reload whose font does not load keeps the previous configuration.
[Configuration reloading](../crates/mimux-gui/src/config_reload.rs) owns the watching.

Fonts and padding follow Ghostty 1.3.1's GTK scaling: the display's scale factor times the desktop's text scaling sets the resolution, so each surface measures its font at its own scale.
Without `font-family`, an installed JetBrains Mono, the face Ghostty builds in, renders text, and fontconfig's monospace family stands in when it is missing.
Nerd Font icons and emoji come from the Symbols Nerd Font, Noto Color Emoji, and Noto Emoji fonts built into the window, as in Ghostty, so they need no installed fonts; [their provenance](../crates/mimux-terminal-renderer/fonts/PROVENANCE) records sources and licenses.
Box-drawing, block, braille, Powerline, and legacy computing characters, underlines, and cursors are drawn to fit the cell rather than taken from a font, as Ghostty draws them.
Every tab starts with the configured colors, palette, and cursor; programs may override them, and resetting the terminal restores them.
With `background-opacity` below 1, the window drops its own background, as Ghostty's windows do, so a compositor shows the desktop through the terminal and the empty page.

### Custom shaders

`custom-shader` files run unchanged, as in Ghostty 1.3.1: the window compiles each with Ghostty's prelude and every Ghostty uniform through glslang and SPIRV-Cross, then runs them in configured order after the terminal draws, each reading the previous one's output as `iChannel0`.
It logs each file it translated.
When a file is missing without a `?` prefix, unreadable, or rejected by the compiler, the window logs why and, as Ghostty does, runs no shader at all, so the terminal draws as without them.
A shader that reads `iTime`, `iTimeDelta`, or `iFrame` animates: the window draws a frame on every tick of its display's frame clock while `custom-shader-animation` allows it, which `true` does while the terminal has focus and `always` does at all times.
Other shaders, and every shader under `false`, draw only when the terminal changes.
As in Ghostty 1.3.1, `iSelectionForegroundColor` holds the selection background and `iSelectionBackgroundColor` the selection foreground.
[Shader loading](../crates/mimux-gui/src/custom_shaders.rs) and [the renderer's translation](../crates/mimux-terminal-renderer/src/shadertoy.rs) own these rules.

## Logs, settings, and launcher entries

After startup, the window writes its output, including GTK diagnostics, to `gui/<port>/main.log` beside the Mimux configuration, and the quake window to `gui/<port>/quake.log`.
The window remembers its profile in `gui/<port>/desktop.json` there, and the quake its sessions and profile in `gui/<port>/quake.json`.
Each launch keeps the previous launch's log as `main.log.1` or `quake.log.1`.

The first launch registers the window with the application launcher under `$XDG_DATA_HOME/applications`, using the window's application id as the entry name, so GNOME Shell shows the Mimux logo and tracks the window as one pinnable app.
The session window also registers the quake's entry, which stays out of application menus, so the quake extension can launch the quake before it ever ran.
The entry runs the launching executable with the same Mimux configuration and port.
A changed entry is rewritten only after the window closes: GNOME Shell keeps an open window bound to the entry it loaded, and a rewrite would separate the window from its pinned launcher.
[Window roles](../crates/mimux-gui/src/window_role.rs) own the application ids, entry names, and log names; [entry encoding](../crates/mimux-wire/src/desktop_entry.rs) is shared with the Ghostty desktop.

## Verification

`just gui launch` checks launching, startup errors, logging of an invented Ghostty configuration, raising with an activation token, status and stop, log rotation, launcher entries, the startup palette, the tab row restored from saved tabs that the CLI seeds, the shown tab's text in the configured colors, an invented custom shader animating the surface, the palette opened with Ctrl+Shift+T over the dimmed terminal and switching tabs from a typed search, tab keybindings, an edit of the configuration reloading its background and keybindings, and then the quake window beside the session window: its entry, application id, scratch sessions, edge-to-edge terminal with the corner chip, the session list opening on hover and on Ctrl+Shift+T and starting another session, status and stop, and the profile's saved tabs left as they were, against an isolated server on a private X display; see [native verification](agents/verification.md#native-platforms).
Stub `tmux` and `ssh` executables stand in for the seeded sessions and the ones the quake starts, so no multiplexer server starts outside the check's scope.
The extension's placement and toggling need GNOME Shell, which the recipe does not start; [the quake integration tests](../crates/mimux-gui-tests/tests/quake.rs) drive its sessions against a real server.
The recipe covers X11; checking Wayland raising needs a private headless compositor, such as `mutter --headless`, which it does not start.

`just gui input` drives a `dev-terminal` window with synthetic X11 keyboard and pointer input on a private display, against an invented recorder program that echoes nothing and an invented tmux configuration with mouse mode and root-table keys; [its recipe](../just/gui.justfile) lists the keys, compositions, pointer reports, selections, pastes, focus changes, keybindings, configuration reloads, and keys passing through to tmux it checks.
Wayland input, including input methods through `text-input-v3`, needs a private headless compositor, which neither recipe starts.
