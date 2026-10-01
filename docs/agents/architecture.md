# Project architecture

The root `Cargo.toml` owns current workspace membership. This document owns the stable semantic boundaries. The architecture gate run by `just check` reads Cargo metadata and enforces dependency direction; file placement and boundary thickness remain review concerns.

## System shape

| Role | Responsibility |
| -- | -- |
| Models | Validated domain vocabulary, entities, value objects, and local invariants |
| Wire | Protobuf gRPC and WebTransport boundary types |
| Application | Feature operations, business decisions, transaction boundaries, and external capability ports |
| Backend libraries | Pure backend computation without workspace dependencies, such as Tree-sitter syntax highlighting |
| Infrastructure | Concrete database, filesystem, project-source, multiplexer, and PTY adapters |
| Native service | Platform-specific current-user registration and lifecycle shared by installed process roots |
| Migration library | Embedded migration catalog, serialized application, and ledger validation |
| Server | gRPC, embedded assets, WebTransport, server-process CLI, process composition, and long-lived stream lifecycles |
| Installed CLI | TOML configuration, native user-service lifecycle, local health, explicit Tailscale Serve management, and authenticated project RPC commands |
| Distribution | The single Cargo package that exposes the CLI and server process roots as installed binaries |
| Frontend transport | Sans-I/O client connection state |
| Frontend libraries | Reusable client support independent of the client process root |
| Client | Leptos application composition, views, reusable product state, and shared browser UI |
| Automation and tests | Repository tasks and process-level verification |

Models and application policy sit inside adapter and presentation concerns. Backend crates do not depend on frontend crates, and frontend crates do not depend on backend crates.

## Dependency policy

Within the workspace crate graph:

- Every workspace package has an architecture role; unclassified packages fail the architecture gate.
- Models do not depend on other workspace crates.
- Wire depends only on models.
- Backend libraries do not depend on other workspace crates.
- Application depends only on models, wire, and backend libraries.
- Native service does not depend on other workspace crates.
- The migration library does not depend on other workspace crates.
- Infrastructure depends only on models, application, backend libraries, the migration library, and native service.
- The server may depend on models, wire, application, infrastructure, and backend libraries, never frontend crates.
- The installed CLI may depend on native service, models, wire, and the reusable gRPC client. Project commands use that client with the private host credential; service, health, and access commands keep their existing executable boundaries.
- The distribution package depends only on the installed CLI and server process roots. It contains no product decisions.
- Frontend transport depends only on wire.
- Frontend libraries and the client may depend on models, wire, transport, and frontend libraries, never backend crates.
- Automation may not depend on product or test crates, because every `just` recipe that runs xtask would recompile them first. Test harnesses may drive the complete product.

Keep this policy at crate granularity. Source layout, operation names, handler thickness, and purity inside a crate require semantic review rather than source-scanning gates.

`mimux-native-service` owns one contract with separate adapters: `service-manager` and systemd user services on Linux, modern `launchctl` LaunchAgents on macOS, and `windows-rs` Task Scheduler integration on Windows 11. Windows runs the ordinary console server with the interactive user's least-privilege token. Lifecycle state is separate from listener/process health; the installed CLI owns the latter.

## Backend functional architecture

Application feature slices own use cases. Keep an operation's request, result, error, decisions, database workflow, external calls, and private support in one request-named module with one public `execute` entrypoint.

Keep the gather-decide-act flow visible:

1. Gather the exact external values needed by the decision.
2. Decide from local values without effects when the decision has enough substance to stand alone.
3. Apply the result through explicit database or external capability calls.

Keep readable decisions inline. Extract a pure policy only when substantial complexity or a second production caller earns it. Keep support private until an owning parent or existing crate-level caller requires wider visibility.

Application ports represent meaningful application-facing capabilities. Infrastructure supplies their concrete adapters. Project operations use `ports::app_db::AppDb`: one shared dependency exposes feature stores, and interactors explicitly pass a database or transaction context to their methods. Store traits, errors, and projections belong in their owning feature slice, such as `projects::project_store`; the `app_db` port composes those contracts. Interactors own transaction starts, commits, and business decisions. Store methods never start transactions, create savepoints, or commit; they execute named persistence operations and may return typed projections spanning tables. Infrastructure owns SQL, storage decoding, and cache coordination. The transaction handle adds lifecycle coordination, not a query language, entity tracking, or generic CRUD framework. Existing unmigrated slices still use SQLx directly; extend the store boundary when migrating them.

The server is the process root and a transport adapter. An endpoint translates boundary values, calls exactly one application operation, and maps the result to the protocol response. If a request needs multiple operations or a feature decision, compose that behavior in a new application operation. Long-lived byte and event pumps remain in the server because they own connection and process lifecycles rather than feature policy.

Wire DTOs own serialization. Do not put domain decisions in wire types or expose server/framework types to application and model crates.

The browser's `std::path` follows Unix rules whatever the server host is. Encode server paths for the wire with `mimux_models::host_path::to_text`, which writes Windows paths with `/` separators, and validate absolute paths from either side with `host_path::is_absolute`.

## Frontend architecture

The client dependency direction is `app -> views -> shared`:

- `app` owns composition, routing, persistent navigation, global styles, and application-lifetime listeners.
- `views` owns product features, including route screens, components, state, API operations, and browser adapters.
- `shared` owns domain-free UI and browser infrastructure.

Feature code stays together under `views/<feature>`, including settings screens and reusable operations.
Features may consume another feature's reusable modules; those modules must not depend on consuming screens or their private state.
`app` composes provider lifetimes and routing.
See [Client work](client.md) for module ownership and interaction rules.

Frontend transport keeps connection state independent of the browser framework. The client consumes models and wire contracts without depending on backend implementation crates.
