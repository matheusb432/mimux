# Application operations

Name each operation's module after its request and expose a public `execute` function.
Keep the request, result, error, decisions, database work, external calls and private helpers in that module.
Keep feature store contracts, errors, and projections beside their operations.
Make it easy to see where the operation gathers inputs, makes decisions and applies effects.
Keep simple decisions inline. Extract a pure function for complex decisions or logic shared by a second production caller.

Ports describe application-facing capabilities; infrastructure implements them.
Avoid generic CRUD or entity-tracking frameworks.
Operations start and finish transactions. Pass a database or transaction context to feature stores and keep transaction and savepoint control out of those stores.
When using SQLx directly, keep the database workflow in the operation.
Check stable values in model constructors. Check current filesystem, database and process state in the operation.

[Backend](../../docs/agents/backend.md#application-database-stores) describes shared stores and cache coordination.
