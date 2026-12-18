# MCP server

`pwf-mcp` serves pwf to coding agents as a Model Context Protocol server on stdio.
Follow [`architecture.md`](architecture.md) for the frontend boundary and [`verification.md`](verification.md) for gates.

## Owners

- Child process, tool router, and server instructions: `crates/pwf-mcp/src/lib.rs`.
- One module per tool: `crates/pwf-mcp/src/{task_get,task_find,task_add,task_update,task_land,task_claim,project,note_add}.rs`.
- Claim streams and reconnection: `crates/pwf-mcp/src/claims.rs`.
- Codex caller directories and claim lifetimes in a shared process: `crates/pwf-mcp/src/codex.rs`.
- Dispatched-task associations retained across Claude process restarts, and those of the Codex threads pwf launches: `crates/pwf-mcp/src/session_context.rs`.
- Box-local association storage: `crates/pwf-client/src/agent_session.rs`.
- Input vocabulary and task-ID parsing: `crates/pwf-mcp/src/vocabulary.rs`.
- Executable: `crates/pwf-app/src/bin/pwf-mcp.rs`, built only with the opt-in `mcp` feature.
- Process contracts: `crates/pwf-tests/tests/stdio.rs`, run by `just tasks test-process`.

## Contracts

- Token cost is the primary constraint.
  Every agent session loads the tool list and instructions, so keep the tool count fixed, descriptions one sentence, and parameter docs short.
  Parameter docs still state the input rules an agent cannot guess, such as the characters tags and group names accept and that `project` takes an ID or name.
  The stdio contract bounds the serialized tool list; raise it only for a deliberate new capability.
- Every tool carries `_meta` `anthropic/alwaysLoad`, so Claude Code loads its schema when the session starts instead of deferring it behind a tool search.
- Instructions stay at most four lines with the key sentence first, because Codex shows only the first line before tool search.
- Results are plain text: a `key: value` header followed by raw Markdown, never JSON.
  Omit absent fields.
  Errors return tool results flagged `isError` with an actionable message.
- Agents edit task bodies, notes, plans, and task documents directly at reported paths.
  `task_get` always reports `plan:` and `docs:` paths, marking missing ones `(not created)`.
  Do not add body-editing or file-writing tools.
- `task_get` uses one `GetTaskInspection` call for semantic metadata or a repair diagnostic, file and attachment paths, group, fold choice, and the live claim.
  It requests the authored body by default; `body=false` omits it from transport, and inspection never transfers complete raw source.
  Invalid semantic metadata retains the raw title, optional body, and all path, grouping, claim, and setup lines so the agent can repair the file directly.
- The child reaches pwf only through `pwf-client`; it connects on the first call and retries a failed connection on the next one.
  Stdout carries only protocol messages.
- A `project` value is an ID or name that `GetProject` resolves as [`architecture.md`](architecture.md#process-roots) describes; an omitted project resolves to the registered project containing the working directory through `pwf_client::project::project_for_directory`.
  Task IDs accept canonical, compact, and wikilink forms.
- `task_find` lists active tasks with the configured order and effective priority, or searches all statuses through `SearchTasks`, the same server operation and optional semantic ranking as `pwf task query`.
  Lists fold as [`group.md`](group.md) describes, and `limit` counts rows: a collapsed group reads `▸ release_prep (3) next FOO-0012 [active, medium] title`, and a blocker with folded dependents ends with `" (+2 blocked)"`.
  `group` requires a project and selects the group's subtree by bare name or path; lists expand its contents with two spaces per level, while searches remain flat and filter before ranking and the limit.
  `flat` lists one line per task.
  Blocked tasks end with `" (blocked)"`.
  Flat lists and searches append `" (group: path)"`; searches never mark blocked tasks.
- `task_add` and `task_update` accept `group`, a name or path whose missing groups are created and reported as `created group path` lines, and `followup`, which stores the fold choice.
  An empty `group` on `task_update` removes membership.
  `task_get` reports `group:` and `fold:`, and `project` with an ID lists `group path (N open)` lines in tree order.
- `task_add` reports `<ID> created: <path>`; when the task was saved but reading its path back fails, it reports `<ID> created` and a `warning:` line telling the agent not to add it again, rather than an error that invites a retry.
- `task_update` applies metadata edits before a status change; when it also closes the task, it first reads the task's status, so a close that would be refused writes nothing and names the call that works.
  Without a status, `report` and `commits` amend a closed task through `UpdateTask`.
  Reopening a closed task accepts the activation confirmation because the agent requested it.
  Mutations send a fresh request ID.
- `task_land` takes `ids` and `report` and lands from the caller's working directory through `pwf-land` as [`task.md`](task.md#landing) describes; it returns the status line, or a refusal or failure as an error that says whether `main` moved.
  The landing command's output goes to the child's stderr.
  `project` with an ID reports the project's `landing:`.
- Each claim keeps one `ClaimTask` stream open until its holder releases it or exits.
  Cancelling `task_claim` before its keeper is registered abandons the pending lookup or acquisition and closes any unregistered claim stream.
  Registration under the holder's claim-map lock completes acquisition; later request cancellation does not release that held claim.
  Server shutdown, unexpected stream closure, and transient connection failures restore the holder's claims without takeover.
  Recovery keeps the original claimant and base commit, retries from two seconds up to a 30-second interval, and bounds each request and first response to 20 seconds.
  Retries stop on explicit release, process exit, task closure, another holder, or a permanent rejection, including a release-version mismatch.
- A fresh `PWF_SESSION` claims the dispatched tasks at startup with takeover and uses the session's agent identity.
  When Claude supplies `CLAUDE_CODE_SESSION_ID`, the child atomically saves that dispatch and its original base commit in `<state>/pwf/agent-sessions/claude/<conversation-id>.json` on the agent's host.
  A restarted child with the same Claude conversation ID restores that association without takeover, even if `PWF_SESSION` is absent or its working directory changed.
  Restoration requires the original ID: [Claude's environment contract](https://code.claude.com/docs/en/env-vars) guarantees it for `--resume <id>`, while `--continue` and bare `--resume` may expose the startup ID instead.
  A different explicit dispatch replaces the saved association; a conversation with no saved association needs `PWF_SESSION` or an explicit `task_claim`.
  Saved contexts contain no task bodies, are capped at 1 KiB, and are read once at child startup by conversation ID; they add no work to task listing.
  The saved association alone never marks a task running: the resumed child must acquire and hold a live claim stream.
- Codex's shared app-server daemon can run one MCP child for several threads. The child looks up the calling thread's dispatch by `_meta.threadId`, then by `sessionId` for a subagent's main thread, in `<state>/pwf/agent-sessions/codex/<thread-id>.json`.
  A process started with that dispatch uses its startup claims. On resume through the daemon, the first call restores the dispatched tasks without takeover and reads the starting commit before running the tool.
  The caller's directory for Git and project inference comes from the single absolute workspace in `_meta["x-codex-turn-metadata"].workspaces`. The saved launch directory takes precedence inside that workspace or when the workspace is missing.
  Without either directory a resumed dispatch skips automatic commit recording and refuses landing.
  A shared child keeps claims separate by thread. On Linux, a free [Codex writer lock](../../../crates/mimux-codex-locks/src/lib.rs) releases that thread's claims and lets its next call restore the dispatch. A missing or unreadable lock gives no signal to release.
  A call without a matching dispatch falls back to the child's own `PWF_SESSION`.
  Without session context, the claimant comes from the MCP client name: `claude-code` becomes `claude`, `codex-mcp-client` becomes `codex`.
  Every `claude` claim, dispatched or taken with `task_claim`, names its conversation from `CLAUDE_CODE_SESSION_ID`; other agents may inherit a parent Claude's environment, so their claims never carry it.
- `task_get` reports `setup:` for a session worktree's setup command as running, ok, failed, or abandoned with its log path on the session's host; `wait_setup` waits up to 15 seconds for it to finish.
- A claim records the working directory's `HEAD` before it is requested.
  `task_update` with `status=done` and no `commits` records `base..HEAD` when they differ.

## Registration

See [deployment](../../../AGENTS.md#deployment) before installing.
mimux's `just update` installs matching `pwf`, `pwf-mcp`, and mimux-server executables from this checkout.
`mimux agents install` registers `pwf-mcp` for Claude Code and Codex as [MCP registration](../mcp.md#registration) describes.

Codex forwards only allowlisted environment variables to MCP servers, so its entry forwards those [the registered entries](../../../crates/mimux-cli/src/agents/install/registered.rs) list: the caller's `PWF_SESSION`, `CODEX_HOME` for that profile's writer locks, and the variables that let `pwf-mcp` reach the same server as the CLI.
It forwards them from the process that starts the child, which for a plain `codex` or `codex resume` is its shared app-server daemon, so [the Codex thread association](#contracts) carries the dispatch there.
On Linux, dropping `XDG_RUNTIME_DIR` makes the child use the temporary-directory fallback instead of the running server's socket, so MCP calls fail even when `pwf doctor` succeeds in the shell.
`MIMUX_PORT` preserves the server instance the session selected, `MIMUX_RUNTIME_DIR` preserves explicit endpoint overrides, `MIMUX_CONFIG` preserves an explicit location of Mimux's configuration, and `XDG_CONFIG_HOME` preserves the locations of `pwf/client.toml`, including forwarded sockets, and of Mimux's configuration otherwise, whose `server.port` selects the instance when no variable does.
Restart the Codex session after changing the registration and verify a read through the `project` or `task_get` MCP tool; a CLI check does not exercise the MCP child's environment.

Claude Code passes its own environment to MCP servers and needs no extra configuration.
