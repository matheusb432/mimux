# Platform installation and lifecycle

Mimux installs matching `mimux` and `mimux-server` executables. `mimux setup` locates the server beside the CLI, validates its version, saves the selected port, and registers a stopped current-user service. The first server start creates and migrates the database before binding its loopback listener.

Setup leaves autostart disabled. Enable or disable it explicitly with `mimux autostart enable` and `mimux autostart disable`, or use Settings > System after the server has started. These actions change the native login-start definition and the matching `system_settings` row. They do not start or stop the current server process.

New databases select the direct-shell lifecycle. An existing database keeps its current choice, including `tmux`. Windows does not require `tmux` for the default path.

## Platform ownership

| Host | Native registration | Configuration | Database | Lifecycle diagnostics |
| -- | -- | -- | -- | -- |
| Linux | systemd user service | `$XDG_CONFIG_HOME/mimux/config.toml`, normally `~/.config/mimux/config.toml` | `$XDG_DATA_HOME/mimux/mimux.db`, normally `~/.local/share/mimux/mimux.db` | `systemctl --user status mimux` and `journalctl --user -u mimux` |
| macOS | `~/Library/LaunchAgents/com.mimux.server.plist` | `~/Library/Application Support/mimux/config.toml` | `~/Library/Application Support/mimux/mimux.db` | `launchctl print gui/$(id -u)/com.mimux.server`; stdout and stderr are under `~/Library/Logs/Mimux/` |
| Windows 11 | current-user Task Scheduler task named `Mimux Server` | `%APPDATA%\mimux\config.toml` | `%LOCALAPPDATA%\mimux\mimux.db` | Task Scheduler's task state and Operational history |

The Windows task uses the already logged-in user's interactive token and the least-privilege run level. Setup and routine lifecycle commands do not require elevation. The task runs `mimux-server.exe` directly; Task Scheduler history records lifecycle failures, while running `mimux-server.exe --port 7681` in a terminal after `mimux down` exposes application stdout and stderr for troubleshooting.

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
