# Quake window

The quake window is a drop-down terminal at the edge of your screen, for quick shells and for answering agents without leaving what you are doing. It docks to the right edge unless you [choose another](#docking).

1. On GNOME, set up [Mimux Shell](#mimux-shell), the extension that docks the quake and gives it a shortcut. On other desktops, [bind a key](#keybindings-on-other-desktops) to `mimux-gui quake`.
2. Press Ctrl+Space, or your own key. The quake opens on the last session it showed, or on a new shell in your home folder.
3. Press Ctrl+Space again to hide it. Everything in it keeps running.

The quake keeps its own list of sessions, separate from your profiles' tabs, and restores those still running when it starts. It also receives every session that belongs to no project, such as a shell opened from an agent's folder.

## Switching sessions

Tabs run along the bottom. Click one to show it, middle-click to remove it from the quake while its session keeps running, and right-click for [the same menu](tabs.md#the-tab-menu) without the new-session and agent items. Quake tabs cannot be dragged.

Ctrl+Shift+T opens a session beside the current one. On a project's tab it is the project's next numbered session. Elsewhere it is a scratch session, one that belongs to no project, in the current folder. Set Ghostty's `tab-inherit-working-directory = false` to start those in your home folder.

Ctrl+Shift+P, or the + button, opens the session list:

| Key | Does |
| -- | -- |
| Up, Down, `k`, `j` | Moves the selection |
| 1 to 9 | Shows a numbered session |
| Enter or Space | Runs the row's action: shows, attaches, or starts a session |
| Left, Right | Picks the computer for a new shell, or the same project on another computer |
| Delete | Removes the tab and keeps the session |
| Ctrl+K or Ctrl+Delete | Kills the session, after asking |
| Esc | Closes the list |

The list offers a new shell in each project, the quake's sessions grouped by computer, and running sessions outside projects that are not in the quake yet. **Attach a running session** opens the full [palette](palette.md). Adding a session there leaves your profile's tabs alone.

A colored band down the left edge means the current session runs on another computer. Those tabs stay connected while the quake is hidden, so they show at once and keep using the network.

## Needs-you inbox

A counter at the end of the tab row shows how many agents wait for you: amber for permissions and questions, coral when only failed turns remain. It covers this computer, your other ones, and [local apps'](../apps.md) items.
Click it to open the inbox, which shows each request and the selected agent's last lines of output.

| Key | Does |
| -- | -- |
| Up, Down, `k`, `j` | Selects a request |
| A, D | Allows once, denies |
| 1 to 9 | Picks an answer |
| R | Retries a failed turn |
| Enter | Opens the agent's session, or shows an app's item in its app |
| S | Opens a shell in the agent's folder |
| Esc | Closes the inbox |

When a request can be answered only in its session, the row says so. The inbox closes by itself once nothing needs you.

Ctrl+Shift+Space jumps straight to the agent that has waited longest. Press it again to move on to the next.

## Startup projects

To open shells in the same projects each time the quake starts, list them by ID or name in Mimux's `config.toml`, up to 16:

```toml
[quake]
startup_projects = ["work", "notes"]
```

Each project gets a scratch session of its own in the project's folder, apart from the session your phone and the session window show. The quake reuses it at later launches while it runs. A startup tab you close opens again at the next launch.
The quake reads the list when it starts, so run `mimux-gui quake stop` and start it again after a change. It skips entries it cannot match to one active project and says why in `quake.log`.

## Docking

Mimux Shell docks the quake where these keys in Mimux's `config.toml` say. The values here are the defaults, and the quake reads them when it starts:

```toml
[quake]
edge = "right"        # top, right, bottom, or left
width_percent = 40    # of the monitor's free area
height_percent = 100
monitor = "primary"   # primary, pointer, or focus
autohide = false
```

At the top or bottom edge, the default is the whole width and 40 percent of the height. An invalid value falls back to its default, and `quake.log` names it.

- `monitor` picks the primary monitor, the one with the pointer, or the one with the focused window. A quake that is already showing stays where it is.
- Drag the inner edge to resize the quake. It remembers the size for each monitor.
- `autohide` hides the quake shortly after you focus another window on its monitor. It waits while you hold a mouse button, so you can drag files onto it.
- To pin the quake above other windows and pause autohide, bind a key to Ghostty's `toggle_window_float_on_top`.

## Mimux Shell

Mimux Shell is the GNOME Shell extension behind the shortcuts, docking, and notifications. It supports GNOME 46, 50, and 51.

### Setting it up

1. Install it. A [release install](../release-installation.md#linux) with `--desktop` includes it, and so does `just install gnome-shell` from a source checkout.
2. Log out and back in, since GNOME loads extensions at login.
3. Turn it on:

   ```sh
   gnome-extensions enable mimux-shell@mimux.github.io
   ```

If you use the `quake-terminal` extension, disable it first, because both dock a terminal. Its settings stay if you go back to it.
After an update, log out and back in to load the new version.

### Shortcuts

| Default key | Does | Setting |
| -- | -- | -- |
| Ctrl+Space | Shows, focuses, or hides the quake, starting it if needed | `toggle-shortcut` |
| Ctrl+Shift+Space | Shows the quake on the agent that has waited longest | `waiting-agent-shortcut` |
| Ctrl+Alt+Space | Opens the next session that needs you | `pending-shortcut` |
| Ctrl+Alt+I | Shows the quake with its inbox | `inbox-shortcut` |

Change one from a terminal:

```sh
gsettings --schemadir ~/.local/share/gnome-shell/extensions/mimux-shell@mimux.github.io/schemas \
  set org.gnome.shell.extensions.mimux-shell toggle-shortcut "['<Control>space']"
```

The same command sets `indicator-always-visible`, which keeps the top bar count when nothing needs you, and `port`, which picks the quake when you run servers on several ports.

### Top bar

A dot in the top bar counts the agents that need you, amber while one waits and coral when only failures remain. A quieter question mark counts finished turns that [ended with a question](agents.md#reviewing-and-closing). A clock means everything left is snoozed. With nothing to show, it hides.

- Hover to preview the next request.
- Click to open it. Click again for the one after.
- Middle-click to show the first one in the quake.
- Right-click for the whole list, where you can answer directly. **Skip** in a row's **…** menu moves a request behind the others. **Snooze** hides it from the count for 5, 15, or 60 minutes, unless that agent asks something new. **Wake now**, under **Snoozed**, brings it back early.

Skip and Snooze affect this desktop until GNOME Shell restarts. Your phone and the quake's inbox keep their own order.

### Notifications

A banner appears when an agent starts waiting. Permissions offer **Allow once** and **Deny**, failures offer **Retry**, and **Open** takes you to the session. Right-click a banner to show its session in the quake.
While you are already in the inbox or on a waiting tab, new requests collect in one quiet summary. Answering anywhere clears the notification.
Finished turns that ask a question appear in the top bar without a banner.
While this computer alerts you, the push notification to your phone [waits about two minutes](../terminal-notifications.md#desk-first).

### In the background

Mimux Shell starts the quake hidden a few seconds after login, and again if it exits, so the first Ctrl+Space is quick. After many failed starts it waits for your next Ctrl+Space.
It keeps the quake on every workspace and out of Alt+Tab, the dash, and the overview, and does the same for a minimized [Ask window](ask.md). It also places mimux-gui's copies on the clipboard, which GNOME otherwise refuses from a window without focus.

Scripts can toggle, show, or hide the quake with `Toggle`, `Show`, and `Hide`:

```sh
gdbus call --session --dest org.gnome.Shell --object-path /io/github/mimux/Shell \
  --method io.github.mimux.Shell1.Toggle {}
```

## Without Mimux Shell

On other desktops, and on GNOME without the extension, the quake is an ordinary window. It does not dock, slide, or hide by itself, and waiting agents show in its counter but not in a top bar or notification. A notice says so once per launch on GNOME.
Use your compositor's window rules to place it, matching its [application ID](launch.md#log-files-and-saved-state).

### Keybindings on other desktops

Bind keys to these commands, using the full path to `mimux-gui` if your compositor does not find it:

- `mimux-gui quake` starts or raises the quake.
- `mimux-gui ask toggle` shows and hides the [Ask window](ask.md).
- `mimux-gui pending` opens the next session that needs you.
- `mimux-gui quake inbox` shows the needs-you inbox.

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

KDE Plasma: in System Settings, open Keyboard, then Shortcuts, choose Add New, then Command or Script, enter the command, and assign its shortcut.

## Without a server

The quake starts even when the Mimux server does not answer. Its panel offers **Retry now**, **Start server**, and **Local shell**, and your sessions return when the server does.

**Local shell**, or Ctrl+Shift+T while the server is away, opens your shell in your home folder, outside Mimux. Your phone and other windows cannot see it, it takes no dropped files, and the quake does not restore it at its next launch. It stays open after the server returns, until you close it. Up to four can be open.
Appearance changes need the server.
