# Agent Instructions

This repository builds `mimux`: a Linux-first phone-assisted SSH agent, terminal, and session-summary app. The current stack is a Rust workspace (`wire`, `domain`, `application`, `infra`, `server`) with a Leptos CSR client, zellij-backed terminal sessions, and `xtask`/`just` automation.

## Planning

- For significant product behavior, architecture, or workflow changes, write or update a short spec/plan before broad implementation.
- Prefer focused tradeoff notes and small prototypes when scope is unclear.
- Write specs and design docs as Markdown (`.md`) by default.
- Keep generated planning artifacts under `docs/` unless the user asks for another location.

## Toolchain

- **Linux-first** (ADR-0004). Toolchain: rustup/cargo (+ `wasm32-unknown-unknown` target and `trunk`), `zellij`, and `node` for browser tests. The Leptos client is styled with Tailwind v4 utilities inline in `view!` (no Stylance, no `.module.css`); the Trunk `pre_build` hook runs the `xtask tailwind` verb, which provisions a pinned standalone Tailwind v4 CLI into the gitignored `.cache/` directory and compiles `crates/client/styles/tailwind.css` into `styles/generated.css` (also gitignored). No node is in the build path. The retired Windows stack (scoop manifests, psmux, Tabby) is preserved at the `windows-v0.1.0` tag — do not reintroduce it on the main line. zellij-first — tmux was retired in SSH-0023; the tmux era is preserved in git history.
- Backend responsibilities are split across workspace crates: `crates/wire` for shared serde DTOs, `crates/domain` for entities/value objects/invariants, `crates/application` for cqrsy vertical slices plus ports, `crates/infra` for concrete adapters, `crates/server` for the process root (clap/bootstrap, mediator wiring, axum endpoints, WebSocket dispatch, stream pumps, ops/picker), and `crates/client` for the Leptos UI. Put new logic in the layer that owns the responsibility instead of growing the server shell.
- `crates/server` still owns the `sapp-serve` process shell, including `up/down/status/pick`, but feature operations live behind `AppMediator` and `HookMediator` in `crates/server/src/state.rs`: `HookMediator` is only for `sapp-serve hook` tracking commands, and `AppMediator` is for the running server's HTTP operations. HTTP endpoint wrappers belong in `crates/server/src/http/endpoints/<feature>/<operation>.rs`, long-lived pumps belong in `crates/server/src/stream`, and dev/ops automation (TLS, agent, browser, build orchestration, architecture gates) lives in the repo-root `xtask` crate (`cargo run -p xtask -- <verb>`). Just recipes are thin bash forwarders (ADR-0005). New operational or dev-layer logic goes in Rust, not shell. ShellSpec is retired for automation coverage; `cargo test -p xtask` covers the `xtask` crate, while the binding gate is `just test`.
- Terminal opens are no longer zellij-coupled at the application layer: `ResolveTerminalOpen` (a pure policy in `crates/application`) decides attach-vs-plain-shell from live-session names and repo/home lookups, then the `ShellClient` port (`ZjShellClient` in `crates/infra`) opens a `ShellSession` — zellij only for reattaching to an already-live session, the user's login shell otherwise. The app never creates or resurrects a zellij session; `crates/application` and `crates/domain` stay multiplexer-agnostic, enforced by `xtask check-structure` banning the strings `zellij`/`zsh` there. The terminal picker offers profile tabs plus a "new shell in repo" action, not a live-sessions list.
- Before adding, changing, reviewing, or debugging `crates/server` (the `sapp-serve` binary), consult the **`thin-server`** skill (`.agents/skills/thin-server/`) — it covers the layer split, stream/PTY lifetimes, hermetic test mechanics, and the binding gate. Use `just test`, not raw `cargo test`: it includes client host tests, `just serve test`, `xtask check-structure`, workspace clippy with `-D warnings`, and the Rust test suites.
- `sapp-serve` embeds `crates/client/dist` at compile time. After any client change, rebuild both halves — `just build-client && just build` (or `just rebuild-serve` to also restart) — rebuilding either half alone serves a stale UI. `just up` is the hermetic dev loop (debug builds of both halves, scratch state under `.run/dev-state/`, no zellij/loom); `just ship` is the full local release bring-up (tests → release rebuild → tailscale serve → smoke).
- New browser specs under `tests/browser/*.spec.ts` are silently skipped by `just test --e2e` until registered in `BROWSER_SMOKES` in `xtask/src/commands/browser.rs`.
- Do not reintroduce `.tools/` portable-download installs; that approach caused running-exe file locks.

## Repo Rules

- **Respond in English.** Code, identifiers, and commit messages follow the conventions established once a stack exists.
- **Comments: brief, only when WHY is non-obvious.**

## Claude Code skill bridge

`.claude/skills` is a generated, gitignored link to `.agents/skills` (Claude Code cannot scan `.agents/` natively; Codex reads it directly). `just bootstrap` recreates the symlink with POSIX shell. If the skills directory was just created, restart Claude Code to pick it up. Portable skills always live in `.agents/skills/` — never as a real `.claude/skills/` directory.
