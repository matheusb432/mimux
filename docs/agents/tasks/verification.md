# Verification

Start with the cheapest test at the layer that owns the behavior, then expand to every boundary the change crosses.

## Required gates

The [justfile](../../justfile) owns the repository recipes.

| Change | Commands |
| -- | -- |
| Documentation only | `just fmt-check` and `git diff --check` |
| Internal Rust behavior | Focused crate tests, then `just check` and `just test-all` |
| CLI behavior | Focused owner tests, then `just check`, `just build`, and `just test-all` |
| Neovim plugin or `pwf-nvim` | `just test-nvim`, then `just check` and `just test-all`; smoke-test picker changes in Neovim with fzf-lua |
| MCP server or `pwf-mcp` | `just test-mcp`, then `just check` and `just test-all` |

Apply the [boundary checks](#boundary-checks) for each interface the change crosses.

## Benchmarks

Read [benchmark procedures](benchmarks.md) for performance changes.
Capture the relevant baseline before editing and compare with builds and tests idle.

## Boundary checks

CLI flags, stdout, stderr, exit codes, subprocess protocols, and installed-binary behavior require binary coverage.
Do not add tests for `--help` commands or generated help output.
Use hermetic executables on `PATH` for subprocess contracts instead of depending on host tools.

Replication changes require the two-server tests in `crates/pwf-server/tests/replication.rs`, whose servers reach each other through the peer socket layout, besides the lower-layer merge tests that [`replication.md`](replication.md) lists.

gRPC changes require real-listener coverage through generated clients.
Cover OS access controls, success, validation and status mapping, every confirmation stream, health and reflection, at least one enforced limit or deadline, and bounded shutdown while a stream remains open.

`just check` verifies Rust and protobuf formatting, protobuf linting, Clippy, ast-grep scans, and the committed SQLx query cache.
`just test` runs workspace tests through Nextest, `just test-binary` runs CLI process contracts, `just test-nvim` runs plugin contracts in headless Neovim, `just test-mcp` runs MCP contracts over stdio, `just test-e2e` runs lifecycle journeys, and `just test-all` runs every test scope with the Cargo-metadata architecture gate and ast-grep scan.
`just setup` fetches dependencies and builds what `just check` and `just test` compile without running tests, so a fresh clone or session worktree reaches those gates warm.

After a verified CLI change, run `just update`, confirm the native `pwf-server` user service (or Windows sign-in task) is active, and smoke-test the installed global `pwf`.
Repository tests do not refresh either installed binary.
`just update` then installs the same commit on the other box, gus or the tower, through `loom box update`.
When this checkout has no uncommitted changes and the other box fast-forwards to its commit, it gets this box's built files and installs them without compiling; otherwise it builds that commit.
`--dry` skips that step, and `--force` also replaces a build there with commits this checkout lacks.

Unix IPC changes require live-owner collision, stale recovery, private permissions, symlink/non-socket rejection, and replacement-safe cleanup tests.
Windows IPC changes require native named-pipe connection, multiple-client, ownership, busy-timeout, and generated-client tests on Windows.
Cross-compilation verifies Windows Rust paths but does not replace native Windows execution.
For a Linux-hosted Windows smoke test, use `just test-windows` with the prerequisites and VM conditions in [Windows smoke tests](../windows-smoke.md).
The macOS workflow runs the build, tests, packaging and launch agent lifecycle on GitHub Actions.
`just build` and `just ship` must enable the `pwf-app` `nvim` and `mcp` features so they include `pwf`, `pwf-server`, `pwf-nvim`, and `pwf-mcp`.
