# Application operations

Keep an operation's request, result, error, decisions, database workflow, external calls, and private support in its request-named module with a public `execute` entrypoint.
Keep feature store contracts, errors, and projections beside their operations.
Make gathering inputs, deciding, and applying effects visible in the operation.
Extract a pure policy when its complexity or a second production caller warrants it; keep simple decisions inline.

Ports describe application-facing capabilities; infrastructure implements them.
Avoid generic CRUD or entity-tracking frameworks.
Operations own transaction sequencing and completion; feature stores receive an explicit database or transaction context and do not control transactions or savepoints.
Slices using SQLx directly keep their database workflow in the operation.
Model constructors check stable values; operations check current filesystem, database, and process facts.

[Backend](../../docs/agents/backend.md#application-database-stores) describes shared stores and cache coordination.
