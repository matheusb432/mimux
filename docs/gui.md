# mimux-gui, the Linux terminal

`mimux-gui` is a native Linux terminal for the sessions Mimux keeps running on your computer, the same ones you open on your phone.
It reads your Ghostty configuration, so your fonts, colors, and keybindings carry over, and it works without Ghostty installed.

![The mimux-gui window: a row of project tabs across the top, the Agents sidebar on the left with one agent waiting for permission, and a terminal running Claude Code](gui/window.png)

## Install and start

1. Install it with Mimux: run `bash ~/Downloads/install.sh --desktop` from a [release](release-installation.md#linux), or `just install gui` from a [source checkout](platform-installation.md#building-from-source). It needs GTK 4.14, libadwaita 1.5, and OpenGL 4.3. [Software rendering](gui/configuration.md#software-rendering) covers computers without a suitable GPU driver.
2. Start the server with `mimux up`.
3. Run `mimux-gui`. The first launch also adds **Mimux** to your application launcher.

## Your first launch

The window opens on the session palette, a search over your projects and running sessions. A session is a terminal that tmux or herdr-core keeps running after you close its tab or the window.
Pick a project and press Enter to start its session in a tab. With no project yet, choose **New project…** and give it a folder. Later launches bring your tabs back.

If the window asks you to choose tmux or herdr-core or to create a profile, follow [Finish setup](gui/launch.md#finish-setup). If it says **The Mimux server isn't running**, choose **Start server**.

The tabs across the top belong to a profile, a named group of projects. The buttons above them open the Agents sidebar, switch profiles, open a new tab, open the palette, and show the Branches panel. Hover over the last three for their keys.

## Keys and mouse

These are the defaults. Your Ghostty `keybind` entries [change them](gui/input.md#keybindings).

| Key | Does |
| -- | -- |
| Ctrl+Shift+P | Opens the palette: every session, plus commands such as Settings |
| Ctrl+Shift+T | Opens a new tab |
| Ctrl+Shift+W | Closes the tab and keeps its session running |
| Ctrl+Tab, Ctrl+Shift+Tab | Next tab, previous tab |
| Alt+1 to Alt+8, Alt+9 | A tab by position, the last tab |
| Ctrl+Shift+C, Ctrl+Shift+V | Copy, paste |
| Ctrl+Shift+I | Shows the Branches panel |
| Ctrl+Shift+O | Opens the task picker, to start an agent on a pwf task |
| Ctrl+Comma | Opens Settings |
| Ctrl+Enter | Full screen |

- Middle-click a tab to close it, right-click it for its menu, and drag it to reorder it.
- Hold Ctrl over a file path or link in the output, then click to open it.
- Select text by dragging. In a program that uses the mouse itself, such as tmux with its mouse support on, hold Shift while you drag.
- Drop files on a terminal to [upload them to its project](gui/input.md#uploading-files) and paste their paths.

mimux-gui has no splits, scrollback search, or second session window. Use tmux for panes and search.

## Settings and themes

Press Ctrl+Comma for the Settings tab, which opens on **Appearance**: font, size, theme, padding, opacity, and shaders, with a live preview.
Everything else a Ghostty configuration sets comes from `~/.config/ghostty/config`, and mimux-gui picks up changes as you save the file. Mimux's own options, such as where the quake docks, are in `~/.config/mimux/config.toml`.
See [Configuration](gui/configuration.md) for theme folders and every option.

## Guides

| Page | What it covers |
| -- | -- |
| [Starting mimux-gui](gui/launch.md) | Commands, first-time setup, a server that does not answer, and logs |
| [Tabs and profiles](gui/tabs.md) | What the marks on tabs mean, reordering, and what closing a tab does |
| [Session palette](gui/palette.md) | Finding, starting, and killing sessions, here and on other computers |
| [Projects and profiles](gui/catalog-editor.md) | Creating and editing them, with their icons and colors |
| [Keyboard, mouse, and files](gui/input.md) | Selection, clipboard, keybindings, clickable paths, and uploads |
| [Agents sidebar](gui/agents.md) | Following and answering Claude Code and Codex, and your plan usage |
| [Branches panel](gui/branches.md) | Which projects need a push or a pull |
| [Task picker](gui/task-picker.md) | Starting agents on pwf tasks |
| [Quake window](gui/quake.md) | A drop-down terminal at the screen edge, and the GNOME extension that docks it |
| [Ask window](gui/ask.md) | Claude Code conversations about the project in front of you |
| [Git window](gui/git.md) | Diffs, commits, and pushes in a window of their own |
| [Configuration](gui/configuration.md) | Settings, themes, shaders, and software rendering |
| [Panels and motion](gui/panels.md) | How menus and side panels behave, and how to turn animations off |
