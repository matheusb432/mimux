# Git module

Mimux-server hosts gtl's gRPC services, watches project and worktree status, and launches the git window.
`gtl` and its terminal UI connect through [mimux-server's local socket](../backend.md#local-socket). Mimux clients, including mimux-gui's [git window](../../gui/git.md), use the authenticated listener.
See [Architecture](../architecture.md#crate-owners) for how the git module fits into the workspace.

```mermaid
flowchart TB
    subgraph frontends["Frontend process roots"]
        cli["gtl-cli<br/>Terminal commands"]
        window["mimux-gui<br/>Git window"]
    end
    client["gtl-client<br/>Client adapters"]
    server["gtl-server<br/>Git module in mimux-server"]
    application["gtl-application<br/>Use cases and ports"]
    infra["gtl-infra<br/>Concrete adapters and offline HTML"]

    cli --> client
    window -->|"Authenticated gRPC"| client
    client -->|"Native gRPC"| server
    server -->|"Executes"| application
    application -->|"Calls injected adapters"| infra
```

## Crates

CLI syntax comes from the Clap definitions and comments in `crates/gtl-cli/src/cli.rs`.

| Crate | Responsibility |
| --- | --- |
| `gtl-cli` | Parse CLI intent, prompt, build terminal UI launches, format output, and choose exit status |
| `gtl-client` | Adapt native gRPC over mimux-server's local socket; decode typed failures |
| `gtl-application` | Git use cases, viewer sessions, cache, diff projection, and their SQL |
| `gtl-models` | Pure domain values and typed failure vocabulary |
| `gtl-parser` | Pure diff classification and optional syntax tokens |
| `gtl-wire` | Handwritten contracts and optional protobuf and gRPC codecs |
| `gtl-infra` | Git, filesystem, settings and database adapters, the record kinds, and the static HTML artifacts |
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

[The host](../../../crates/mimux-server/src/git_module.rs) resolves gtl's data root and starts [the module](../../../crates/gtl-server/src/module.rs). If the module fails to start, mimux-server continues serving other requests.
gtl's data root is `git-tools` beside the application's data root, or `GIT_TOOLS_DATA_DIR` outside hermetic mode; it holds artifacts and diffs.
The host passes the module core's project list as [its project catalogue](../../../crates/mimux-server/src/git_module/catalogue.rs). See [managed projects](projects.md) for the settings the module stores separately.
The module's tables live in mimux's database under the git catalog, `crates/mimux-migrator/migrations_git/`, whose names start with `git_`; [Backend](../backend.md#database-lifecycle) owns catalogs and ledgers.
The module reaches them through SQLx on [one pooled connection of its own](../../../crates/gtl-infra/src/app_state/state.rs), so its SQL statements run one at a time. The SQL lives in gtl-application. Code on blocking threads, including status watches and synchronous port adapters, waits through the state's `block_on`.
`config.toml` stays gtl's settings file, apart from the `[[projects]]` entries it ignores; a hermetic server keeps its own beside its data.

`gtl server status` and `gtl doctor` reach the module through the local socket; `gtl server`'s lifecycle verbs point at `mimux up` and `mimux down`.
The git window calls the module's viewer services through `gtl-client`'s `ViewerClient`. The window and module must agree on `VIEWER_PROTOCOL_VERSION` in `crates/gtl-wire/src/viewer.rs`.
[The host](../../../crates/mimux-server/src/git_module.rs) gives the module the command that starts the window for a diff, and a hermetic server gives none, so its diffs render as artifacts.

See [diff rendering](diff-template.md) for row ownership, [managed projects](projects.md) for catalogue behavior, [terminal UI](terminal-ui.md) for terminal screens, and [failure contract](failure-contract.md) for caller-facing errors.
Read [viewer push](viewer-push.md) for server-owned push operations and [settings recovery](viewer-settings.md) for invalid configuration.
User-facing behavior lives in [the gtl guides](../../git/).

Put OS-specific Rust in the narrowest owning crate; mimux's Linux gates do not compile the module's Windows and macOS code.
