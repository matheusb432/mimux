# Troubleshooting

Run the diagnosis and follow the recovery action it prints:

```bash
gtl doctor
```

This checks the installation, gtl's socket, and whether Mimux's server answers on it with a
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
says why the git module did not start, such as another process holding gtl's socket.

The CLI and Mimux's server need the same data directory. If you've set
`GIT_TOOLS_DATA_DIR` or `GIT_TOOLS_CONFIG`, Mimux's server needs the same values in its
environment.

## Git window and settings

The [git window](../gui/git.md) opens while the server is unavailable and retries until it
answers. If it reports that it and mimux-server are different builds, update both with Mimux's
`just update`.

Invalid settings stop the git window's diffs and name the problem; repair `config.toml`, or reset
it through the terminal UI's recovery screen, which saves a backup of the original file before
writing defaults.
