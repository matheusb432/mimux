# Troubleshooting

Run the diagnosis and follow the recovery action it prints:

```bash
gtl doctor
```

This checks the installation, Mimux's local socket, and whether Mimux's server answers on it with a
matching version. Use `gtl doctor --json` for a machine-readable report.

## Server

Mimux's server hosts gtl's server as its git module:

```bash
gtl server status # health and client/server versions
mimux up          # starts Mimux's server and its git module
mimux down
mimux status
```

`gtl server install`, `start`, `restart`, `stop` and `uninstall` point at `mimux up` and
`mimux down`. When gtl reports the server unavailable while Mimux's server runs, Mimux's log
says why the git module or its local socket did not start, such as another server holding the
socket.

The CLI and Mimux's server need the same data directory. If you've set
`GIT_TOOLS_DATA_DIR`, `GIT_TOOLS_CONFIG` or `MIMUX_RUNTIME_DIR`, Mimux's server needs the same
values in its environment. The CLI reaches the server on the port `--port` or `MIMUX_PORT`
selects, else the configured one, and reports which port has no server.

## Git window and settings

The [git window](../gui/git.md) opens while the server is unavailable and retries until it
answers. If it reports that it and mimux-server are different builds, install matching builds of
both, as [installing Mimux](../platform-installation.md#installing) describes. When `gtl` and
mimux-server differ, [`mimux doctor`](../platform-installation.md#checking-the-setup) names the
releases and how to match them.

Invalid settings stop the git window's diffs and name the problem; repair `config.toml`, or reset
it through the terminal UI's recovery screen, which saves a backup of the original file before
writing defaults.
