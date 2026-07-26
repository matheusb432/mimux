---
name: verify
description: Use in mimux to verify a server/application change at runtime — one command, hermetic by default.
---

# Verify (sapp-serve runtime drive)

- `just up` - debug-build both halves and run `sapp-serve --hermetic` in the foreground: repo-local application data under `.run/dev-state/data`, null multiplexer/loom adapters, and the resolved data root and port printed to stderr at startup. Drive the changed Terminal or Files surface with the browser or curl.
- Application operation contracts live beside their operations under `crates/backend/application/src/<feature>/<operation>.rs`. Use their focused tests for decisions that do not require a process boundary.
- Endpoint and CLI contracts are tests, not prose: HTTP surfaces live in `crates/backend/server/tests/*.rs`. Verify a change by running the focused suite, e.g. `cargo test -p sapp-serve --test tab_profiles_endpoints`.
- Hermetic mode never reads real app config or invokes external adapters. Focused adapter tests select `--mux`, provide the executable on child `PATH`, and isolate configuration in a tempdir.
- Terminal WebSocket surfaces (`/ws?term=`) are covered by the hermetic suites in `crates/backend/server/tests`; do not hand-roll a WebSocket drive unless the change is WebSocket-specific.
