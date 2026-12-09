# Installation and updates

`pwf`, its Neovim child `pwf-nvim`, and the `pwf-mcp` server install beside mimux-server, as [installing Mimux](../platform-installation.md#installing) describes; mimux-server hosts pwf's server as its tasks module, and `mimux up` and `mimux down` start and stop it.

> [!TIP]
> Use `pwf {noun/verb} -h/--help` to get usage help on any command.

## Data and config

Project registrations live in mimux's database. Tasks and study notes stay in their configured Markdown directories. The CLI calls the server through a Unix socket or a Windows named pipe.

| Variable | Use |
| -- | -- |
| `PWF_DATABASE_PATH` | pwf-server's former database, which mimux-server imports once; defaults to `pwf/pwf.sqlite3` under the platform local data directory |
| `MIMUX_PORT` | port of the Mimux server instance the CLI reaches without `--port`, as [connections](../connections.md) describes |
| `MIMUX_RUNTIME_DIR` | absolute runtime namespace, holding each Mimux server instance's socket, shared by the CLI and Mimux's server |

User settings live in `pwf/config.toml` under the platform config directory. On Linux this is usually `~/.config/pwf/config.toml`. See [config.example.toml](../../config/tasks/config.example.toml) for the current settings.
