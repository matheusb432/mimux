# Infrastructure adapters

Keep concrete SQL, storage decoding, filesystem access, external executables, multiplexer drivers, and PTYs here; keep business decisions in application operations.
Feature stores use the caller's database or transaction context and do not begin, commit, roll back, or create savepoints, including through transaction-control SQL.

- Route runtime project mutations, including foreign-key effects, through the shared stores so [ProjectCache](src/projects/project_cache.rs) remains coherent.
- Read [the cache contract](../../docs/project-catalog-cache.md) before changing write admission, commit completion, invalidation, or refetch coordination.
- Refresh [schema.sql](schema.sql) with `just infra schema` after changing the migration catalog; `just check` checks catalog and snapshot drift.
- Use `just infra migrate-dev` to refresh SQLx's disposable online-check database; there is no query cache to maintain.
- Keep routine tmux pane scans and quick-read directory lookups at debug and process failures at warn; info-level directory logs can feed back into quick-read when it follows the server log.
  An unsuccessful exit the adapter reads as an answer, such as a host without a tmux server or a missing pwf task, is routine rather than a failure.
- Isolate adapter tests from user state and inject external executables through the child environment.

[Backend](../../docs/agents/backend.md) describes migration startup, diagnostics, usage credentials, and store coordination.
