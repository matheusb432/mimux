# Installation and updates

`gtl`, also installed as `git-tools`, comes with [Mimux](../platform-installation.md#installing) and works while Mimux is running. Start it with `mimux up`.

The optional Linux desktop archive includes mimux-gui, whose [git window](../gui/git.md) shows diffs and the projects dashboard.

```bash
gtl --help
gtl server status
```

> [!TIP]
> Use `gtl {noun/verb} -h/--help` to get usage help on any command.

## Data and config

gtl uses the projects you added to Mimux, and by default works on those in the active profile. Its project settings and diff history are in Mimux's database. Generated diffs go to its own data directory, usually `~/.local/share/git-tools`.

User settings live in `~/.config/git-tools/config.toml`, or under `XDG_CONFIG_HOME` when set.
You can edit settings through the git window, the terminal UI, or by hand; see
[config.example.toml](../../config/git/config.example.toml) for examples.

| Variable | Use |
| -- | -- |
| `GIT_TOOLS_CONFIG` | user settings file |
| `GIT_TOOLS_DATA_DIR` | absolute data directory shared by the CLI and Mimux's server |
| `MIMUX_PORT` | [port of the Mimux server](../platform-installation.md#change-the-port) to use when you don't pass `--port` |
| `MIMUX_RUNTIME_DIR` | absolute path of the folder for Mimux's sockets, shared by the CLI and Mimux's server |

See [data export and import](data.md) for moving data between machines.
