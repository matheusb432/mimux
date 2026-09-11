# Verification

## Command authority

Use `just --list` and the `cli`, `frontend`, `infra`, and `server` module listings as the current command authority. Focused Cargo commands are useful while iterating, but every finished change must pass the root binding gate:

```sh
just fmt
just check
just test
```

## Server and application changes

- Exercise pure feature decisions with focused tests beside the owning application operation.
- Exercise endpoint and CLI contracts with the relevant integration target under `crates/mimux-server/tests`.
- Use `just up` for a hermetic live server drive. Read the emitted address and state location, then exercise the affected surface through a browser or protocol client. The structured log lands in `.run/dev-state/logs/mimux-server.jsonl`; set `MIMUX_LOG=debug` before starting to include tmux pane scans.
- Keep adapter verification hermetic: isolate configuration and data, provide external executables through the child environment, and do not read the user's live application state.

A focused command such as `just test -p mimux-server --test <target>` provides quick feedback. It does not replace `just check` and `just test`.

## Client and browser changes

Use `just build-client --release` when only a client artifact is needed. For routing, lifecycle, DOM, PWA, or served-client behavior, run the release-building browser gate:

```sh
just test-e2e
```

Use `just test-e2e-evidences` to retain passing screenshots. Use `just test-all` when the full verification matrix, including doctests, is required. Use `just coverage` for Nextest and doctest coverage.
