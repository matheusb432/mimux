# Git module

The git module is gtl's server role inside mimux-server: its gRPC services, project and worktree status watches, and the launch of the window that shows its diffs.
`gtl` and its terminal UI reach it on gtl's own socket; mimux's clients, mimux-gui's [git window](../../gui/git.md) among them, reach the same services on mimux-server's authenticated listener.
[Architecture](../architecture.md#crate-owners) places the module's crates; this guide owns their boundaries.

## Crates

CLI syntax is owned by Clap comments in `crates/gtl-cli/src/cli.rs`.

| Crate | Responsibility |
| --- | --- |
| `gtl-cli` | Parse CLI intent, prompt, build terminal UI launches, format output, and choose exit status |
| `gtl-client` | Adapt native gRPC over gtl's socket; decode typed failures |
| `gtl-local-transport` | The private per-user socket or named pipe and its connection policy |
| `gtl-application` | Git use cases, viewer sessions, cache, diff projection, and their SQL |
| `gtl-models` | Pure domain values and typed failure vocabulary |
| `gtl-parser` | Pure diff classification and optional syntax tokens |
| `gtl-wire` | Handwritten contracts and optional protobuf and gRPC codecs |
| `gtl-infra` | Git, filesystem, settings and database adapters, the legacy database import, the record kinds, and the static HTML artifacts |
| `gtl-tui` | Terminal UI screens, state, input, rendering, and theme styles |
| `gtl-server` | The module handle mimux-server starts: adapter composition, services, status watches, and viewer launch |
| `gtl-stage-trace` | Startup stage marks that compile to nothing outside benchmark builds |
| `gtl-tests` | Integration tests that drive the CLI, terminal UI and client against the module |

`gtl-models` re-exports `ErrorMeta` from `vendor/error-meta`; that library owns derive parsing and generation.
Git decisions belong in focused application operations; production CLI code sends intent through `gtl-client`.
Keep generated protobuf types out of `gtl-application` and `gtl-tui`: they use handwritten wire contracts and do not enable `gtl-wire/protobuf` or `gtl-wire/grpc`.

Keep `gtl-parser` independent of other workspace packages and usable on `wasm32-unknown-unknown` without its `syntax` feature, which `just git check-wasm` checks.
It performs no filesystem, process, network, clock, or global mutable work.

## Hosting

[The host](../../../crates/mimux-server/src/git_module.rs) resolves gtl's data root, binds gtl's socket, starts [the module](../../../crates/gtl-server/src/module.rs), and serves the socket until shutdown; the application serves on without the module when the socket stays taken.
gtl's data root is `git-tools` beside the application's data root, or `GIT_TOOLS_DATA_DIR` outside hermetic mode; it holds the socket, artifacts, diffs, and the legacy `gtl.db`.
The host passes the module core's project list as [its project catalogue](../../../crates/mimux-server/src/git_module/catalogue.rs); [managed projects](projects.md) owns what the module keeps beside it.
The module's tables live in mimux's database under the git catalog, `crates/mimux-migrator/migrations_git/`, whose names start with `git_`; [Backend](../backend.md#database-lifecycle) owns catalogs and ledgers.
The module reaches them through SQLx on [one pooled connection of its own](../../../crates/gtl-infra/src/app_state/state.rs), which serializes its statements; gtl-application owns the SQL, and code on a blocking thread, such as the status watches and the sync port adapters, waits on it through the state's `block_on`.
[The legacy import](../../../crates/gtl-infra/src/app_state/legacy_import.rs) moves gtl-server's own database into those tables on the first start that owns gtl's socket and renames it `gtl.db.imported`.
`config.toml` stays gtl's settings file, apart from the `[[projects]]` entries it ignores; a hermetic server keeps its own beside its data.

`gtl server status` and `gtl doctor` reach the module through gtl's socket; `gtl server`'s lifecycle verbs point at `mimux up` and `mimux down`.
The git window speaks the module's viewer services through `gtl-client`'s `ViewerClient`, and `VIEWER_PROTOCOL_VERSION` in `crates/gtl-wire/src/viewer.rs` refuses a window and a module built from different viewer contracts.
[The host](../../../crates/mimux-server/src/git_module.rs) gives the module the command that starts the window for a diff, and a hermetic server gives none, so its diffs render as artifacts.

See [diff rendering](diff-template.md) for row ownership, [managed projects](projects.md) for catalogue behavior, [terminal UI](terminal-ui.md) for terminal screens, and [failure contract](failure-contract.md) for caller-facing errors.
Read [viewer push](viewer-push.md) for server-owned push operations and [settings recovery](viewer-settings.md) for invalid configuration.
User-facing behavior lives in [the gtl guides](../../git/).

Put OS-specific Rust in the narrowest owning crate; mimux's Linux gates do not compile the module's Windows and macOS code.
