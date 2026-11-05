# Mimux

Mimux is a phone terminal and file viewer with a Rust server, installed CLI, and Leptos CSR client.

Use Cargo for Rust dependencies and `just` as the repository command interface.

## Verification

Finish changes with:

```sh
just fmt
just check
just test
```

Focused Cargo commands do not replace these gates.
Run `just setup` once in a fresh checkout or worktree: it creates the development database that SQL macros compile against and builds the client the server embeds, and the gates stop until it has.
It then compiles what the gates compile, without running tests, so their first run starts warm.
Use `just --list` and `just --list <module>` to discover recipes in the checkout.

## Rules

- Never edit the [README](./README.md).
- Run `just pet update` without asking once a verified change to mimux-pet is committed.
  It reinstalls the pet here and restarts a running Clawd on the new build, redrawing his windows on the live display; this rule permits that.
- Write artifacts such as screenshots, logs, reports, and audition mockups with their media and scripts under `.artifacts/<topic>/` in the main checkout, the first path `git worktree list` prints, even from a worktree, so they outlive it.
  Recipes and tools that write their own `.artifacts/` output keep writing it in the checkout that runs them.
- Keep specifications and implementation plans in their pwf task's files, the plan beside the task and other documents in its docs folder, never in this repository.

### Git guidance

- Before closing a task developed on another branch, squash its commits into one per major outcome,
  rebase them onto `main` and fast-forward `main` to them, with no merge commit.
  Then run `tools/git/fast-forward-other-box-main.sh` to fast-forward the other box's `main`, and
  remove the task's worktree and delete its branch.

## Task guides

Read the guide for the affected behavior and implementation boundary.

- [Files](docs/agents/files.md): browsing, search, previews, and uploads.
- [Apps](docs/agents/apps.md): configured local apps, their sockets, and how mimux fronts them.
- [Terminal](docs/agents/terminal.md): sessions, streams, tabs, activity, quick-read, and terminal settings.
- [Architecture](docs/agents/architecture.md): crate ownership and dependency direction.
- [CLI](docs/agents/cli.md): installed commands, service lifecycle, health, and private access.
- [Backend](docs/agents/backend.md): database lifecycle, stores, diagnostics, and adapters.
- [Client](docs/agents/client.md): workspace navigation and shared UI contracts.
- [Desktop pet](docs/agents/pet.md): Clawd's recipes, server link, directories, and their legacy fallbacks.
- [Verification](docs/agents/verification.md): test selection, runtime checks, and benchmarks.

## Maintaining agent docs

Update the owning instruction or guide when a change alters its contract, source path, or verification procedure.
Keep each rule in one place and link to it elsewhere.
Link to source for flags, schemas, defaults, limits, and dependency policy instead of copying their values.
Describe current constraints; keep implementation history in Git.
