# Installation and updates

[Install pwf](../platform-installation.md#installing) alongside `mimux-server` to get the CLI, the Neovim helper `pwf-nvim` and the `pwf-mcp` server. The tasks module runs inside `mimux-server`, so `mimux up` starts it and `mimux down` stops it.

Append `-h` or `--help` to any command, for example `pwf task add --help`.

## Data and config

Project registrations live in mimux's database. Tasks and study notes stay in their configured Markdown directories. The CLI calls the server through a Unix socket or a Windows named pipe.

| Variable | Use |
| -- | -- |
| `MIMUX_PORT` | port of the Mimux server instance the CLI reaches without `--port`, as [connections](../connections.md) describes |
| `MIMUX_RUNTIME_DIR` | absolute runtime namespace, holding each Mimux server instance's socket, shared by the CLI and Mimux's server |

User settings live in `pwf/config.toml` under the platform config directory. On Linux this is usually `~/.config/pwf/config.toml`. See [config.example.toml](../../config/tasks/config.example.toml) for the current settings.
