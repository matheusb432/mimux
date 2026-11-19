# Verification

Start with the cheapest test at the layer that owns the behavior, then expand to every boundary the change crosses.
mimux's [Verification](../verification.md#tasks-module-changes) owns the gates and where the tasks module's tests run.

## Boundary checks

CLI flags, stdout, stderr, exit codes, subprocess protocols, and installed-binary behavior require process coverage in `crates/pwf-tests/tests/binary/` or `e2e/`, which `just tasks test-process` runs.
Neovim plugin and `pwf-nvim` changes require `crates/pwf-tests/tests/plugin.rs` and a smoke test in Neovim with fzf-lua; MCP server changes require `crates/pwf-tests/tests/stdio.rs`.
Do not add tests for `--help` commands or generated help output.
Use hermetic executables on `PATH` for subprocess contracts instead of depending on host tools.

Replication changes require the record kind tests that [`replication.md`](replication.md#verification) lists.

gRPC changes require real-listener coverage through generated clients in `crates/pwf-tests/tests/module/`.
Cover OS access controls, success, validation and status mapping, every confirmation stream, health and reflection, at least one enforced limit or deadline, and bounded shutdown while a stream remains open.

Unix IPC changes require live-owner collision, stale recovery, private permissions, symlink/non-socket rejection, and replacement-safe cleanup tests.
mimux's gates run on Linux; Windows and macOS code paths are not compiled there.

After a verified change, `just update` installs `pwf`, `pwf-nvim`, `pwf-mcp`, and mimux-server on both boxes; smoke-test the installed `pwf` against the restarted server.
