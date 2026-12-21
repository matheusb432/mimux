# Troubleshooting

Run the diagnosis and follow the recovery action it prints:

```bash
gtl doctor
```

This checks the installation, Mimux's local socket, and whether Mimux's server answers on it with a
matching version. Use `gtl doctor --json` for a machine-readable report.

## Server

gtl runs inside Mimux's server:

```bash
gtl server status # health and client/server versions
mimux up          # starts Mimux, and gtl with it
mimux down
mimux status
```

If gtl can't connect while Mimux is running, look in [Mimux's log](../platform-installation.md#files-and-logs) for why its Git module or local socket failed to start. For example, another server may be using the socket.

The CLI and Mimux's server need the same data directory. If you've set
`GIT_TOOLS_DATA_DIR`, `GIT_TOOLS_CONFIG` or `MIMUX_RUNTIME_DIR`, Mimux's server needs the same
values in its environment. If the CLI can't connect, it reports [which port](../platform-installation.md#change-the-port) it tried.

## Git window and settings

The [git window](../gui/git.md) opens while the server is unavailable and retries until it
answers. If it reports that it and mimux-server are different builds, install matching builds of
both, as [installing Mimux](../platform-installation.md#installing) describes. When `gtl` and
mimux-server differ, [`mimux doctor`](../platform-installation.md#checking-the-setup) names the
releases and how to match them.

Invalid settings stop the git window's diffs and name the problem; repair `config.toml`, or reset
it through the terminal UI's recovery screen, which saves a backup of the original file before
writing defaults.
