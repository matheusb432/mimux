# Mimux

Mimux is a phone terminal and file viewer with a Rust server, installed CLI, and Leptos CSR client.

Use Cargo for Rust dependencies and `just` as the repository command interface.

## Verification

Finish changes with:

```sh
just fmt
just check
just test
```

Focused Cargo commands do not replace these gates.
Use `just --list` and `just --list <module>` to discover recipes in the checkout.

## Rules

- Never edit the [README](./README.md).

## Task guides

Read the guide for the affected behavior and implementation boundary.

- [Files](docs/agents/files.md): browsing, search, previews, and uploads.
- [Terminal](docs/agents/terminal.md): sessions, streams, tabs, activity, quick-read, and terminal settings.
- [Architecture](docs/agents/architecture.md): crate ownership and dependency direction.
- [CLI](docs/agents/cli.md): installed commands, service lifecycle, health, and private access.
- [Backend](docs/agents/backend.md): database lifecycle, stores, diagnostics, and adapters.
- [Client](docs/agents/client.md): workspace navigation and shared UI contracts.
- [Verification](docs/agents/verification.md): test selection, runtime checks, and benchmarks.
- [Planning](docs/agents/planning.md): product specifications and implementation plans.

## Maintaining agent docs

Update the owning instruction or guide when a change alters its contract, source path, or verification procedure.
Keep each rule in one place and link to it elsewhere.
Link to source for flags, schemas, defaults, limits, and dependency policy instead of copying their values.
Describe current constraints; keep implementation history in Git.
