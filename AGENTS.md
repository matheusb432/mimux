# Agent Instructions

This repository is for planning and building `mimux`: a phone-assisted SSH agent / CLI experience. The stack and exact product scope are not decided yet, so agents must keep early work focused on discovery, specs, prototypes, and tooling.

## Planning First

- Do not choose a production stack unless the user explicitly asks for that decision.
- Prefer writing short specs, tradeoff notes, and prototypes over committing to app structure.
- Write specs and design docs as Markdown (`.md`) by default.
- Keep generated planning artifacts under `docs/` unless the user asks for another location.

## Toolchain

- `scoop` is the required dependency manager on Windows. Install prebuilt CLI tools (psmux, future binaries) via scoop, not winget or ad-hoc downloads. (`sapp-serve` is our own Rust binary built from `server/`; it gets a scoop manifest once a release is published — see `docs/ADR/0001-ttyd-unusable-on-native-windows.md`.)
- Pin versions with local scoop manifests under `config/scoop/`. `just install` installs from those manifests and bootstraps scoop if absent.
- Do not reintroduce `.tools/` portable-download installs; that approach caused running-exe file locks.

## Repo Rules

- **Respond in English.** Code, identifiers, and commit messages follow the conventions established once a stack exists.
- **Never push agentically** — pushes are human-only. Commit locally; never run `git push`.
- **Commit style (conventional).** `type(scope?): subject` — lowercase; no trailing period.
- **Comments: brief, only when WHY is non-obvious.**
- Avoid application code changes until the product direction and stack are chosen.
## Claude Code skill bridge

`.claude/skills` is a generated, gitignored link to `.agents/skills` (Claude Code cannot scan
`.agents/` natively; Codex reads it directly). `just bootstrap` recreates it via the shared
helper `~/agent-kit/repo-bootstrap/link-claude-skills.ps1` (owned by dotfiles;
deploy with its `just sync-agent-kit`). If the skills directory was just created,
restart Claude Code to pick it up. Portable skills always live in `.agents/skills/` —
never as a real `.claude/skills/` directory.
