# Verification

## Command authority

Use `just --list`, `just --list frontend`, and `just --list backend` as the current command authority. Focused Cargo commands are useful while iterating, but every finished change must pass the root binding gate:

```sh
just fmt
just check
just test
```

## Server and application changes

- Exercise pure feature decisions with focused tests beside the owning application operation.
- Exercise endpoint and CLI contracts with the relevant integration target under `crates/backend/mimux-server/tests`.
- Use `just up` for a hermetic live server drive. Read the emitted address and state location, then exercise the affected surface through a browser or protocol client.
- Keep adapter verification hermetic: isolate configuration and data, provide external executables through the child environment, and do not read the user's live application state.

A focused command such as `cargo test -p mimux-server --test <target>` provides quick feedback. It does not replace `just check` and `just test`.

## Client and browser changes

Use `just build-client --release` when only a client artifact is needed. For routing, lifecycle, DOM, PWA, or served-client behavior, build the embedding server before the browser gate:

```sh
just build --release
just test --e2e
```

Use `just test --all` when the full verification matrix is required.
