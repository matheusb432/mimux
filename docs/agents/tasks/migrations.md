# Persistence migrations

The tasks module's tables live in mimux's database; mimux-migrator applies the tasks catalog after core's and the git module's, as [Backend](../backend.md#database-lifecycle) describes.

## Authorities

| Concern | Authority |
| -- | -- |
| Ordered migration catalog and capture triggers | `crates/mimux-migrator/migrations_tasks/` |
| Schema snapshot | `crates/pwf-infra/schema.sql`, refreshed by `just infra schema` |
| Test databases | `FIXTURE_MIGRATOR`, `migrate_database`, and the template copies `migrated_test_database` and `copy_migrated_database` in `crates/pwf-infra/src/database.rs` |
| pwf-server's legacy database | `crates/pwf-infra/src/database/legacy_import.rs` |

## Catalog

Each table carries the `tasks_` prefix, and each replicated table carries the replica layer's capture triggers, which [Replication](replication.md#record-kinds) maps to record kinds.
Add changes as sequential, simple SQLx migrations to the tasks catalog and preserve applied SQL bytes and identities; use `sql-migrations` and `sqlite` for schema changes.
SQL macros check queries against the development database that `just setup` and `just infra migrate-dev` create.

The module keeps no project table of its own: `tasks_project_settings` holds its settings keyed by project ID, without a foreign key into core's catalog.
`tasks_legacy_projects` holds the title, source, task directory, and creation and pause times of projects the module knew before core's list owned them, which mimux-server registers in core and then deletes; the settings migration and the legacy import fill it.

Task files use canonical `created_at` and `completed_at` values as described in [`task.md`](task.md); database migration does not scan or transform vault metadata.

## Legacy database

The module's first start imports pwf-server's database in one transaction when its own ledger ends at pwf's migration 8, refuses any other, and renames it `pwf.sqlite3.imported`; [the tasks guide](README.md#hosting) owns where it is read.
Each replicated row keeps the version pwf's replication gave it, and rows from before replication take a version when the replica store next opens; pause versions stay behind, since pause is core's.

## Verification

`crates/mimux-server/tests/tasks_module.rs` imports a legacy database through the isolated server; `crates/pwf-infra/src/database.rs` migrates a populated catalog to the settings tables; `crates/mimux-infra/tests/workspace_capture.rs` checks that every replicated table carries its triggers.
Follow [Verification](../verification.md#tasks-module-changes) for the repository gates.
