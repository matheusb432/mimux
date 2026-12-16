# Building from a checkout

With the [development tools](mise.toml) installed, including SQLx CLI with SQLite support, run `just setup` first in a fresh checkout or worktree. It migrates a disposable SQLite database for SQLx to check queries at compile time, builds the web client that the server embeds, and compiles the checks and tests.

After pulling new migrations, run `just infra migrate-dev` to bring the development database up to date. The [Cargo configuration](.cargo/config.toml) points builds at that database. Keep the database and generated query data out of Git.

Before submitting a change, run `just fmt`, `just check` and `just test`. See [Verification](docs/agents/verification.md) for focused checks.
