# Mimux patch to error-meta

This directory holds the source, tests and [MIT license](LICENSE) of error-meta 0.1.0, an unpublished derive library, at commit `399699caa4802ea420870d5a781ead8fd64f9a55`.
The copy keeps public clones and release builds independent of a separate checkout of that library.
The workspace manifest's `error-meta` dependency resolves to it by path; [Git](../../docs/agents/git/README.md) describes how gtl uses its derive.

## Change

- `Cargo.toml` points here in a comment, drops upstream's `[workspace]`, `[workspace.lints.clippy]` and `[lints]` tables, and lowers the syn requirement from 3.0.6 to the 3.0.3 this workspace locks.
- `README.md`, which `src/lib.rs` includes as the crate documentation, points here in place of upstream's guide.

`src/` and `tests/` are upstream's unchanged; upstream's examples and repository tooling are omitted.
The copy sits outside the workspace's members, so the repository's lint and test runs build it only as a dependency.

## Upgrading

Copy `src/`, `tests/`, `LICENSE` and `Cargo.toml` from the new upstream commit, reapply the changes above, and record the commit here.
