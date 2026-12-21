# Starting mimux-gui

Run `mimux-gui`, or choose **Mimux** in your application launcher once it has run for the first time. It opens the session window, or raises it when it is already open.
It needs a [running server](../platform-installation.md#setup) that uses tmux or herdr-core, and a profile. If either is missing, the window [helps you set it up](#finish-setup).

## Commands

| Command | Does |
| -- | -- |
| `mimux-gui` | Opens or raises the session window |
| `mimux-gui --profile NAME` | Does the same and switches to a profile, by name or ID |
| `mimux-gui open SESSION` | Shows a session in its tab, opening one if needed. Add `--host HOST` for another computer's session |
| `mimux-gui pending` | Opens the next session with an agent that needs you, and leaves the desktop alone when none does |
| `mimux-gui settings` | Opens the [Settings tab](configuration.md#settings) |
| `mimux-gui quake` | Opens the [quake window](quake.md). `quake open SESSION` adds a session to it, and `quake inbox` shows the [agents that need you](quake.md#needs-you-inbox) |
| `mimux-gui ask` | Opens the [Ask window](ask.md). `ask toggle` shows and hides it |
| `mimux-gui git` | Opens the [git window](git.md) |
| `mimux-gui status`, `mimux-gui stop` | Reports or closes the session window. `quake`, `ask`, and `git` take both too |

`mimux-gui open` sends a session that belongs to no project to the quake window. It takes no `--profile`.
`mimux-gui stop` succeeds when no window runs. Stopping a window keeps its sessions running.

Each server port has its own set of windows. If you run a server on another port, name it with `--port`.

## Finish setup

When your server still needs a setup step, the window shows it. Starting the quake or Ask in the background skips this panel.

1. If the server runs plain shells, choose **Use tmux** or **Use herdr-core**, so sessions survive a server restart and Mimux can follow agents. Install the program (`tmux` or `hc`) first. The choice applies to the whole server. With tmux, your existing tmux sessions appear in Mimux, and Mimux's sessions appear in `tmux ls`.
2. If a choice is saved but the server still runs plain shells, save your work, then choose **Restart server**. Restarting ends open plain shells and disconnects clients. If you started the server yourself rather than with `mimux up`, restart it yourself and choose **Check again**.
3. If there is no active profile, choose **Create profile**. Mimux activates your first existing profile or creates one named **Default** with your active projects. You can [edit it later](catalog-editor.md).

The window carries on with what you launched once the server is ready. **Check again** also picks up setup you finished elsewhere. Closing the panel cancels the launch and keeps the choices already saved.

## When the server does not answer

If the server is not running when you launch the session window, it says **The Mimux server isn't running** and opens your workspace once the server answers. If a running server stops, the window shows **Lost the Mimux server**. Your sessions keep running, and your tabs come back when the server answers.

Both keep retrying, and offer:

- **Retry now** tries at once.
- **Start server** starts the Mimux service, as `mimux up` does, or says why it could not. If it says Mimux isn't set up yet, run `mimux setup` in a terminal first.
- **Details** shows the error.
- **Local shell**, in the quake, opens a [plain shell](quake.md#without-a-server) while you wait.

If the server answers but refuses the window, the panel says why. The quake then waits for you to choose **Retry now** or **Start server**.
A wrong `--profile` ends the launch with an error.

## Log files and saved state

Logs and remembered state are in `gui/<port>/` beside the Mimux configuration, normally `~/.config/mimux/gui/7681/`.

| Window | Log | Application ID |
| -- | -- | -- |
| Session window | `main.log` | `io.github.mimux.Gui.p7681` |
| Quake | `quake.log` | `io.github.mimux.Gui.Quake.p7681` |
| Ask | `ask.log` | `io.github.mimux.Gui.Ask.p7681` |
| Git | `git.log` | `io.github.mimux.Gui.Git.p7681` |

Use the application ID in your compositor's window rules, with your own port at the end.
Each launch keeps the previous log with `.1` added to its name. Set `MIMUX_LOG` for more detail, such as `MIMUX_LOG=mimux_gui=info`.
A window launched without a terminal shows a desktop notification if it cannot start. If a terminal area shows an error where its output should be, the graphics driver could not draw it. Try [software rendering](configuration.md#software-rendering).

The same folder holds what each window remembers, such as open panels and the quake's sessions. The [developer guide](../agents/gui.md#state-files) lists the files.
