# xtask

`xtask` owns repository automation that needs Rust code. It is a workspace member and runs through the root `justfile` as `cargo run --quiet -p xtask -- <verb>`.

## Layout

- `src/main.rs` parses arguments, dispatches a verb, and maps errors to a nonzero exit.
- `src/cli.rs` defines the clap command surface and help text.
- `src/process.rs` runs external commands and captures their output.
- `src/task.rs` executes ordered steps and renders gate results.
- `src/verbs/` contains build, check, format, test, release, and runtime operations.
- `tests/cli.rs` covers the command argument surface.

## Add a verb

Add the command to `src/cli.rs`, implement it under `src/verbs/`, and add an argument-surface test. Keep recipe bodies as forwarders. Put subprocess orchestration, output capture, and validation in `xtask`.

## Run

```bash
just check
just test
cargo test --quiet -p xtask
```
