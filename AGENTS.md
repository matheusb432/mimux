# Mimux

Mimux is a Linux phone terminal and file viewer built as a Rust workspace with a Leptos CSR client.

Use Cargo for Rust dependencies and `just` as the repository command interface.

## Verification

Finish changes with:

```sh
just fmt
just check
just test
```

Raw Cargo commands are useful for focused feedback, but they do not replace the repository gate. Use `just --list` and the module-specific listings to discover the current command surface.

## Rules

- Never edit the [README](./README.md)

## Task guides

- [Files feature](docs/agents/files.md): start here for directory browsing, search, previews, uploads, or their ownership across crates.
- [Terminal feature](docs/agents/terminal.md): start here for sessions, terminal streams, tabs, activity, or quick-read integration.
- [Project architecture](docs/agents/architecture.md): read before changing crate ownership, dependency direction, or cross-boundary behavior.
- [CLI work](docs/agents/cli.md): read before changing the installed `mimux` command, local health checks, or Tailscale Serve management.
- [Backend work](docs/agents/backend.md): read before changing application operations, infrastructure adapters, the server process root, or terminal streams.
- [Client work](docs/agents/client.md): read before changing the Leptos client or its browser behavior.
- [Verification](docs/agents/verification.md): read before runtime verification or finishing a change.
- [Planning](docs/agents/planning.md): read before writing a significant product, architecture, or workflow specification.
