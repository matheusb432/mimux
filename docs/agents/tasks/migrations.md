# Persistence migrations

`pwf-server` runs the `pwf-migrator` library before opening its runtime pool and accepting RPCs.
The SQL catalog is embedded in the executable, and SQLx bundles SQLite.
Startup requires no migration executable, SQL files, external database server, or network access.

## Authorities

| Concern | Authority |
| -- | -- |
| Ordered migration catalog | `crates/pwf-infra/migrations/` |
| SQLx migration path and generation defaults | `crates/pwf-infra/sqlx.toml` |
| Catalog embedding, ledger validation, and execution | `crates/pwf-infra/src/database/migrations.rs` |
| SQLite connection policy and database path | `crates/pwf-infra/src/database.rs` |
| Startup migration composition | `crates/pwf-migrator/src/lib.rs` |
| Server startup | `crates/pwf-server/src/state.rs` |

## Catalog and startup

`crates/pwf-infra/schema.sql` captures the migrated application schema, checked against a fresh database by workspace tests.
Add future changes as sequential, simple SQLx migrations and preserve applied SQL bytes and identities.
Use `sql-migrations` and `sqlite` for schema changes.

Resolve the database through `PWF_DATABASE_PATH` or the platform local-data default in `database_path`.
Migration setup creates the parent directory and database, enables WAL and foreign keys, and opens one migration connection.
Acquire `BEGIN IMMEDIATE` before inspecting the ledger, because SQLx's SQLite migration lock does not serialize runners.
The migration transaction must finish within ten seconds, with a five-second SQLite busy timeout.
SQLx records schema changes and ledger entries within that transaction.
Close the migration pool before opening the bounded runtime pool.

Require the ledger to match an exact ordered prefix of the embedded catalog before applying anything.
Reject unknown versions, gaps, duplicates, failed entries, changed descriptions, and checksum drift.
Verify foreign-key integrity before committing and complete ledger equality before serving.
Do not repair or rebaseline an existing database automatically.
`pwf-server doctor` checks compatibility through a read-only pool and permits pending migrations without applying them.
Startup detects incompatible history as a permanent failure and exits 78 on Linux; installed systemd units exclude that code from automatic restarts.
Managed launchd and Task Scheduler processes suppress retries for this failure; offline diagnostics retain the cause even when the service is stopped.

`crates/pwf-infra/src/database/snapshot.rs` reuses `check_database_compatible` and `migrate_database` to forward-migrate a `pwf data import` snapshot in a staging file; see [`cli.md`](cli.md) for that command's ownership split.

Task files use canonical `created_at` and `completed_at` values as described in [`task.md`](task.md).
Database migration does not scan or transform vault metadata.

## Verification

Keep fresh bootstrap, repeat execution, failure rollback, and invalid-ledger tests with the migration runner.
Keep concurrent startup and data-preservation coverage in `pwf-migrator`.
Process tests start the bundled server with an isolated `PWF_DATABASE_PATH` and `PWF_RUNTIME_DIR`, then exercise the CLI against it.
Follow [`verification.md`](verification.md) for the required repository gates.
