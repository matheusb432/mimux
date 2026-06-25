# Agent Instructions

This repository is for planning and building `mimux`: a phone-assisted SSH agent / CLI experience. The stack and exact product scope are not decided yet, so agents must keep early work focused on discovery, specs, prototypes, and tooling.

## Planning First

- Do not choose a production stack unless the user explicitly asks for that decision.
- Prefer writing short specs, tradeoff notes, and prototypes over committing to app structure.
- Write specs and design docs as Markdown (`.md`) by default.
- Keep generated planning artifacts under `docs/` unless the user asks for another location.

## Toolchain

- **Linux-first** (ADR-0004). Toolchain: rustup/cargo (+ `wasm32-unknown-unknown` target and `trunk` for the Leptos client), `zellij`, and `node` for browser tests. The retired Windows stack (scoop manifests, psmux, Tabby) is preserved at the `windows-v0.1.0` tag — do not reintroduce it on the main line. zellij-first — tmux was retired in SSH-0023; the tmux era is preserved in git history.
- Op-layer logic lives in `sapp-serve` Rust subcommands (`up/down/status/pick`, cargo-tested); dev/ops automation (TLS, agent, browser, build orchestration) lives in the embedded `xtask` crate (`cargo run -p xtask -- <verb>`, tested with `cargo test -p xtask`). Just recipes are thin bash forwarders (ADR-0005, extended to the dev layer per ADR-0010). New operational or dev-layer logic goes in a Rust subcommand, not in shell. ShellSpec is retired — all test coverage is `cargo test -p xtask`.
- Do not reintroduce `.tools/` portable-download installs; that approach caused running-exe file locks.

## Repo Rules

- **Respond in English.** Code, identifiers, and commit messages follow the conventions established once a stack exists.
- **Comments: brief, only when WHY is non-obvious.**
- Avoid application code changes until the product direction and stack are chosen.
## Claude Code skill bridge

`.claude/skills` is a generated, gitignored link to `.agents/skills` (Claude Code cannot scan
`.agents/` natively; Codex reads it directly). `just bootstrap` recreates the symlink with
POSIX shell. If the skills directory was just created, restart Claude Code to pick it up.
Portable skills always live in `.agents/skills/` — never as a real `.claude/skills/`
directory.
