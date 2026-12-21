# Install and set up Mimux

To install a release on Linux or Windows 11, follow [install Mimux from a release](release-installation.md). This page covers what each part needs, building from source, and the settings you may want to change afterwards.

## Installing

| Component | Source recipe | Release archive | What you need to run it |
| -- | -- | -- | -- |
| `mimux` and `mimux-server`, including the browser client | `just install cli` on Linux, Windows 11 or macOS | Linux and Windows core archive | A systemd user session on Linux, Task Scheduler with the user signed in on Windows, or a macOS login session for launchd |
| [Git tools](git/installation-and-update.md) (`gtl` and `git-tools`) | `just install gtl` on Linux | Linux and Windows core archive | A running Mimux server and Git. The [graphical diff viewer](gui/git.md) needs mimux-gui. |
| [Tasks](tasks/installation-and-update.md) (`pwf`, `pwf-nvim` and `pwf-mcp`) | `just install pwf` on Linux | Linux and Windows core archive | A running Mimux server. Neovim and coding agent integrations are optional. |
| [Native terminal](gui.md) (`mimux-gui`) | `just install gui` on Linux | Linux desktop archive | GTK 4.14 or newer, libadwaita 1.5 or newer, the SVG image loader (`librsvg2-common` on Ubuntu), and a [local server with a profile](gui/launch.md#finish-setup) running tmux or herdr-core |
| [Mimux Shell](gui/quake.md#mimux-shell) | `just install gnome-shell` on Linux | Linux desktop archive | mimux-gui and GNOME Shell 46, 50 or 51 |
| [Mimo](pet.md) (`mimux-pet`) | `just install pet` on Linux | Linux desktop archive | X11 or XWayland |
| [Android wake relay](android.md) | `just android build` | Source only | Android 8.1 or 9 on home Wi-Fi with Tailscale. The app installs on newer versions, but [Android 10 and later block the network check needed to wake computers](android.md#waking). |

### Building from source

Follow [Building from a checkout](../CONTRIBUTING.md) first, then run `just install cli` and continue to [Setup](#setup).

On Linux, `just install` installs every part above except the Android app, and skips Mimux Shell when GNOME Shell is absent. Name parts to install a selection, for example `just install cli gui`. On Windows and macOS it installs the CLI and server. `--prefix DIR` puts the programs in `DIR/bin`, and `just --list` shows the default locations.

The Linux GUI build downloads the Ghostty terminal engine and needs Zig and the GTK and libadwaita development headers. See the [build dependencies](../mise.toml). The Android app needs the [Android SDK, NDK and cargo-ndk](agents/android.md#what-builds-where) and a [signing key](agents/android.md#release-key).

Run an installed command with `--version` to see its version and, when recorded, its Git commit. `gtl` and `git-tools` are the same program and both report `git-tools`.

## Phone and desktop prerequisites

- **Phone terminals** need an HTTPS address and a browser with WebTransport, the web feature that streams them. Use [Tailscale](tailscale-access.md) or, for one computer on a private network you trust, [your own HTTPS address](connections.md#your-own-https-address).
- **Sessions that survive a restart** need Linux or macOS with `tmux` or herdr-core, another session manager whose command is `hc`. Mimux has been tested with herdr-core **0.1.21** on Linux. Its [x86_64](https://releases.herdr.dev/core/0.1.21/herdr-core-linux-x86_64.tar.gz) and [ARM64](https://releases.herdr.dev/core/0.1.21/herdr-core-linux-aarch64.tar.gz) archives contain `herdr-core`. Put that program on your `PATH` as `hc`.
- **Themes** from Ghostty's collection are optional in the Linux terminal. Put `ghostty` on `PATH`, set `GHOSTTY_RESOURCES_DIR` to its resources folder, or copy themes to `~/.config/ghostty/themes`. You can also [name a theme file by its path](gui/configuration.md).
- **Keyboard shortcuts** can [open the quake terminal and toggle Ask](gui/quake.md#keybindings-on-other-desktops) on desktops without Mimux Shell. The experimental [Ask window](gui/ask.md) needs Claude Code.
- **Links** open in the [desktop's default application](gui/input.md#paths-in-the-terminal). Set `open_link` under `[gui]` to use another command.

## Setup

The release installer runs `mimux setup` for you. After a source build, run it in a terminal from the folder you want to work in. On Linux and macOS it asks what should run your terminals.

- **herdr-core** is offered first when `hc` is installed. In one tab you can open a scratch shell, Git or tasks and return to the running program. New installations start with the [Mobile controls](phone-controls.md#set-up-the-controls) on the phone.
- **tmux** is offered when it is installed. Mimux uses your normal tmux server, so your existing sessions appear in Mimux and Mimux's appear in `tmux ls`. Setup also offers [two optional shortcuts](#tmux-bindings).
- **shell** runs plain shells that end when Mimux stops.

It then offers to add the current folder as your first project. Start Mimux with `mimux up`, or with `mimux connect` to open it in your browser as well. Windows uses plain shells and asks nothing. `mimux setup --non-interactive` and a first `mimux connect` without setup also skip the questions. They choose tmux when it is installed, and plain shells otherwise.

Running setup again keeps your terminal choice, profiles and projects.

Setup names the computer after its hostname. To choose another name, run `mimux setup --name desk` and then `mimux up`. To reach this computer from your others, use [its SSH alias as the name](several-computers.md#open-terminals-on-other-computers).

The [commented configuration example](../config/mimux/config.example.toml) shows the optional settings. Copy the ones you want into [your configuration file](#files-and-logs).

## Start at login

Mimux starts when you run `mimux up`. To start it when you log in, run `mimux autostart enable` or turn it on in **Settings → System**. `mimux autostart disable` turns it off again.

### Keep Mimux running after you log out

On Linux, Mimux and the sessions it starts belong to your user's systemd services. By default, systemd stops those a few seconds after your last login session ends. On a computer you only reach over SSH, that means Mimux stops when you disconnect. To keep it running, run this once:

```sh
loginctl enable-linger
```

With start at login enabled too, Mimux then starts when the computer boots.

## Change the port

Mimux uses port 7681 for its page and for terminal connections. To change it, set `port` under `[server]` in [the configuration file](#files-and-logs) and run `mimux setup` and `mimux up`. Your data stays where it is. If Tailscale access is on, run `mimux tailscale disable` before the change and `mimux tailscale enable` after it.

Commands look for the port in this order: `--port`, the `MIMUX_PORT` environment variable, `server.port` in the configuration file, then 7681. `mimux`, `pwf` and `gtl` all follow it. Each port is a separate Mimux server, so `--port` also chooses which one a command talks to. Mimux does not read `.env` files.

## Change what runs your terminals

```sh
mimux settings shell-lifecycle tmux
mimux down
mimux up
```

Use `tmux`, `herdr-core` or `shell`. `mimux settings get` shows the saved choice and the one in use. To go back, run the same commands with the earlier value.

Sessions of the previous program keep running but disappear from Mimux until you switch back, along with their agents and notifications. Opening a tab for one of them starts a new session with the same name.

To move running work from tmux to herdr-core, run `tmux attach -t NAME` in the herdr-core tab, and `tmux kill-session -t NAME` once its programs finish. You can also quit Claude Code or Codex there and resume the conversation with **Resume…** in the Agents panel. In the other direction, use `hc attach NAME` and `hc kill NAME`.

## tmux bindings

Answer yes to the shortcuts prompt in `mimux setup` or run `mimux tmux install` later to add Alt+w and Ctrl+Q. These bindings apply to the shared tmux server, including sessions opened outside Mimux. They keep existing bindings and leave the mouse and status line settings alone.

The installer adds a `source-file` line for `mimux-keys.conf` to your tmux configuration and loads the shortcuts into a running server. Remove that line to stop loading them on future server starts.

For mouse shortcuts and a scratch indicator as well, `mimux tmux config` prints a complete configuration you can inspect and load manually. It sets the following bindings and options.

- Ctrl+click opens the link or path under the pointer on this machine through `mimux tmux open-link`, as mimux-gui's [link opener](gui/input.md#paths-in-the-terminal) opens one, and Ctrl+Shift+click swaps the clicked pane with the active one; the file turns on tmux's mouse support, which both need.
- Ctrl+Q quits the Claude Code or Codex agent in the foreground of the pane, and reaches any other program unchanged.
- Alt+w shows the session's scratch, the session `scratch-<session>`, in a popup over the window, started in the pane's folder, and Alt+w in the popup hides it while the scratch keeps running.
- The status line marks a scratch session with a pencil and `scratch`; the file sets `status-left` for it, and a `status-left` of your own, set after the file is sourced, keeps the mark with `#{E:@mimux-scratch-mark}`.

Save the file and load it into the running tmux server:

```sh
mimux tmux config > ~/.config/tmux/mimux.conf
tmux source-file ~/.config/tmux/mimux.conf
```

Then source it near the top of your tmux configuration file, `~/.tmux.conf` when it exists, else `~/.config/tmux/tmux.conf`, so settings of your own after that line, such as `status-left`, replace the file's:

```tmux
source-file ~/.config/tmux/mimux.conf
```

The Ctrl+click binding runs the `mimux` that printed the file by its path, so print the file again after moving Mimux.

## Files and logs

| System | Service | Configuration | Database | Server log | If it fails to start |
| -- | -- | -- | -- | -- | -- |
| Linux | systemd user unit `$XDG_CONFIG_HOME/systemd/user/mimux.service`, normally in `~/.config/systemd/user` | `$XDG_CONFIG_HOME/mimux/config.toml`, normally `~/.config/mimux/config.toml` | `$XDG_DATA_HOME/mimux/mimux.db`, normally `~/.local/share/mimux/mimux.db` | `$XDG_STATE_HOME/mimux/logs/mimux-server.jsonl`, normally `~/.local/state/mimux/logs/mimux-server.jsonl` | `systemctl --user status mimux` and `journalctl --user -u mimux` |
| macOS | LaunchAgent `~/Library/LaunchAgents/com.mimux.server.plist` | `~/Library/Application Support/mimux/config.toml` | `~/Library/Application Support/mimux/mimux.db` | `~/Library/Application Support/mimux/logs/mimux-server.jsonl` | `launchctl print gui/$(id -u)/com.mimux.server`; stdout and stderr are under `~/Library/Logs/Mimux/` |
| Windows 11 | current-user Task Scheduler task named `Mimux Server` | `%APPDATA%\mimux\config.toml` | `%LOCALAPPDATA%\mimux\mimux.db` | `%LOCALAPPDATA%\mimux\logs\mimux-server.jsonl` | Task Scheduler's task state and Operational history |

On Windows, the task runs as you, without administrator rights. A console window may flash when it starts. To see the server's output directly, run `mimux down` and then `mimux-server.exe --port 7681` in a terminal.

## Platform differences

| | Linux | macOS | Windows 11 |
| --- | --- | --- | --- |
| Sessions that survive a restart | Yes | Yes | No |
| Agent activity and notifications | With tmux or herdr-core | With tmux or herdr-core | No |
| [Keep the computer awake](waking-computers.md#keep-a-linux-computer-awake) and [wake others](waking-computers.md#wake-a-computer) | Yes | No | No |

The phone connects to terminals over UDP, which your firewall may block.

- **Windows** blocks it until you add a rule. Run the one the installer prints, in an administrator PowerShell. It looks like this, with your user name in the path:

  ```powershell
  New-NetFirewallRule -DisplayName "Mimux terminals" -Direction Inbound -Program "C:\Users\YOU\AppData\Local\Programs\mimux\mimux-server.exe" -Protocol UDP -LocalPort 7681 -Action Allow -Profile Private
  ```

- **macOS**, with its firewall on, asks whether to allow `mimux-server`, and asks again after each rebuild.
- **Linux** with ufw may need a rule, as [connection troubleshooting](connection-troubleshooting.md#the-app-opens-but-terminals-stay-empty) shows.

On macOS, Mimux finds `tailscale`, `tmux` and `hc` in `~/.local/bin`, `~/.cargo/bin`, `/opt/homebrew/bin`, `/usr/local/bin`, `/opt/local/bin`, the system folders and the Tailscale app. It doesn't look elsewhere on your shell's `PATH`.

If `tmux` on your `PATH` is a wrapper, such as a version manager's shim, set [`MIMUX_TMUX_BINARY`](../crates/mimux-server/src/mux.rs) to the real program in the service's environment, for example with a systemd `environment.d` file. Mimux runs tmux continuously, so a wrapper adds CPU load and slows attaching.

## Checking the setup

`mimux doctor` checks this computer and marks each item PASS, WARN, FAIL or SKIP, with a fix for each problem. It looks at:

- the installed programs and whether their versions match, including `pwf` and `gtl`
- the configuration file and the computer's name
- tmux or herdr-core, whichever you chose
- the service, and whether Mimux is running
- the UDP port for terminals, and the firewall
- Tailscale's MagicDNS and HTTPS certificates
- the Claude Code and Codex hooks and MCP servers

It exits with a [failure code](cli-api.md#exit-codes) only when a check fails. `--json` prints the report for scripts.

## Uninstalling

```sh
mimux uninstall --dry-run
mimux uninstall
```

The first command shows what the second would change. Uninstalling:

1. stops Mimux and removes its service. If this fails, it changes nothing else and prints the commands for the other steps.
2. removes Mimux's Tailscale address and leaves your other Tailscale Serve settings alone.
3. removes the hooks and MCP servers that `mimux agents install` added. Use `--claude-home` or `--codex-home` if you keep those settings elsewhere.

It keeps your data and prints where the programs are so you can delete them.

To delete the data too, add `--purge`. It lists what it found and asks before deleting. Outside a terminal it needs `--yes`. It deletes:

- Mimux's configuration, database, backups and logs in the folders listed under [Files and logs](#files-and-logs). The database also holds pwf's project settings and task history and gtl's review comments. Your task files stay.
- [Resource monitor](cli-api.md#resource-monitors) recordings, unfinished uploads and the Linux terminal's cache.

Purge keeps the data while a server still listens on Mimux's port. If a folder is a symbolic link, it removes the link and keeps what it points to.

Some files stay either way:

- a configuration file you named with `MIMUX_CONFIG`, and gtl's `git-tools` data folder
- the tmux file from `mimux tmux config` and the line that loads it
- a Windows firewall rule, which `Remove-NetFirewallRule -DisplayName "Mimux terminals"` removes
- on Linux, launcher entries named `io.github.mimux.Gui*.desktop` in `~/.local/share/applications` and their icons in `~/.local/share/icons/hicolor/scalable/apps`, Mimux Shell in `~/.local/share/gnome-shell/extensions/mimux-shell@mimux.github.io`, and Mimo's settings in `~/.local/state/mimux-pet`

## Session slice on Linux

This is optional. Mimux [starts tmux and herdr-core](../crates/mimux-infra/src/multiplexer/server_start.rs) in a systemd group named `mimux.slice`, so sessions outlive the Mimux service and you can limit them together. For example, this keeps large builds from slowing down your desktop. Save it as `~/.config/systemd/user/mimux.slice`:

```ini
[Slice]
CPUWeight=20
MemoryHigh=75%
```

hc starts its core, and the holder that keeps every terminal's PTY, as services of the user's systemd manager, `hc-serve-<id>.service` and `hc-hold-<id>.service`, outside the slice.
A drop-in for each, such as `~/.config/systemd/user/hc-serve-.service.d/mimux.conf` and the same file under `hc-hold-.service.d`, places them in the slice, with the programs `hc run` starts in the holder, and keeps them out of systemd-oomd's choices:

```ini
[Service]
Slice=mimux.slice
ManagedOOMPreference=omit
```

Inside one scope or service, the scheduler shares CPU per thread, so a shell would queue behind every busy thread of the other terminals' builds.
Starting each shell in a scope of its own shares the slice per terminal instead, once a CPU weight on those scopes turns on the slice's cpu controller for its children; without one, they still share CPU per thread.
`OOMPolicy=continue` keeps the shell when the kernel kills one of its processes, and `ManagedOOMPreference=avoid` lets systemd-oomd, under a slice with an oomd policy, kill the shell's scope only when no other scope qualifies.
On herdr-core, set the `shell` setting in `~/.config/herdr-core/config.toml` to start the shell through `systemd-run`:

```toml
shell = ["/usr/bin/systemd-run", "--user", "--scope", "--quiet", "--collect", "--slice=mimux.slice", "--property=CPUWeight=100", "--property=OOMPolicy=continue", "--property=ManagedOOMPreference=avoid", "--", "/usr/bin/zsh", "-l"]
```

On tmux, set `default-command` the same way in the servers Mimux starts in the slice:

```tmux
if-shell 'grep -q "/mimux\.slice/" /proc/#{pid}/cgroup' {
  set -g default-command 'exec systemd-run --user --scope --quiet --collect --slice=mimux.slice --property=CPUWeight=100 --property=OOMPolicy=continue --property=ManagedOOMPreference=avoid -- "$SHELL" -l'
}
```

On herdr-core, the server logs a warning when a new terminal's shell runs outside a scope of its own in the slice.
