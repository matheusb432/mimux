# Session changes

Session work also follows [`cli.md`](cli.md).
Dry-run uses a unary RPC.
Dispatch keeps preflight, the frontend decision, and execution on one bidirectional gRPC stream.

## Owners

| Concern | Owner |
| -- | -- |
| Parsing, confirmation, request mapping, and rendering | `crates/pwf-cli/src/task/session.rs` and `crates/pwf-cli/src/task/render/{session,session_confirmation}.rs` |
| Picking the tasks and choices when the IDs are omitted ([`tui.md`](tui.md#session-dispatcher)) | `crates/pwf-tui/src/session_dispatcher.rs`, `crates/pwf-tui/src/session_dispatcher/`, and `crates/pwf-tui/src/view/session_dispatcher.rs`; the remembered choices in `crates/pwf-client/src/session_dispatcher_state.rs` |
| The choices a session offers and how omitted ones resolve, which `session-options`, the dispatcher, and mimux's task picker share | `crates/pwf-models/src/session/options.rs` |
| The `session-options` listing ([`cli.md`](cli.md#session-options)) | `crates/pwf-cli/src/task/session/options.rs` |
| The request a session's tasks and choices map to | `crates/pwf-wire/src/proto/session.rs` |
| Everything that launches on the frontend's host: worktree creation, setup supervision, the program lookup, Codex thread creation, and argv | `crates/pwf-cli/src/task/session/{worktree,setup,launch,process_tree}.rs` and `crates/pwf-cli/src/task/session/launch/` |
| Tonic operation calls | `crates/pwf-client/src/task.rs` |
| The state machine and error classification of every confirmation stream | `crates/pwf-client/src/confirmation.rs` |
| RPC validation and status mapping | `crates/pwf-server/src/services/session.rs` |
| Dry-run plans | `crates/pwf-application/src/task/session/plan_session.rs` |
| Preparing one session: gathering tasks, blockers, claims, and paths, then the pure agent, title, prompt, and confirmation decisions | `crates/pwf-application/src/task/session/prepare_session.rs` and `crates/pwf-application/src/task/session/prepare_session/{session_facts,session_prompt}.rs` |
| Confirmation, the revision recheck, and the launch description | `crates/pwf-application/src/task/session/dispatch_confirmed_session.rs` |
| Provider-neutral domain values and native operation contracts | `crates/pwf-models/src/session.rs` and `crates/pwf-wire/src/task/session.rs` |
| Published session RPC contract | `crates/pwf-wire/proto/pwf/v1/session_service.proto` |
| Project-directory and worktree capabilities | Capability traits under `crates/pwf-application/src/ports/` |
| Setup progress reported since server start | `crates/pwf-application/src/task/session/session_setups.rs` |
| Directory and Git checkout adapters | `crates/pwf-infra/src/session/` |
| Process behavior | `crates/pwf-tests/tests/binary/session_confirmation.rs`, `crates/pwf-tests/tests/binary/session_dispatch.rs`, and `crates/pwf-tests/tests/e2e/session.rs` |

## Flow

1. The CLI maps one comma-separated task-ID value and the flags, or the dispatcher's selection and choices, into a generated request.
2. For dry-run, `PlanSession` calls `plan_session::execute`, which keeps the plan and warnings of `prepare_session::execute`.
   The CLI looks up the program and builds the argv it renders.
3. For dispatch, `DispatchSession` calls `dispatch_confirmed_session::execute`, which starts from the same `prepare_session::execute`.
   The server sends its prepared confirmation on the same stream and waits for one frontend decision.
4. The CLI renders one blocker-warning block before confirmation, even with `--yes`, and sends the decision without giving terminal ownership to the server.
5. After acceptance, `dispatch_confirmed_session::execute` acquires the task-writer guard through `ConfirmationClient::lock_task_writers` and revalidates every selected task against the adapter-issued revision retained from preflight.
6. Only after that recheck succeeds does the server answer with the inline launch: the agent launch description, the launch environment, and any worktree setup command.
7. The CLI prepares any provider state, starts the setup, and replaces itself with the agent process.

## Contracts

- Sessions always dispatch inline in the current terminal.
- The server never reads a terminal.
  Task deletion, closed-task activation, and session confirmation remain frontend-owned stream steps.
- The agent runs on the frontend's host, which may differ from the server's when the client socket is an SSH forward, so everything the agent depends on happens in the frontend: the program lookup, the worktree and its setup, Codex thread creation, and argv.
  The server stays provider-neutral: it plans, composes the prompt, and returns a launch description.
  Planning still resolves paths on the server, so both hosts must share the project path.
- Waiting for a confirmation decision never holds the task-writer guard.
  An accepted decision acquires the guard before revision validation and retains it until the launch description exists, allowing another PWF write to complete while the prompt is open and making the original preflight stale.
  The handler releases the guard before delivering the result, and no provider work runs under it.
- The server waits at most 30 minutes for a decision (`DEADLINE_EXCEEDED`) and 30 seconds for the task-writer guard (`UNAVAILABLE`, with nothing changed).
  Shutdown answers a prompt still waiting with `UNAVAILABLE`, and each stream's task is tracked so that accepted work gets the shutdown grace period.
  A result the frontend left before receiving is logged by session ID only.
- Frontend prompting races the confirmation stream; a stream that ends first abandons the prompt and restores the terminal.
  Dialoguer cannot be cancelled, so a prompt abandoned before it starts never touches the terminal, and one that has started is restored once it takes raw input, within a bound; `crates/pwf-cli/src/confirmation.rs` owns that workaround.
  Ctrl-C restores the cursor and ends by SIGINT.
  A result before preflight is a protocol violation; preflight/result deadlines and error classification belong to the client confirmation state machine.
  Exit behavior follows [`cli.md`](cli.md#exit-status).
- Requests carry no process environment.
  Agent processes, Codex threads, worktrees, and setups run from the frontend with its own environment.
  The server's only session subprocess is `git rev-parse --show-toplevel` during `-w:w` planning, with its own environment and a 10-second limit.
  Exclude request metadata, launch environments, prompts, and protobuf bodies from traces.
- The prompt stays out of the agent's arguments, which any process listing on the host shows.
  On Unix, Claude Code reads it on standard input from an unnamed temporary file and takes keys from `/dev/tty`; on Windows, which has no `/dev/tty` for it, the prompt follows `--` as one argument.
  Codex preparation queues it on the named thread with `thread/queue/add` through a second app-server, because the one that started the thread keeps it loaded and would run the turn itself; `codex resume` then starts it as the thread's first turn.
  When that app-server rejects the queue, as a Codex without one does, the prompt follows `--` as one argument, with a warning; a queue request it leaves unanswered aborts the launch, since the prompt may already wait on the thread.
- Because of that fallback, planning rejects a prompt above `LAUNCH_PROMPT_BYTES_MAX`, Linux's 128 KiB argument limit minus its terminator, before confirmation or any worktree, setup, or Codex thread exists.
- After dispatch, program lookup searches `PATH`, using `PATHEXT` on Windows and resolving relative entries against the launch directory.
  Codex preparation and the agent process use the same resolved executable.
  Dry-run checks that directory without starting a process; the earlier confirmation warning checks the frontend's current directory because preflight carries no launch directory.
- Codex preparation runs on a blocking thread after dispatch, with bounded request, overall, and reap deadlines in the frontend launch code.
  The app-server is killed and reaped on success, failure, and panic.
  A successfully named thread can launch after a failed shutdown, with a warning; a failure before naming reports the end of stderr and starts no setup.
- Before it runs Codex, the launch saves the named thread with its `PWF_SESSION` and working directory on the frontend's host, so `pwf-mcp` finds the dispatch when Codex's shared app-server daemon serves the thread, as [the MCP server](mcp.md#contracts) describes; a save that fails warns and still launches.
  `codex resume` with its `-c` effort override starts its own app-server rather than the daemon, so its MCP children inherit the launch environment.
- Accept one to eight unique task IDs from one project, the bound [`SESSION_TASKS_MAX`](../../../crates/pwf-models/src/session.rs) that mimux also gives an agent's linked tasks, since `PWF_SESSION` hands a session's tasks to its agent; `pwf task land` takes one session's IDs under the same bound.
  The value may be positional or supplied once through `--id`; it must be comma-separated, and a single ID may also be split as `FOO 1` after a bare project code.
  Reject space-separated positional IDs, repeated `--id` flags, duplicates, mixed projects, and larger collections before RPC dispatch.
  Omitting the IDs opens the dispatcher where a terminal can show it, as [`cli.md`](cli.md#session-dispatcher) describes, and its selection takes the same path as IDs on the command line; elsewhere it is a usage error.
- Resolve and validate every selected task before confirmation or dispatch.
  One failed task aborts the whole plan.
  A multi-task session starts one agent process; it does not fan out into independent sessions.
- Planning failures keep their cause.
  An unknown project and a missing task map to `NOT_FOUND`; a closed task, invalid task metadata, or an unusable project path to `FAILED_PRECONDITION`; a store read, including an ambiguous task identity, to `INTERNAL` because the vault port's error is opaque and every other task read classifies it the same way.
- Retain one opaque adapter-issued revision per selected task in the prepared dispatch.
  After acceptance, validate the complete set in one expectation-only task write set before returning the inline launch.
  Any changed task aborts the entire dispatch.
- Retain supplied task order for prompt blocks and the confirmation, which lists every task on its own line, its ID beside its title, cut to the terminal's width with a trailing `…`, and a single task's creation date.
  For more than one task, derive the session identity by sorting IDs ascending and joining compact lowercase forms with commas, such as `pwf125,pwf154`.
  Singleton identity remains the canonical task ID.
  Singleton session titles use the personal task-title separator from [`settings.md`](settings.md).
- Dry-run performs no note mutation, app-server request, provider resume, or inline process.
  It uses the production argv builders.
- A selected task claimed by another agent produces a `claimed` warning before confirmation.
  Like blocker warnings, it never changes launch eligibility.
- Every inline launch exports `PWF_SESSION=<session-id>:<agent>:<TASK-ID>[,<TASK-ID>]` through the launch's `environment`.
  The server generates a fresh session ID per dispatch; the agent's `pwf-mcp` child uses it to claim the session's tasks, replacing other holders because the user accepted the warning.
  The MCP child retains the task association by Claude conversation ID so a resumed process can reclaim without takeover after the launch environment is lost.
  [`mcp.md`](mcp.md) owns that behavior and its box-local storage.
- Blocker inspection is informative and never changes launch eligibility.
  Warn for direct active, backlogged, or cancelled blockers, missing references, malformed metadata, and unavailable reads.
  Missing references are not blockers.
  Omit done blockers from session warnings because they are satisfied lineage, and blockers among the session's own tasks because the session works on them.
  Do not traverse transitive blockers or inject computed status into the task body.
- Convert CLI values into bounded `SessionTaskIds` before constructing the generated `SessionRequest`, and validate them again into `PlanSession` on the server; keep the collection typed through planning and dispatch.
  Session protobuf messages carry repeated task IDs directly.
- `--agent AGENT[:ACCOUNT]` selects an agent and optionally one of its configured accounts from [`settings.md`](settings.md); the account's program replaces the agent's plain program in argv, the program lookup, and Codex thread preparation.
  Confirmation and dry-run show the account.
- Omitted agent, account, model, and effort resolve from the user settings described in [`settings.md`](settings.md).
  Resolve them once during planning into one `ResolvedAgent`, which the launch and the confirmation both carry, including an absent model override.
  The effort default depends on the resolved model, so resolve the model first.
  With no configured or explicit model, leave the override absent so the selected agent uses its live configuration; render `agent configuration` rather than a built-in model or `default`.
- `--model` is the only session model override; `--model default` resolves the configured model.
  Persisted task `EffortTier` never selects a provider model; `--effort` remains the provider-facing `SessionEffort`.
- `--with:ID[,ID]` selects user snippets from [`settings.md`](settings.md) in argument order.
  Resolve their text once during planning, append it after any pushed prompt with blank-line separators, and reject unknown IDs or a combined context above the pushed-prompt limit before confirmation.
  Confirmation describes the selected snippets and retains their resolved text through dispatch.
- The built-in snippet `w` (`-w:w` or `--with:w`) starts the agent in the session's Git worktree; user settings cannot define a snippet with that ID.
  Planning asks Git for the checkout containing the project source, then plans `<checkout-parent>/<checkout-name>.<name>` on branch `<name>`, where `<name>` is `SessionTaskIds::branch`, such as `pwf218` or `pwf125-pwf154`.
  The worktree sits at its checkout's depth, so relative paths to the checkout's siblings, such as Cargo path dependencies on `../other-repo`, resolve the same from both.
  A worktree already at the earlier `<checkout-parent>/<checkout-name>.worktrees/<name>` is planned instead when the new path is absent, because Git refuses to check its branch out twice.
  A source nested inside its checkout keeps the same relative directory inside the worktree, and a source outside the checkout Git reports fails planning.
  Its context text names the worktree, branch, and any setup command.
  When the project's landing is on, it also tells the agent to squash its commits into their major outcomes once the task is verified, land them with `task_land` or `pwf task land` ([`task.md`](task.md#landing)), and end its report with land's status line.
  Dry-run and confirmation rendering describe the worktree and setup without creating them.
- Confirmation lists each selected snippet with the text it adds, collapsed to one line and cut to 120 characters plus a trailing `…`, or for `w` the worktree action it takes.

## Worktrees and setup

- After acceptance and before sending its decision, `ConfirmationPrompt::after_acceptance` prepares the planned worktree from the checkout's `HEAD`.
  It can create a branch, check out an existing branch, or reuse this repository's existing worktree with a warning if its branch differs.
  Other existing directories and Git worktrees locked as `initializing` are refused; the latter error names a cleanup command.
  If Git lists a worktree whose directory was deleted by hand, a failed add can remove that entry and retry once.
  Keep cleanup scoped to that entry; `prune` would also drop other temporarily absent worktrees.
  Git runs asynchronously in its own process group with a bounded command deadline and group termination from `process_tree`.
  Failure aborts before sending the decision; a worktree created before failed task revalidation remains for the user.
- Before anything starts, the CLI checks that the launch directory exists on its host, because a project source nested in a worktree may be untracked or absent at the checkout's `HEAD`.
- Setup starts just before the agent replaces the CLI, after Codex preparation and a successful program lookup.
  The CLI reports `ReportSessionSetupStarted`, then starts the hidden `pwf session-setup` supervisor.
  A setup already running for these tasks causes a warning and leaves its log intact.
  The supervisor's exclusive `<state>/pwf/session-setups/<name>.lock` survives server restart and prevents duplicate starts even when in-memory status is lost.
  A supervisor that loses the lock race reports its setup failed.
- The CLI truncates `<state>/pwf/session-setups/<name>.log` before starting a new supervisor.
  The supervisor starts without a shell in its own session and detaches inherited descriptors so caller pipes can close.
  Its initial working directory is `/`; the configured command runs in the project's source directory inside the worktree.
  Failures after the start report are reported as failed; setup-start failures warn and still launch the already-dispatched agent.
- The supervisor uses the frontend environment and bounds command execution with `SESSION_SETUP_DURATION_MAX` and process-group termination.
  Supervision ends when the command's shell exits, so background children may outlive the reported result.
  Finish reports echo the setup ID returned by the start report.
- `SessionSetups` keeps per-task status until server restart and ignores finish reports for superseded setup IDs.
  A setup beyond its execution limit and abandonment grace stops blocking new starts; a late finish for its ID can record the real result.
  `GetSessionSetup` can wait for completion, bounded by the handler's wait limit.

## Context

- `pwf_client::project::project_for_directory` also treats a directory inside a worktree beside its checkout as its matching directory in the checkout: `<checkout>.<branch>/<rest>`, the layout of session branch worktrees, and `<checkout>.worktrees/<name>/<rest>`, the earlier layout, infer what `<checkout>/<rest>` does, so a frontend started in a worktree infers the same project, including for a source nested inside its checkout.
  A component counts as a worktree only when a project root lies in its `<checkout>` sibling; every `.` in it is tried as the split, since branch names can contain dots, longest `<checkout>` first.
  When several path components look like worktrees, the innermost one that maps onto a project root counts.
  The mapping is lexical; a project registered inside the worktree outranks a mapped match at any depth, while one at an ancestor of the worktree competes with it by depth, so it still loses to a mapped nested source.
- Session context is ephemeral and never mutates a task.
  Render the composed context once before all wrapped task blocks; omit its wrapper when it is absent.
- Each `<pwf_task>` block opens with the task's `file:`, `plan:`, and `docs:` lines in `task_get`'s form, then a blank line and the task file's source, so the agent needs no tool call to find them.
- Keep prompt assembly in one private pure function; prefer its existing string fragments over single-use wrapper types.
- Keep prepared provider state request-scoped.
  A named Codex thread is consumed by one dispatch attempt.

## Verification

Use application tests for planning and decision policy, tests under `launch/` and the Git adapters for exact argv and process behavior, rendering tests for presentation, and E2E tests for confirmation, dry-run, help, exit status, and installed-binary behavior.
