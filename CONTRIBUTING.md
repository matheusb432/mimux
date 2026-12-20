# Building from a checkout

Install the [development tools](mise.toml), including SQLx CLI with SQLite and TOML configuration support. The [Linux workflow](.github/workflows/linux.yml) and its [build setup](.github/actions/setup-build/action.yml) list the additional tools and Ubuntu packages for the checks. Run `just setup` in each fresh checkout or worktree. It applies migrations to a disposable SQLite database so SQLx can check queries at compile time. It also builds the web client the server embeds and compiles the checks and tests.

After pulling new migrations, run `just infra migrate-dev` to bring the development database up to date. The [Cargo configuration](.cargo/config.toml) points builds at that database. Keep the database and generated query data out of Git.

Before submitting a change, run `just fmt`, `just check` and `just test`. The formatters include rumdl for Markdown and Sqruff for SQL. See [Verification](docs/agents/verification.md) for focused checks.
