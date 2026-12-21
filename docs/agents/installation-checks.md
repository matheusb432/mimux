# Installation checks

Use these checklists before a release and after changing setup, the native service or the installers. [Platform installation](../platform-installation.md) describes the behavior they check.

## Release rehearsal

Use clean test machines with disposable accounts for each target in the [installation table](../platform-installation.md#installing). [Download two successive releases](../release-installation.md#install-offline) to separate folders. Install from the first, then upgrade from the second.

1. Follow the [README](../../README.md#install-on-your-computer) from a sample project directory. On Linux, include `--desktop` and choose tmux. Verify that Mimux Shell installs in a GNOME session and skips installation on another desktop.
2. Confirm `mimux status` reports a healthy server. On Linux, launch `mimux-gui` on a [private display](verification.md#native-platforms) and open the project terminal.
3. Pair a phone through Tailscale and run a command in the project's terminal. Confirm the response arrives on the phone and the phone appears in `mimux devices list`.
4. In the disposable account, create empty `.claude` and `.codex` directories in the home folder. [Install the hooks and MCP servers](../README.md#connect-claude-code-or-codex) and verify both registrations with the dry run.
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

The first status is stopped, the second is healthy and loopback-only within a few seconds of `mimux up`, and the final autostart state is disabled. Start Mimux once before the autostart commands so the server can create and migrate the database.

`just --yes cli smoke <bin-directory>` runs this sequence against installed executables and also checks that the server serves the embedded client; then it runs `mimux uninstall` and checks that `mimux up` fails because no service is registered. It replaces and then removes the current user's Mimux service registration, Tailscale Serve mapping, and agent hooks, so run it only on disposable hosts such as CI runners and test VMs. The [Windows workflow](../../.github/workflows/windows.yml) exercises the packaged binaries. The [macOS workflow](../../.github/workflows/macos.yml) tests a source build.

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
3. Inspect `(Get-ScheduledTask -TaskName 'Mimux Server').Principal`; `LogonType` must be `Interactive` or `InteractiveToken` and `RunLevel` must be `Limited` or `LeastPrivilege`, depending on the PowerShell display version.
4. Confirm `(Get-ScheduledTask -TaskName 'Mimux Server').Triggers` is empty after setup and disable, and contains one logon trigger after enable.
5. Run `mimux up`; confirm `mimux status --json` reports `healthy`, the listener is loopback-only, the process is `mimux-server.exe`, and no persistent console window remains open.
6. Enable autostart, sign out and back in, and confirm the server starts. Disable it, sign out and back in again, and confirm the server stays stopped.
7. Run `mimux uninstall`; confirm `Get-ScheduledTask -TaskName 'Mimux Server'` finds no task and `mimux up` fails because no service is registered.
8. Run `mimux uninstall --purge --yes` and confirm `%APPDATA%\mimux` and `%LOCALAPPDATA%\mimux` are gone.
9. If lifecycle startup fails, inspect Event Viewer under Applications and Services Logs > Microsoft > Windows > TaskScheduler > Operational, then run the server in the foreground for its application diagnostic.
