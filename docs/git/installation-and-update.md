# Installation and updates

`gtl` and its alias `git-tools` come with Mimux on Linux and install into `~/.local/bin`, as
[installing Mimux](../platform-installation.md#installing) describes. mimux-server hosts gtl's
server role as its git module, so gtl works while Mimux's server runs.
See [syncing Git checkouts](../connections.md#syncing-git-checkouts) for background Git operations and [build delivery](../cli-api.md#delivering-builds-to-the-other-boxes) for what `just update` sends to configured hosts.

Diffs and the projects dashboard open in mimux-gui's [git window](../gui/git.md), which installs
beside them. The public git-tools releases still package the standalone CLI, server and
viewer for Ubuntu, Windows and macOS.

```bash
gtl --help
gtl server status
```

> [!TIP]
> Use `gtl {noun/verb} -h/--help` to get usage help on any command.

## Data and config

Projects are Mimux's projects, which every module shares; the git module keeps each project's
gtl settings and the diff history in its tables of Mimux's database, `mimux.db`.
gtl's own data directory, usually `~/.local/share/git-tools`, keeps the socket the CLI and
terminal UI reach the server through and generated diff artifacts. The default project scope is
the active Mimux profile's projects.

User settings live in `~/.config/git-tools/config.toml`, or under `XDG_CONFIG_HOME` when set.
You can edit settings through the git window, the terminal UI, or by hand; see
[config.example.toml](../../config/git/config.example.toml) for examples.

| Variable | Use |
| -- | -- |
| `GIT_TOOLS_CONFIG` | user settings file |
| `GIT_TOOLS_DATA_DIR` | absolute data directory shared by the CLI and Mimux's server |
| `MIMUX_PORT` | port of the Mimux server instance the CLI reaches without `--port`, as [connections](../connections.md) describes |
| `MIMUX_RUNTIME_DIR` | absolute runtime namespace, holding each Mimux server instance's socket, shared by the CLI and Mimux's server |

See [data export and import](data.md) for moving data between machines.
