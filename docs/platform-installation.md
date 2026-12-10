# Platform installation and lifecycle

## Installing

Prebuilt builds come from the Releases page of Mimux's GitHub repository, for the components and platforms each release lists.
From a source checkout, `just install` builds any of the components you name and installs them on this machine only:

| Component | Installs | Platforms |
| -- | -- | -- |
| `cli` | `mimux` and `mimux-server` | Linux, macOS, Windows |
| `gui` | `mimux-gui`, the [native terminal](gui.md) | Linux |
| `gnome-shell` | [Mimux Shell](gui/quake.md#mimux-shell), the GNOME Shell extension that docks the quake | Linux |
| `pet` | `mimux-pet`, the [desktop pet](pet.md) | Linux |
| `gtl` | `gtl` and `git-tools`, the [git module's CLI](git/installation-and-update.md) | Linux |
| `pwf` | `pwf`, `pwf-nvim`, and `pwf-mcp`, the [tasks module's CLI](tasks/installation-and-update.md) and its children | Linux |

Without names, as plain `just install`, it installs every component the platform builds, and `gnome-shell` only where GNOME Shell is installed; `just install gui gnome-shell` installs those two.
`--prefix DIR` puts every executable in `DIR/bin`; `just --list` describes where they go otherwise and the other options.

## Setup

Mimux installs matching `mimux` and `mimux-server` executables. `mimux setup` locates the server beside the CLI, validates its version, saves the selected port, names this machine, and registers a stopped current-user service. The first server start creates and migrates the database before binding its loopback listener.

Setup prints the name it gives this machine, `remote.name` in the configuration, which [Sessions on other hosts](connections.md#sessions-on-other-hosts) describes: `--name NAME` sets it, a configured name otherwise stays, and a missing one comes from the computer's host name, such as `desk` for `Desk.example.com`. While `remote.hosts` lists other machines, whose SSH aliases must match the name, setup asks for `--name` rather than use the host name. `mimux connect` names the machine the same way before it starts a stopped service.

Setup leaves autostart disabled. Enable or disable it explicitly with `mimux autostart enable` and `mimux autostart disable`, or use Settings > System after the server has started. These actions change the native login-start definition and the matching `system_settings` row. They do not start or stop the current server process.

New databases select the direct-shell lifecycle. An existing database keeps its current choice, except that a saved `zellij` choice becomes `tmux`. Windows requires no multiplexer for the default path.

## Switching lifecycles

`mimux settings shell-lifecycle VALUE` saves `shell`, `tmux`, or `herdr-core` for the next server start; `mimux down` and `mimux up` restart the server on it, and `mimux settings get` reports the saved and the running lifecycle. Going back is the same command with the earlier value and another restart.

tmux sessions and herdr-core terminals outlive the server, so a switch leaves the other lifecycle's sessions running, hidden from Mimux until it switches back. Mimux lists, attaches, and answers only the running lifecycle's sessions: a tab whose session exists only under the other one starts a new session of that name in its project directory, and agents in the other lifecycle's sessions are left out of the Agents panel, activity markers, and push.

To move running work from a tmux session to herdr-core, either run `tmux attach -t NAME` in the herdr-core tab and end the tmux session with `tmux kill-session -t NAME` once its programs finish, or quit its Claude Code or Codex agent and resume the thread in the herdr-core session through the Agents panel's Resume… or the command `mimux agents threads` prints. The same steps with `hc attach NAME` and `hc kill NAME` move work the other way.

## tmux bindings

tmux sessions run with tmux's own configuration, so Mimux applies no key bindings to them.
`mimux tmux config` prints optional bindings that give them the keys and marks Mimux's clients describe, which [the command](../crates/mimux-cli/src/tmux.rs) owns:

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
| Linux | systemd user service | `$XDG_CONFIG_HOME/mimux/config.toml`, normally `~/.config/mimux/config.toml` | `$XDG_DATA_HOME/mimux/mimux.db`, normally `~/.local/share/mimux/mimux.db` | `~/.local/state/mimux/logs/mimux-server.jsonl` | `systemctl --user status mimux` and `journalctl --user -u mimux` |
| macOS | `~/Library/LaunchAgents/com.mimux.server.plist` | `~/Library/Application Support/mimux/config.toml` | `~/Library/Application Support/mimux/mimux.db` | `~/Library/Application Support/mimux/logs/mimux-server.jsonl` | `launchctl print gui/$(id -u)/com.mimux.server`; stdout and stderr are under `~/Library/Logs/Mimux/` |
| Windows 11 | current-user Task Scheduler task named `Mimux Server` | `%APPDATA%\mimux\config.toml` | `%LOCALAPPDATA%\mimux\mimux.db` | `%LOCALAPPDATA%\mimux\logs\mimux-server.jsonl` | Task Scheduler's task state and Operational history |

The Windows task uses the already logged-in user's interactive token and the least-privilege run level. Setup and routine lifecycle commands do not require elevation. The task runs `mimux-server.exe` directly at normal priority. The server releases the console window that Task Scheduler opens for it, so it may flash briefly at startup. Task Scheduler history records lifecycle failures, while running `mimux-server.exe --port 7681` in a terminal after `mimux down` keeps that terminal's console and exposes application stdout and stderr for troubleshooting.

## Platform differences

Direct shells start the user's login shell on Linux and macOS and `%ComSpec%`, normally `cmd.exe`, on Windows. The tmux and herdr-core lifecycles need a Unix host. Terminal activity notices and attention push notifications come from tmux or herdr-core, so Windows and direct-shell installations have neither.

launchd starts the LaunchAgent with only the system directories on `PATH`. The plist therefore sets `PATH` to `~/.local/bin`, `~/.cargo/bin`, `/opt/homebrew/bin`, `/usr/local/bin`, `/opt/local/bin`, the system directories, and `/Applications/Tailscale.app/Contents/MacOS`, and sets `LC_CTYPE=UTF-8`. The server finds `tailscale`, `tmux`, and `hc` only in those directories. Direct shells are login shells and load the user's own profile.

The server runs `tmux` from the service's `PATH` unless [`MIMUX_TMUX_BINARY`](../crates/mimux-server/src/mux.rs) names another executable. Set it in the service's environment, such as a systemd `environment.d` file, when `PATH` reaches tmux through a wrapper like a version-manager shim. Activity scans run tmux continuously, so each wrapper start adds CPU load and delays scans and attachments.

Browsers reach terminals through [WebTransport on UDP](connections.md#webtransport-streams) at the server port. Tailscale Serve forwards only the HTTPS traffic, so a phone on the tailnet or LAN still needs inbound UDP to reach the host:

- Windows Defender Firewall blocks it until an administrator allows `mimux-server.exe`, as [`mimux doctor`](#checking-the-setup) prints for this install's path, port, and network profiles, for example with `New-NetFirewallRule -DisplayName "Mimux terminals" -Direction Inbound -Program "$env:USERPROFILE\.cargo\bin\mimux-server.exe" -Protocol UDP -LocalPort 7681 -Action Allow -Profile Private`. Adjust the program path for another install root and the port for another configured port.
- The macOS Application Firewall, when enabled, asks again after each `cargo install` because the rebuilt executable has a new signature.

LAN pairing advertises private IPv4 addresses on the interface that carries the default route. Linux reads the route table; macOS and Windows ask the routing table which local address reaches another network.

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

`just --yes cli smoke <bin-directory>` runs this sequence against installed executables and also checks that the server serves the embedded client. It replaces the current user's Mimux service registration, so run it only on disposable hosts such as CI runners and test VMs. The manually dispatched `macos` and `windows` GitHub workflows build from the checkout, install into `.artifacts/install`, run the smoke test, upload the executables, and run the tests and Clippy on that platform.

## macOS runtime verification

This checklist requires a real macOS login session; cross-compilation cannot prove `launchd` behavior.

1. Run the common smoke test and confirm setup did not leave the server running.
2. Inspect the plist with `plutil -p ~/Library/LaunchAgents/com.mimux.server.plist`. `RunAtLoad` must be false after setup and after disable.
3. Run `mimux up`, then `launchctl print gui/$(id -u)/com.mimux.server`; confirm `state = running` and the expected server path and port.
4. Enable autostart, sign out and back in, and confirm `mimux status` is healthy without an elevated prompt.
5. Disable autostart, sign out and back in, and confirm the server remains stopped.
6. Inspect `~/Library/Logs/Mimux/mimux-server.log` and `mimux-server.error.log` for startup diagnostics.

## Windows 11 VM verification

Use a standard, non-elevated PowerShell session.

1. Run the common smoke test and confirm setup did not show a UAC prompt or leave the server running.
2. Run `Get-ScheduledTask -TaskName 'Mimux Server'` and confirm the task is Ready after setup.
3. Inspect `(Get-ScheduledTask -TaskName 'Mimux Server').Principal`; `LogonType` must be `InteractiveToken` and `RunLevel` must be `Limited` or `LeastPrivilege`, depending on the PowerShell display version.
4. Confirm `(Get-ScheduledTask -TaskName 'Mimux Server').Triggers` is empty after setup and disable, and contains one logon trigger after enable.
5. Run `mimux up`; confirm `mimux status --json` reports `healthy`, the listener is loopback-only, the process is `mimux-server.exe`, and no persistent console window remains open.
6. Enable autostart, sign out and back in, and confirm the server starts. Disable it, sign out and back in again, and confirm the server stays stopped.
7. If lifecycle startup fails, inspect Event Viewer under Applications and Services Logs > Microsoft > Windows > TaskScheduler > Operational, then run the server in the foreground for its application diagnostic.

Tailscale remains independent of native lifecycle setup. After installing and authenticating Tailscale for the host, use `mimux tailscale enable`, `mimux tailscale status`, and `mimux tailscale disable` as documented in [Private Mimux access with Tailscale](tailscale-access.md).
