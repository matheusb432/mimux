# Platform installation and lifecycle

## Installing

For Linux (x86-64 or ARM64) and Windows 11 (x86-64), see [installing, upgrading and removing a release](release-installation.md). You can also [build from source](#building-from-source), including on macOS.

| Component | Source recipe | Release archive | What you need to run it |
| -- | -- | -- | -- |
| `mimux` and `mimux-server`, including the browser client | `just install cli` on Linux, Windows 11 or macOS | Linux and Windows core archive | A systemd user session on Linux, Task Scheduler with the user signed in on Windows, or a macOS login session for launchd |
| [Git tools](git/installation-and-update.md) (`gtl` and `git-tools`) | `just install gtl` on Linux | Linux and Windows core archive | A running Mimux server and Git. The [graphical diff viewer](gui/git.md) needs mimux-gui. |
| [Tasks](tasks/installation-and-update.md) (`pwf`, `pwf-nvim` and `pwf-mcp`) | `just install pwf` on Linux | Linux and Windows core archive | A running Mimux server. Neovim and coding agent integrations are optional. |
| [Native terminal](gui.md) (`mimux-gui`) | `just install gui` on Linux | Linux desktop archive | GTK 4.14 or newer, libadwaita 1.5 or newer, the SVG image loader (`librsvg2-common` on Ubuntu), and a [local server with a profile](gui/launch.md#finish-setup) running tmux or herdr-core |
| [Mimux Shell](gui/quake.md#mimux-shell) | `just install gnome-shell` on Linux | Linux desktop archive | mimux-gui and GNOME Shell 46, 50 or 51 |
| [Mimo](pet.md) (`mimux-pet`) | `just install pet` on Linux | Linux desktop archive | X11 or XWayland |
| [Android wake relay](android.md) | `just android build` | Source only, no public APK | Android 8.1 or 9 on home Wi-Fi with Tailscale. The app installs on newer versions, but [Android 10 and later block the network check needed to wake computers](android.md#waking). |

### Building from source

Follow [Building from a checkout](../CONTRIBUTING.md) first. To serve the browser client, start with `just install cli` and continue to [Setup](#setup). The phone runs the terminal in a browser, without the Android app.

On Linux, `just install` installs the host components above, skipping Mimux Shell when GNOME Shell is absent. Name components to select a subset, for example `just install cli gui`. On Windows and macOS the recipe installs the CLI and server. Add `--prefix DIR` to put the executables in `DIR/bin`. Run `just --list` for the default locations.

The Linux GUI build fetches the Ghostty terminal engine and uses Zig and the GTK and libadwaita development headers. See [build dependencies](../mise.toml). The separate Android build needs the [Android SDK, NDK and cargo-ndk](agents/android.md#what-builds-where) and a [signing key](agents/android.md#release-key).

[Uninstalling](#uninstalling) says what `mimux uninstall` removes and what it leaves.

Run an installed command with `--version` to see its workspace version and, when recorded at build time, the Git commit in parentheses.
Both `gtl` and `git-tools` report the name `git-tools`.
Setup and [doctor](#checking-the-setup) compare exact release numbers, so a different commit or a build without a recorded commit can still match.

## Phone and desktop prerequisites

- **Phone terminals** need an HTTPS page, a browser with WebTransport and a direct UDP connection to the server for [terminal streams](connections.md#webtransport-streams). For [Tailscale Serve](tailscale-access.md), join the phone and computer to the same Tailscale network and enable MagicDNS (device names) and HTTPS certificates. For one computer on a trusted private network, [your own HTTPS address with Caddy](connections.md#your-own-https-address) also works. Workspace discovery and the home phone wake relay still use Tailscale.
- **Persistent terminals** need a Unix host and either `tmux` or `hc` on the service's `PATH`. Mimux has been tested with herdr-core **0.1.21** on Linux. The upstream [x86_64](https://releases.herdr.dev/core/0.1.21/herdr-core-linux-x86_64.tar.gz) and [ARM64](https://releases.herdr.dev/core/0.1.21/herdr-core-linux-aarch64.tar.gz) archives contain `herdr-core`. Make that executable available as `hc`.
- **Themes** from Ghostty's collection are optional. Put `ghostty` on `PATH` or set `GHOSTTY_RESOURCES_DIR` to its resources directory. Without those resources, mimux-gui looks up themes by name in `$XDG_CONFIG_HOME/ghostty/themes` (normally `~/.config/ghostty/themes`). You can also [specify a theme file by path](gui/configuration.md).
- **Keyboard shortcuts** can [open the quake terminal and toggle Ask](gui/quake.md#keybindings-on-other-desktops) on desktops without Mimux Shell. The experimental [Ask window](gui/ask.md) needs Claude Code (`claude` by default).
- **Links** open in the [desktop's default application](gui/input.md#paths-in-the-terminal) through a system opener such as `xdg-open` or `gio open`. Set `open_link` under `[gui]` to use a different command.

## Setup

Mimux installs matching `mimux` and `mimux-server` executables. `mimux setup` locates the server beside the CLI, validates its version, saves the selected port, names this machine, and registers a stopped current-user service. The first server start creates and migrates the database before binding its loopback listener.

Setup prints this machine's `remote.name`. Use `--name NAME` to set it explicitly. Otherwise setup keeps the configured name or, if none is set, derives it from the hostname, such as `desk` for `Desk.example.com`. If `remote.hosts` lists other machines and `remote.name` is missing, setup asks for `--name`. See [Sessions on other hosts](connections.md#sessions-on-other-hosts) for how the name must match the SSH alias. `mimux connect` names the machine the same way before it starts a stopped service.

The [commented configuration example](../config/mimux/config.example.toml) shows a single computer and optional server, phone and desktop settings. Merge the settings you want into [your configuration file](#platform-ownership).

Setup leaves autostart disabled. Enable or disable it explicitly with `mimux autostart enable` and `mimux autostart disable`, or use Settings > System after the server has started. These actions change the native login-start definition and the matching `system_settings` row. They do not start or stop the current server process.

On a new Linux or macOS installation, run `mimux setup` in a terminal from the folder you want to work in. It asks what should run your terminals.

- Press Enter for **herdr-core** when `hc` is available. You can open a scratch shell, Git or tasks in the same tab and return to the running program. New installations using herdr-core start with the [Mobile controls](phone-controls.md#set-up-the-controls).
- Choose **tmux** to share your normal tmux server. Your existing sessions appear in Mimux and Mimux sessions appear in `tmux ls`. Setup offers [two optional shortcuts](#tmux-bindings). This is the default when tmux is available and `hc` is missing.
- Choose **shell** for plain shells that end with the server. This is the default when neither multiplexer is available. See [Switching lifecycles](#switching-lifecycles) to change it later.

Setup then offers to add the current folder as your first project. Type `yes` to include it or press Enter to skip it. Run `mimux up` to start the service. On that first start, Mimux saves the terminal choice and creates and activates the `Default` profile with the project if you accepted it.

`mimux setup --non-interactive`, setup with redirected input or output, and setup through `mimux connect` skip the questions. For a fresh install they choose tmux when available and plain shells otherwise, and leave the profile empty. Windows uses plain shells without prompting. With an existing database, setup preserves your terminal choice, profiles and projects.

## Switching lifecycles

`mimux settings shell-lifecycle VALUE` saves `shell`, `tmux`, or `herdr-core` for the next server start; `mimux down` and `mimux up` restart the server on it, and `mimux settings get` reports the saved and the running lifecycle. Going back is the same command with the earlier value and another restart.

tmux sessions and herdr-core terminals outlive the server, so a switch leaves the other lifecycle's sessions running, hidden from Mimux until it switches back. Mimux lists, attaches, and answers only sessions under the active lifecycle. Opening a tab for a session that exists only under another lifecycle starts a session of the same name in its project directory. Agents in the other lifecycle do not appear in the Agents panel or trigger activity markers or push notifications.

To move running work from a tmux session to herdr-core, either run `tmux attach -t NAME` in the herdr-core tab and end the tmux session with `tmux kill-session -t NAME` once its programs finish, or quit its Claude Code or Codex agent and resume the thread in the herdr-core session through the Agents panel's Resume… or the command `mimux agents threads` prints. The same steps with `hc attach NAME` and `hc kill NAME` move work the other way.

## tmux bindings

Answer yes to the shortcuts prompt in `mimux setup` or run `mimux tmux install` later to add Alt+w and Ctrl+Q. These bindings apply to the shared tmux server, including sessions opened outside Mimux. They keep existing bindings and leave the mouse and status line settings alone.

The installer adds a `source-file` line for `mimux-keys.conf` to your tmux configuration and loads the shortcuts into a running server. Remove that line to stop loading them on future server starts.

For mouse shortcuts and a scratch indicator as well, `mimux tmux config` prints a complete configuration you can inspect and load manually. It sets the following bindings and options.

- Ctrl+click opens the link or path under the pointer on this machine through `mimux tmux open-link`, as mimux-gui's [link opener](gui/input.md#paths-in-the-terminal) opens one, and Ctrl+Shift+click swaps the clicked pane with the active one; the file turns on tmux's mouse support, which both need.
- Ctrl+Q quits the Claude Code or Codex agent in the foreground of the pane, as on [herdr-core tabs](agents/terminal/tabs.md), and reaches any other program unchanged.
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

## Platform ownership

| Host | Native registration | Configuration | Database | Server log | Lifecycle diagnostics |
| -- | -- | -- | -- | -- | -- |
| Linux | systemd user unit `$XDG_CONFIG_HOME/systemd/user/mimux.service`, normally in `~/.config/systemd/user` | `$XDG_CONFIG_HOME/mimux/config.toml`, normally `~/.config/mimux/config.toml` | `$XDG_DATA_HOME/mimux/mimux.db`, normally `~/.local/share/mimux/mimux.db` | `$XDG_STATE_HOME/mimux/logs/mimux-server.jsonl`, normally `~/.local/state/mimux/logs/mimux-server.jsonl` | `systemctl --user status mimux` and `journalctl --user -u mimux` |
| macOS | LaunchAgent `~/Library/LaunchAgents/com.mimux.server.plist` | `~/Library/Application Support/mimux/config.toml` | `~/Library/Application Support/mimux/mimux.db` | `~/Library/Application Support/mimux/logs/mimux-server.jsonl` | `launchctl print gui/$(id -u)/com.mimux.server`; stdout and stderr are under `~/Library/Logs/Mimux/` |
| Windows 11 | current-user Task Scheduler task named `Mimux Server` | `%APPDATA%\mimux\config.toml` | `%LOCALAPPDATA%\mimux\mimux.db` | `%LOCALAPPDATA%\mimux\logs\mimux-server.jsonl` | Task Scheduler's task state and Operational history |

The Windows task uses the already logged-in user's interactive token and the least-privilege run level. Setup and routine lifecycle commands do not require elevation. The task runs `mimux-server.exe` directly at normal priority. The server releases the console window that Task Scheduler opens for it, so it may flash briefly at startup. Task Scheduler history records lifecycle failures, while running `mimux-server.exe --port 7681` in a terminal after `mimux down` keeps that terminal's console and exposes application stdout and stderr for troubleshooting.

## Platform differences

Direct shells start the user's login shell on Linux and macOS and `%ComSpec%`, normally `cmd.exe`, on Windows. Terminal activity notices and attention push notifications come from tmux or herdr-core, so Windows and direct-shell installations have neither.

Linux is the only server platform that can [send Wake-on-LAN packets](connections.md#waking-a-host) on the home network, [hold off sleep](connections.md#keeping-a-linux-computer-awake) during terminal or agent activity, and check `/proc` to see which reported agents are still running. The Android app can send wake packets independently.

launchd starts the LaunchAgent with only the system directories on `PATH`. The plist therefore sets `PATH` to `~/.local/bin`, `~/.cargo/bin`, `/opt/homebrew/bin`, `/usr/local/bin`, `/opt/local/bin`, the system directories, and `/Applications/Tailscale.app/Contents/MacOS`, and sets `LC_CTYPE=UTF-8`. The server finds `tailscale`, `tmux`, and `hc` only in those directories. Run from a shell whose `PATH` has no `tailscale`, `mimux` runs the Tailscale app's command in that last directory instead. Direct shells are login shells and load the user's own profile.

The server runs `tmux` from the service's `PATH` unless [`MIMUX_TMUX_BINARY`](../crates/mimux-server/src/mux.rs) names another executable. Set it in the service's environment, such as a systemd `environment.d` file, when `PATH` reaches tmux through a wrapper like a version-manager shim. Activity scans run tmux continuously, so each wrapper start adds CPU load and delays scans and attachments.

Browsers reach terminals through [WebTransport on UDP](connections.md#webtransport-streams) at the server port. Tailscale Serve forwards only the HTTPS traffic, so a phone on the tailnet still needs inbound UDP to reach the host:

- Windows Defender Firewall blocks it until an administrator allows `mimux-server.exe`, as [`mimux doctor`](#checking-the-setup) prints for this install's path, port, and network profiles, for example with `New-NetFirewallRule -DisplayName "Mimux terminals" -Direction Inbound -Program "$env:USERPROFILE\.cargo\bin\mimux-server.exe" -Protocol UDP -LocalPort 7681 -Action Allow -Profile Private`. Adjust the program path for another install root and the port for another configured port.
- The macOS Application Firewall, when enabled, asks again after each `cargo install` because the rebuilt executable has a new signature.

## Session slice on Linux

On Linux, [the server](../crates/mimux-infra/src/multiplexer/server_start.rs) starts the tmux server, and runs each `hc` command that can start herdr-core's core, through `systemd-run --user --scope --slice=mimux.slice`, so a multiplexer server outlives the Mimux service, keeps running when the kernel kills one of its processes, and is excluded from selection by systemd-oomd.
Without a `mimux.slice` unit, systemd creates the slice with default settings.
A unit of that name in `~/.config/systemd/user` sets limits for every session and the builds it runs, such as a CPU weight and memory threshold that keep them behind the desktop:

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

## Checking the setup

`mimux doctor` checks the steps of setting Mimux up on this machine that commonly fail and prints each as PASS, WARN, FAIL, or SKIP, with the fix for each problem. It exits with the [check-failed code](tailscale-access.md#port-and-machine-readable-status) when a check fails; warnings and skipped checks leave it at 0. `--json` prints the versioned report that [the report module](../crates/mimux-cli/src/doctor/report.rs) defines. It checks:

- that `mimux-server` sits beside `mimux` and comes from the same release;
- the configuration file, read by the server's own readers through `mimux-server doctor`, and the machine name, `remote.name`;
- the tmux or herdr-core (`hc`) that the saved lifecycle needs;
- the user service's registration, and whether Mimux runs;
- the [WebTransport UDP port](connections.md#webtransport-streams): that the server holds it at the addresses Tailscale Serve serves, or, while Mimux is stopped, that no other process holds it;
- the firewall: whether ufw is on, on Linux; the Application Firewall's rule for `mimux-server`, on macOS; and Windows Defender Firewall's rules for that UDP port on the network profiles of this machine's networks, on Windows, where it suggests marking a network private rather than opening the port on the Public profile, which covers every network Windows does not trust;
- [Tailscale](tailscale-access.md)'s MagicDNS and HTTPS certificates, skipped when Tailscale is not installed;
- the Claude Code and Codex hooks and MCP servers that `mimux agents install` registers, skipped for a harness without a home directory;
- that `pwf` and `gtl` on `PATH` are of the releases mimux-server hosts.

## Uninstalling

`mimux uninstall` removes what Mimux registered outside its own folders, and prints each step. `--dry-run` prints what each step would change and changes nothing, and reports a step that would fail as the command would, with its error and exit code.

1. It stops Mimux and removes the native registration that [Platform ownership](#platform-ownership) names. When this step fails, the command stops there, changes nothing else, and names the commands that remove the Tailscale Serve handler and the hooks on their own. On Linux without a service manager for user services, as without `systemctl` on PATH, no Mimux service can be registered, so this step warns and the command goes on.
2. It removes Tailscale Serve's root HTTPS handler when that serves Mimux's port, as `mimux tailscale disable` does, and keeps every other handler. When it finds no `tailscale` command, it warns that such a handler may remain.
3. It removes [the hooks](agents/terminal/agents.md) and [the MCP servers](agents/mcp.md#registration) that `mimux agents install` registers, as `mimux agents uninstall` does. `--claude-home` and `--codex-home` name other homes.

When the second or third step fails, the command reports it, runs the rest, and exits with that failure's code.

`--purge` also deletes Mimux's configuration, data, logs, and caches:

- The `mimux` folders in the paths [Platform ownership](#platform-ownership) gives for the configuration, the database, and the server log, and everything in them. The database holds the records of the git and tasks modules too, such as the git module's review comments and project settings and the tasks module's projects, task groups, and task history, so those go with it and its backups. The server's state folder, such as `$XDG_STATE_HOME/mimux` on Linux, holds the [resource monitors'](cli-api.md#resource-monitors) recordings beside the logs.
- On macOS, the LaunchAgent's output folder, `~/Library/Logs/Mimux`.
- On Linux, mimux-gui's cache, the `gui` and `shader-pictures` folders in `$XDG_CACHE_HOME/mimux`, normally `~/.cache/mimux`, and that folder once nothing else is in it. A Mimux source checkout keeps its build caches there too, which purging keeps.
- The unfinished uploads the server stages as `<session>.part` files in the `uploads` folder beside the data folder, such as `~/.local/share/uploads`. Other programs may use a folder of that name, so purging deletes the folder only when nothing else is in it and either it held such files or Mimux's data folder is beside it, and keeps it when it is a symbolic link.

For a Mimux folder that is a symbolic link, purge removes the link and preserves its target.

Purge lists the paths it found and asks for confirmation. Pass `--yes` to skip the prompt. It is required when running outside a terminal. It keeps the folders while a process still listens on Mimux's port, or, on Linux alone, holds its database open, such as a server started outside the service; on macOS and Windows a server that listens on another port goes unnoticed. While Mimux's port is unknown, as with a configuration that does not parse, it changes nothing and asks for `--port`; `--dry-run` still lists what it would delete.

It keeps the configuration file that `MIMUX_CONFIG` names outside those folders; gtl's `git-tools` data folder, which holds the git module's artifacts and diffs; and the `mimux` and `mimux-server` executables, whose paths it prints for you to delete. What you added yourself stays as well: the file `mimux tmux config` printed and the line that sources it, and a Windows Defender Firewall rule, which `Remove-NetFirewallRule -DisplayName "Mimux terminals"` removes for the example above. On Linux, the other components `just install` adds keep their files: mimux-gui's launcher entries `io.github.mimux.Gui*.desktop` in `~/.local/share/applications` and their icons `io.github.mimux.Mimux*.svg` in `~/.local/share/icons/hicolor/scalable/apps`, Mimux Shell in `~/.local/share/gnome-shell/extensions/mimux-shell@mimux.github.io`, and Mimo's state in `~/.local/state/mimux-pet`.

## Release rehearsal

Use clean test machines with disposable accounts for each target in the [installation table](#installing). [Download two successive releases](release-installation.md#choose-a-release-or-use-local-files) to separate folders. Install from the first, then upgrade from the second.

1. Follow the [README](../README.md#install-on-your-computer) from a sample project directory. On Linux, include `--desktop` and choose tmux. Verify that Mimux Shell installs in a GNOME session and skips installation on another desktop.
2. Confirm `mimux status` reports a healthy server. On Linux, launch `mimux-gui` on a [private display](agents/verification.md#native-platforms) and open the project terminal.
3. Pair a phone through Tailscale and run a command in the project's terminal. Confirm the response arrives on the phone and the phone appears in `mimux devices list`.
4. In the disposable account, create empty `.claude` and `.codex` directories in the home folder. [Install the hooks and MCP servers](README.md#connect-claude-code-or-codex) and verify both registrations with the dry run.
5. Upgrade. Check `mimux --version`, `mimux-server --version` and `mimux status`. Reopen the project from the same phone and run a command without pairing again. Record the versions, platform, results and any steps that required instructions outside the README.

## Common smoke test

Run this sequence after installing both binaries from the same build:

```text
mimux setup
mimux status
mimux up
mimux status
mimux down
mimux autostart enable
mimux autostart disable
```

The first status is stopped, the second is healthy and loopback-only, and the final autostart state is disabled. Start Mimux once before the autostart commands so the server can create and migrate the database.

`just --yes cli smoke <bin-directory>` runs this sequence against installed executables and also checks that the server serves the embedded client; then it runs `mimux uninstall` and checks that `mimux up` fails because no service is registered. It replaces and then removes the current user's Mimux service registration, Tailscale Serve mapping, and agent hooks, so run it only on disposable hosts such as CI runners and test VMs. The [Windows workflow](../.github/workflows/windows.yml) exercises the packaged binaries. The [macOS workflow](../.github/workflows/macos.yml) tests a source build.

## macOS runtime verification

This checklist requires a real macOS login session; cross-compilation cannot prove `launchd` behavior.

1. Run the common smoke test's sequence by hand, since `just cli smoke` uninstalls Mimux at its end, and confirm setup did not leave the server running.
2. Inspect the plist with `plutil -p ~/Library/LaunchAgents/com.mimux.server.plist`. `RunAtLoad` must be false after setup and after disable.
3. Run `mimux up`, then `launchctl print gui/$(id -u)/com.mimux.server`; confirm `state = running` and the expected server path and port.
4. Enable autostart, sign out and back in, and confirm `mimux status` is healthy without an elevated prompt.
5. Disable autostart, sign out and back in, and confirm the server remains stopped.
6. Inspect `~/Library/Logs/Mimux/mimux-server.log` and `mimux-server.error.log` for startup diagnostics.
7. With the Tailscale app installed and no `tailscale` on the shell's `PATH`, run `mimux tailscale enable`, then `mimux uninstall`. Confirm the plist is gone, `launchctl print gui/$(id -u)/com.mimux.server` fails, `mimux up` fails because no service is registered, and `/Applications/Tailscale.app/Contents/MacOS/Tailscale serve status` no longer maps the root to Mimux.
8. Run `mimux uninstall --purge --yes` and confirm `~/Library/Application Support/mimux` and `~/Library/Logs/Mimux` are gone.

## Windows 11 VM verification

Use a standard, non-elevated PowerShell session.

1. Run the common smoke test's sequence by hand, since `just cli smoke` uninstalls Mimux at its end, and confirm setup did not show a UAC prompt or leave the server running.
2. Run `Get-ScheduledTask -TaskName 'Mimux Server'` and confirm the task is Ready after setup.
3. Inspect `(Get-ScheduledTask -TaskName 'Mimux Server').Principal`; `LogonType` must be `InteractiveToken` and `RunLevel` must be `Limited` or `LeastPrivilege`, depending on the PowerShell display version.
4. Confirm `(Get-ScheduledTask -TaskName 'Mimux Server').Triggers` is empty after setup and disable, and contains one logon trigger after enable.
5. Run `mimux up`; confirm `mimux status --json` reports `healthy`, the listener is loopback-only, the process is `mimux-server.exe`, and no persistent console window remains open.
6. Enable autostart, sign out and back in, and confirm the server starts. Disable it, sign out and back in again, and confirm the server stays stopped.
7. Run `mimux uninstall`; confirm `Get-ScheduledTask -TaskName 'Mimux Server'` finds no task and `mimux up` fails because no service is registered.
8. Run `mimux uninstall --purge --yes` and confirm `%APPDATA%\mimux` and `%LOCALAPPDATA%\mimux` are gone.
9. If lifecycle startup fails, inspect Event Viewer under Applications and Services Logs > Microsoft > Windows > TaskScheduler > Operational, then run the server in the foreground for its application diagnostic.

Tailscale remains independent of native lifecycle setup. After installing and authenticating Tailscale for the host, use `mimux tailscale enable`, `mimux tailscale status`, and `mimux tailscale disable` as documented in [Private Mimux access with Tailscale](tailscale-access.md).
