---
name: verify
description: Use in mimux to verify a server/application change at runtime — one command, hermetic by default.
---

# Verify (sapp-serve runtime drive)

- `just up` — debug-build both halves and run `sapp-serve --hermetic` in the foreground: repo-local scratch state under `.run/dev-state/`, null zellij/loom adapters, resolved port/state printed to stderr at startup. Drive the changed surface with curl.
- Endpoint and CLI contracts are tests, not prose: HTTP surfaces live in `crates/server/tests/*.rs`, the hook CLI contract in `crates/server/tests/hook_cli.rs`. Verify a change by running the focused suite, e.g. `cargo test -p sapp-serve --test tab_profiles_endpoints`.
- Debug builds never touch real state (`~/.local/state/sapp-phone-app`): silent defaults are hermetic; explicit `--state-dir`, `XDG_STATE_HOME`, `--zellij`, or `--loom` opt back in (explicit signals always win).
- WebSocket surfaces (`/ws?session=`, `?term=`): the hermetic suites in `crates/server/tests` already cover them — don't hand-roll a WS drive unless the change is WS-specific.
