# Keyboard, mouse, and files

mimux-gui handles input as Ghostty 1.4.0 does and reads the same settings, so most habits and `keybind` entries carry over. This page covers the daily basics and the places where the two differ.

## Input

### Selecting and copying

Drag to select, double-click for a word, and triple-click for a line. Ctrl+triple-click selects a command's whole output, Ctrl+Alt+drag selects a rectangle, and Shift+click extends a selection.
Ctrl+Shift+C copies and Ctrl+Shift+V pastes. Selecting text also copies it to the primary selection, which a middle click pastes. Ghostty's `copy-on-select` setting changes that.
Right-clicking a terminal opens no menu.

Some programs handle the mouse themselves, such as tmux with `mouse on`. They then receive clicks, drags, and the wheel. Hold Shift to select text anyway.
If middle-click paste does nothing in GNOME, check that `gtk-enable-primary-paste` is on.

Before pasting text that could run as a command on arrival, the window shows it and asks. Set `clipboard-paste-protection = false` to turn that off.
Programs can write to your clipboard but not read it. On GNOME, install [Mimux Shell](quake.md#mimux-shell) so copies from a window without focus also reach the clipboard.

### Scrolling

The wheel scrolls through earlier output. In a full-screen program that ignores the mouse, such as a pager, it sends arrow keys.
A sideways swipe on a touchpad switches tabs. Set `gtk-horizontal-tab-scroll = false` to send sideways scrolling to programs instead.
Typing returns to the bottom and clears the selection.

### Typing

Dead keys, compose sequences, Ctrl+Shift+U code points, and input method editors work, with the text you are composing underlined at the cursor. Shift+Enter and similar keys reach programs that ask for them.

## Keybindings

Ghostty's default Linux keybindings apply first, then the `keybind` entries in your Ghostty configuration, including sequences such as `ctrl+a>n`, key tables, and `unbind`. A key that no binding uses goes to the program, so your tmux keys keep working.

Several Ghostty actions do something particular to Mimux. Bind any key to the action name to change it:

| Action | Default key | Does |
| -- | -- | -- |
| `toggle_command_palette` | Ctrl+Shift+P | Opens the [palette](palette.md). In the quake, its [session list](quake.md#switching-sessions) |
| `new_tab` | Ctrl+Shift+T | Opens the palette on sessions without a tab. In the quake, starts a session beside the current one |
| `close_tab`, `close_surface` | Ctrl+Shift+W | Closes the tab and keeps the session |
| `next_tab`, `previous_tab` | Ctrl+Tab, Ctrl+Shift+Tab, and also Ctrl+Page Down, Ctrl+Page Up | Switches tabs |
| `goto_tab`, `last_tab` | Alt+1 to Alt+8, Alt+9 | Shows a tab by position, or the last one |
| `move_tab` | Ctrl+Shift+Page Up, Ctrl+Shift+Page Down | Moves the tab within its project |
| `new_split`, in any direction | Ctrl+Shift+O, Ctrl+Shift+E | Opens the [task picker](task-picker.md) |
| `inspector:toggle` | Ctrl+Shift+I | Shows the [Branches panel](branches.md) |
| `toggle_tab_overview` | none | Shows the [Agents sidebar](agents.md) |
| `open_config` | Ctrl+Comma | Opens the [Settings tab](configuration.md#settings). In the quake and Ask windows, the [Appearance panel](configuration.md#appearance-panel) |
| `reload_config` | Ctrl+Shift+Comma | Reloads the Ghostty configuration |
| `toggle_window_float_on_top` | none | [Pins the quake](quake.md#docking) |
| `quit`, `close_window` | Ctrl+Shift+Q, Alt+F4 | Closes the window |

Copying, pasting, font size (Ctrl+=, Ctrl+-, and Ctrl+0), scrolling (Shift+Page Up, Shift+Page Down, Shift+Home, and Shift+End), and full screen (Ctrl+Enter) work as in Ghostty. A font size change applies to every tab in the window.

A few differences from Ghostty:

- Splits, search, jumping between prompts, and opening another window do nothing here, and their keys go to the program. The log lists any such bindings in your configuration.
- `global:` bindings act only while the window has focus. To summon a window from anywhere, use [desktop keybindings](quake.md#keybindings-on-other-desktops).
- The task picker and the Agents and Branches panels exist only in the session window. The Ask window also ignores the tab and palette actions.
- Ctrl+Shift+Space in the quake [jumps to the agent that has waited longest](quake.md#needs-you-inbox), whatever your configuration binds it to.

## Paths in the terminal

Hold Ctrl over a file or folder path in a session's output. A blue box marks it when the path exists, and Ctrl+click opens it on a card over the terminal. Ctrl+right-click opens its folder.
Relative paths start from the folder of the pane under the pointer, and a bare file name finds a single matching file below it. The project's quick-read setting decides which files are offered. The Ask window marks none.

On the card:

- Files open read-only, with highlighted code, rendered Markdown, or images. Folders open as a tree. The back button and Esc return from a file to its tree.
- **Copy path** copies the path, and **Open in app** opens the file in its default application.
- **Open folder** shows the file in your file manager.
- **Open shell here** starts a shell in that folder. From the session window, it opens in the [quake](quake.md).

For a file on another computer, **Open in app** downloads a read-only copy first, and leaving the file cancels the download. Folders there open in the tree, not in your file manager.

### Links

Ctrl+click also opens web links in your browser. What handles the click depends on the session:

| Session | Ctrl+click opens | Ctrl+Shift+click |
| -- | -- | -- |
| herdr-core, on this computer | Web links, `file:` links, and paths that exist, including ones ending in `:line:column` | Selects text, or reaches a program that uses the mouse |
| tmux, on this computer | What your tmux configuration binds. [Mimux's tmux bindings](../platform-installation.md#tmux-bindings) open the same links | Swaps panes, with those bindings |
| On another computer | Web links, and paths the blue box marks | The same as on this computer |

Links open through your desktop's default application. To use a command of your own, set it in Mimux's `config.toml`. It applies from the next click:

```toml
[gui]
open_link = ["my-opener", "open-link"]
```

Your command then receives every Ctrl+click the window answers, as options after those arguments: the link, the row's text, the clicked column, and the terminal's folder. For clicks it does not want, it can run `mimux tmux open-link --platform-opener` with the same options to use the default application.
An invalid setting opens nothing, and the window's [log](launch.md#log-files-and-saved-state) says why.

## Uploading files

Drop files on a terminal, or choose **Upload files…** in the palette. Where they go depends on the session in the tab:

| Session | What happens |
| -- | -- |
| In a project | The files upload to the project's upload folder on the session's computer, and their paths are pasted into the tab |
| Outside every project, on this computer | The files stay where they are, and their paths are pasted |
| Outside every project, on another computer | Refused, since there is no folder for them |

While you drag, a card names the destination, or turns red and says why the drop is refused. Folders, more than 64 files, files over the upload limit, and a second upload while one runs are refused.
Paths are pasted ready for a shell, separated by spaces, with no line break at the end. They reach the tab you dropped on even if you switch tabs meanwhile.

Progress and the result appear at the end of the tab row, and the tooltip lists any failures. If the tab closed or disconnected before the upload finished, the tooltip lists the stored paths. Closing the tab stops its upload.
