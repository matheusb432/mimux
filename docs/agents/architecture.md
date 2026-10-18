# Project architecture

[Cargo.toml](../../Cargo.toml) owns workspace membership.
The [architecture gate](../../xtask/src/verbs/check_structure.rs) owns crate classification and allowed dependency edges and runs through `just check`.
Use its `PACKAGE_ROLES` and `allowed` definitions when adding a crate or changing dependencies.
File placement, operation boundaries, and purity require review.

## Crate owners

| Responsibility | Source owner |
| -- | -- |
| Domain vocabulary and local invariants | [Models](../../crates/mimux-models/src/lib.rs) |
| Serialized contracts and protocol encoding | [Wire](../../crates/mimux-wire/src/lib.rs) |
| Use cases, business decisions, capability ports, and transactions | [Application](../../crates/mimux-application/src/lib.rs) |
| Pure syntax highlighting | [AST parser](../../crates/mimux-ast-parser/src/lib.rs) |
| Database, filesystem, multiplexer, PTY, and native renderer adapters | [Infrastructure](../../crates/mimux-infra/src/lib.rs) |
| Native current-user service registration and lifecycle | [Native service](../../crates/mimux-native-service/src/lib.rs) |
| Embedded migration catalog and ledger validation | [Migrator](../../crates/mimux-migrator/src/lib.rs) |
| Process composition, endpoints, embedded assets, and stream lifecycles | [Server](../../crates/mimux-server/src/main.rs) |
| Installed command parsing, output, and process composition | [CLI](../../crates/mimux-cli/src/lib.rs) |
| CLI and server binary packaging | [Distribution manifest](../../crates/mimux/Cargo.toml) |
| Reusable gRPC client for the CLI and browser | [Client library](../../crates/mimux-client/src/lib.rs) |
| Sans-I/O connection and reconnect state | [Transport](../../crates/mimux-transport/src/lib.rs) |
| Leptos composition, views, and browser UI | [Browser](../../crates/mimux-browser/src/main.rs) |
| Shared UI values and localization | [UI contracts](../../crates/mimux-ui-contracts/src/lib.rs) and [i18n](../../crates/mimux-i18n/src/lib.rs) |
| Repository automation | [xtask](../../xtask/src/main.rs) |
| Performance workloads and browser measurement support | [Benchmarks](../../benchmarks/src/lib.rs) and [browser benchmarks](../../benchmarks/browser/src/lib.rs) |

## Application operations

Keep an operation's request, result, error, decisions, database workflow, external calls, and private support in one request-named module with a public `execute` entrypoint.
Feature store contracts, errors, and projections belong beside their operations.
Keep gathering inputs, deciding, and applying effects visible in the operation.
Extract a pure policy when its complexity or a second production caller warrants it; keep simple decisions inline.
Ports describe application-facing external capabilities; infrastructure implements them.
[Backend work](backend.md) owns database, adapter, and server implementation contracts; [CLI work](cli.md) and [Client work](client.md) own their implementation boundaries.

## Cross-boundary contracts

Models own domain invariants; wire types own serialization.
Value constructors accept concrete primitives and consume retained buffers; normalization keeps the supplied allocation.
Carry validated values through application APIs and extract primitives at serialization or native library boundaries.
[Model constructors](../../crates/mimux-models/src/lib.rs) own stable value checks; operations still check current filesystem, database, and process facts.
Keep server and browser framework types out of model and application APIs.
Backend implementation crates and frontend implementation crates remain independent;
the shared client owns gRPC and optional native WebTransport support.
The CLI composes the Linux Ghostty companion and terminal attachment.
[Desktop interactors](../../crates/mimux-application/src/ghostty.rs) own profile selection,
catalogs, tab reconciliation, and appearance preview, save, and expiry.
The desktop retains typed tab records across profile subscriptions and projects them into wire responses at its controller boundary.
The CLI implements [remote capability ports](../../crates/mimux-application/src/ghostty/ports.rs)
with [RPC forwarders](../../crates/mimux-cli/src/rpc/desktop_client.rs) and owns process,
signal, and stream lifecycles. [Infrastructure](../../crates/mimux-infra/src/ghostty.rs)
supplies settings files and native D-Bus adapters; the GTK extension owns renderer control.
[Desktop appearance models](../../crates/mimux-models/src/ghostty.rs) own value constraints; [JSON decoding](../../crates/mimux-wire/src/ghostty/appearance.rs) constructs them from owned primitives.
[Shader requirements](../../crates/mimux-application/src/ghostty/require_desktop_shader.rs) check the file's current existence and size through the settings port.
Automation must not depend on product or test crates, because invoking xtask would rebuild those crates before the task runs.

Application ports describe capabilities, not generic CRUD or entity-tracking frameworks.
[AppDb](../../crates/mimux-application/src/ports/app_db.rs) composes feature stores; [Backend work](backend.md#application-database-stores) describes their runtime cache and transaction contract.
The server owns connection lifecycles; application operations own terminal target and file-access decisions.

Browser `std::path` follows Unix rules even when the server runs on Windows.
Use [host_path](../../crates/mimux-models/src/host_path.rs) to encode server paths with `to_text` and validate cross-platform absolute paths with `is_absolute`.

Native lifecycle adapters register current-user services without an administrator requirement.
Keep platform mechanics in `mimux-native-service`; listener and process health belong to the CLI.
Use [Platform installation](../platform-installation.md) for platform setup and [Verification](verification.md#native-platforms) for native checks.
