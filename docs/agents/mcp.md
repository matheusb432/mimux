# MCP server

`mimux mcp` exposes Mimux to coding agents over the Model Context Protocol on standard input and output.
[The MCP crate](../../crates/mimux-mcp/src/lib.rs) is a frontend over [the client library](../../crates/mimux-client/src/lib.rs); [the architecture gate](../../xtask/src/verbs/check_structure.rs) owns its dependency edges.
[CLI work](cli.md) owns the installed command that runs it.

## Owners

| Concern | Source |
| -- | -- |
| Child process, tool router, instructions, and error phrasing | [Server root](../../crates/mimux-mcp/src/lib.rs) |
| One module per tool, with its parameters, `execute`, and pure render functions | [status](../../crates/mimux-mcp/src/status.rs), [project](../../crates/mimux-mcp/src/project.rs), [session_find](../../crates/mimux-mcp/src/session_find.rs), [session_read](../../crates/mimux-mcp/src/session_read.rs), [session_send](../../crates/mimux-mcp/src/session_send.rs), [session_run](../../crates/mimux-mcp/src/session_run.rs), [agent_find](../../crates/mimux-mcp/src/agent_find.rs), [agent_dispatch](../../crates/mimux-mcp/src/agent_dispatch.rs), [agent_answer](../../crates/mimux-mcp/src/agent_answer.rs), [transcripts](../../crates/mimux-mcp/src/transcripts.rs), [usage](../../crates/mimux-mcp/src/usage.rs), [monitor](../../crates/mimux-mcp/src/monitor.rs), and [gui](../../crates/mimux-mcp/src/gui.rs) |
| Trimming every tool's schema before `tools/list` serves it | [Schema](../../crates/mimux-mcp/src/schema.rs) |
| Lazy connection, port precedence, and feed reads with their bounds | [Connection](../../crates/mimux-mcp/src/connection.rs) |
| The caller's Codex thread from a request's `_meta`, its inherited pane from `TMUX` and `TMUX_PANE`, and its session | [Caller](../../crates/mimux-mcp/src/caller.rs) |
| Pane listings and the session, host, and pane that reads and input name | [Panes](../../crates/mimux-mcp/src/panes.rs) and [pane target](../../crates/mimux-mcp/src/pane_target.rs) |
| New-session targets and saved tabs that session_run and agent_dispatch share | [session_run](../../crates/mimux-mcp/src/session_run.rs) |
| Dispatch command lines and account homes | [agent_dispatch](../../crates/mimux-mcp/src/agent_dispatch.rs) |
| Agent choices dispatches share with mimux-gui, and their shell quoting | [Task session](../../crates/mimux-models/src/task_session.rs) and [shell words](../../crates/mimux-models/src/terminal/shell_word.rs) |
| Words several results share: harnesses, agent states, times, panes, and host listings | [Vocabulary](../../crates/mimux-mcp/src/vocabulary.rs) |
| The `mimux mcp` subcommand and its global `--port` | [Clap definitions](../../crates/mimux-cli/src/cli.rs) and [application shell](../../crates/mimux-cli/src/app.rs) |
| RPC error kinds the CLI and this server phrase for their audiences | `RpcErrorKind` in [the client library](../../crates/mimux-client/src/lib.rs) |
| Settings bus client shared with the CLI's picker | [Desktop bus client](../../crates/mimux-client/src/desktop_bus.rs) |
| The installed server's log path | `server_log_path` in [local server discovery](../../crates/mimux-client/src/local_server.rs) and [the log file model](../../crates/mimux-models/src/server_log.rs) |
| Process contracts | [Stdio tests](../../crates/mimux/tests/mcp.rs) and [their harness](../../crates/mimux/tests/support.rs) |

## Contracts

- Token cost is the primary constraint.
  Every agent session loads the instructions, and harnesses without tool search load every schema, so keep the tool count small, descriptions to one sentence, and field docs short with their defaults stated in the doc.
  [The stdio contract](../../crates/mimux/tests/mcp.rs) gates the exact tool names, the instruction lines, and the serialized `tools/list` bytes; raise its cap only for a deliberate new capability.
  [The schema trim](../../crates/mimux-mcp/src/schema.rs) drops `$schema`, the `null` that optional fields' types allow, schemars' Rust integer formats with the bounds unsigned widths imply, and the closed-object marker that refusing unknown fields adds, so optional fields are omitted rather than sent as null and field docs state the ranges, which each tool's tests compare with the bounds it applies.
- `session_read`, `session_send`, `session_run`, `agent_dispatch`, `agent_answer`, and `gui` refuse fields they do not take.
- Instructions stay at most four lines with the key sentence first, because Codex shows only the first line before tool search.
- Results use plain text. They start with `key: value` headers, followed by one line per list item. Each item uses space-separated `key=value` tokens and bare flags. Free text and values containing whitespace are quoted.
  Absent fields are omitted; a waiting agent's prompt follows its line, indented.
- Domain failures return tool results flagged `isError` whose text ends with a recovery hint; server failures are phrased by their `RpcErrorKind`.
  Read tools carry `read_only_hint`.
- The crate stays a frontend: it reaches mimux-server through RPCs and feeds of the client library and depends on no server, infrastructure, or application crate.
  A new capability lands as a server RPC with a matching CLI command before a tool exposes it.
- The connection is lazy: the first call that needs the server resolves the port with the CLI's precedence and connects to that instance's [local socket](backend.md#local-socket); a failure leaves the next call to try again.
  The handshake and `tools/list` need neither the server nor a readable configuration.
  Stdout carries only protocol messages.
- Each call that reads feeds opens one stream connection, reads first messages within the bounds [the connection module](../../crates/mimux-mcp/src/connection.rs) sets, or later ones until `agent_dispatch`'s wait ends, and closes it before returning.
  The all-hosts agents feed waits a bounded time for hosts still pending, because the server observes another host's agents only while a client follows them.
- `status` succeeds while the server is down and reports what it can: reachability, the version of the CLI that ships with the server, port, multiplexer, configured hosts, the installed server's log path, whether mimux-gui owns its bus name, and the caller.
  The server counts as reachable if it answers the settings request. An existing connection can outlive a stopped server.
- [The caller](../../crates/mimux-mcp/src/caller.rs) of a Codex request is the Codex agent this machine's server tracks for the thread the request's `_meta` names in `threadId`, else in `sessionId`, which names a subagent's main thread; that agent gives its pane and session.
  Interactive Codex runs MCP servers from its shared app-server daemon, whose environment is the terminal's that started it, and one server process serves several of its threads, so the process's environment does not place a Codex caller.
  Any other caller, and a Codex thread the server tracks no agent for, such as a `codex exec` run, takes its pane from `TMUX` and `TMUX_PANE` or from `HC_TERMINAL_SOCKET` and `HC_TERMINAL_ID`, and its session from that pane on the server the pane listing names by socket, through the agent this machine's server tracks in that pane, else this machine's session whose panes include it; a caller with no pane on that server has none.
  An untracked thread served by the daemon shows the daemon's pane.
  `session_find` and `status` mark that session and `agent_find` that agent with `caller`.
- `session_find` lists the active profile's catalog in its order, then saved tabs it leaves out, then sessions outside every project here and on each host.
  Hosts that are not online appear as header lines, and their sessions are the last ones listed, marked `stale` rather than `live` when the host's last listing held them.
  Each row shows its shown pane's foreground `command` and `directory`, `panes=N` when it has more than one, and `attached=N` when clients attach; the direct-shell lifecycle lists no panes, other failures to list this box's panes show as a `panes: unknown` header, and an online host's panes appear when its Mimux lists them within the bound [session_find](../../crates/mimux-mcp/src/session_find.rs) sets.
- `session_read`, `session_send`, and `session_run` front `CaptureTerminalSession`, `SendTerminalInput`, and `RunTerminalCommand`, whose contracts [Terminal](terminal/panes.md#reading-and-typing-into-panes) owns.
  A read answers with `session`, `pane`, and `truncated` when the server dropped earlier lines, then a blank line and the text.
  Input goes to the program running in the pane. Use the `Enter` key to submit a line.
  A run targets one of `project`, `scratch`, or an idle `session`, and answers with `session`, `pane`, and `created`.
  A run that started a session but could not type into it names that session and points to `session_read` rather than a retry, and a run whose answer never arrived says the command may have run.
- A run or dispatch that starts a project's session saves it as a tab of the active profile by default, so the running mimux-gui shows it without a new window; `tab: false` skips it, and a `tab:` header reports `saved` or why not.
  Scratch sessions belong to no project, so they get no saved tab.
- `agent_dispatch` types one command line into a new session of a project, a new scratch session, or an idle session, through `RunTerminalCommand`:
  - `claude` or `codex` with `--model` and the prompt.
    An account resolves by name and harness among the accounts this machine's usage feed lists, its `usage.accounts` first, and `env CLAUDE_CONFIG_DIR=HOME` or `env CODEX_HOME=HOME` runs the command, except for Claude's default home, which Claude Code reads only while that variable is unset, so `env -u CLAUDE_CONFIG_DIR` runs it; an account on a configured host is refused, since mimux knows only this machine's accounts.
  - With `resume`, `ResumeAgentThread` picks the session instead; a conversation it does not find points to `agent: codex`, since the harness defaults to Claude Code.
  - Every word is quoted for a POSIX shell, bare when plain and single-quoted otherwise, so the run requires a shell of the POSIX family, and a model starting with `-` is refused.
  - Without `project` or `session`, a new scratch session named after the harness.
  - It takes no pwf tasks: `pwf session`, which claims tasks and starts their agent, is the user's to run, as the mimux-gui task picker does.
- `agent_dispatch` opens the agents feed before it types, then waits for a new agent in the pane, or the resumed conversation in its session, and lists it as `agent_find` does.
  Its `wait` counts from the start of the call, and saving the tab and reading the screen after it have their own short bounds, so a call at the largest `wait` normally ends well under the 60-second default of Codex's `tool_timeout_sec`, which bounds every call Codex makes; [agent_dispatch](../../crates/mimux-mcp/src/agent_dispatch.rs) owns the bounds.
  The call succeeds once it types the command. If the wait expires or the feed fails or closes before an agent appears, the response includes the session, pane, an `agent:` header with the outcome, and the last lines from the pane, where a confirmation prompt or error may be visible.
- `agent_answer` finds the agent on any host from the agents feed and refuses Codex agents, moved revisions, and prompts with an answer already typed before it calls `AnswerAgent`; question answers are structured rather than the CLI's text form.
  A question dialog left open after its keys points to `session_read` and `session_send`, and `agent_find` marks that prompt "answer typed, dialog still open".
  Its description limits it to agents the caller dispatched or the user named.
- `monitor` fronts the resource monitors, whose contract [Backend](backend.md#resource-monitors) owns, through one `action`: start, list, report, stop, or snapshot.
  Each field applies to the actions its doc names, and a call that gives another action's field is refused.
  A start answers with the recording's line and the `mimux --port PORT monitor wait ID` command; agents wait on a long recording by running it as a background process, then call `report`.
  `clients` reads the [client events](backend.md#diagnostics) of [the window it names](../../crates/mimux-mcp/src/monitor.rs) and answers with each device's tally and latest events as [the event text](../../crates/mimux-models/src/connections/client_event/text.rs) renders them; `mimux monitor clients` reads other stretches.
  Report and snapshot answer with the text the server renders, and an unknown monitor or a refused stop points to `action=list`.
- `transcripts` fronts the transcript RPCs, whose contract [Agent transcripts](terminal/transcripts.md) owns: `query` searches, `id` shows one session, and neither lists.
  Each mode rejects fields from the other modes. An unknown session returns a hint to list sessions. The response includes an `index:` header when the backlog is nonempty.
- `gui` acts only on a running mimux-gui through the settings bus and does not start one; its description and the instructions limit it to user requests.
  A request the window leaves unanswered past its own reply timeout fails as timed out.
- Project, profile, settings, terminal-action, and session-deletion admin stays on the CLI, which the instructions name as `mimux <command> --json`.

## Registration

`mimux agents install` registers the installed `mimux mcp` and `pwf-mcp` for Claude Code and Codex beside [the agent hooks](terminal/agents.md#agent-status), and `mimux agents uninstall` removes them; both print their changes, and `--dry-run` prints them without writing.
`install` leaves out `pwf-mcp` while no directory on `PATH` holds it, and says so.
For Claude Code it writes the user-scope entry `claude mcp add --scope user` writes, in the `.claude.json` Claude Code reads with that home: the home directory's for the default `~/.claude`, and the home's own for any other home or one `CLAUDE_CONFIG_DIR` names; for Codex it writes an `mcp_servers` table in the home's `config.toml`.
An entry that already runs `mimux mcp` or `pwf-mcp`, under any name, counts as registered, so an entry the user's own configuration wrote stays as written, and `uninstall` removes such entries too; [the registered entries](../../crates/mimux-cli/src/agents/install/registered.rs) own the commands and how they are recognized.

Claude Code passes its own environment to MCP servers.
Codex forwards only allowlisted environment variables, so each Codex entry forwards those its registration lists: for mimux, what selects the CLI's server, its files, the session bus, and the caller's pane and pwf session.
Codex reads those variables from the process that starts the MCP server: a Codex launched with `-c`, `--enable`, `--disable`, `--search`, or `--no-daemon`, as pwf's launch is, and `codex exec` start their own, while a plain `codex` or `codex resume` hands them to its shared app-server daemon, which starts them with its own environment, so the caller's pane comes from the request's thread as [the contracts](#contracts) describe.

Restart the agent session after changing a registration and verify it through a real `status` call; a CLI check does not exercise the MCP child's environment.

## Verification

`just test` runs each tool's render tests and [the stdio contracts](../../crates/mimux/tests/mcp.rs), which drive the built `mimux mcp` and `mimux-server` with environments built from scratch, so neither reaches the user's server, tmux, or session bus.
Session and dispatch round trips run a private tmux on the fixture's `TMUX_TMPDIR` without its configuration, with stand-in `systemd-run`, `pwf`, and `claude` first on `PATH`; the stand-in `pwf` reports a session start through `mimux agents report` from its pane, and the round trips skip when tmux is not installed.
The monitor round trip needs no tmux: a stand-in on the tmux lifecycle names the test process as the tmux server and a `sleep` as a session's only pane.
Focus on them with `just test -p mimux-mcp` and `just test -p mimux --test integration mcp::`.
When a deliberate schema change fails the byte gate, set the cap a little above the size the assertion reports.
Use an isolated server and a private display for window checks under the [native platform rules](verification.md#native-platforms). Checking a registration with `status` requires no changes to the running server or window.
