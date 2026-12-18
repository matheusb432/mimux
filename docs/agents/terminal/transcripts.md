# Agent transcripts

The server keeps an index of this box's Claude Code and Codex session transcripts, so agents and the user can read session statistics, prompts, and final answers without scanning the JSONL files.
`mimux agents transcripts list|search|show` ([CLI](../../../crates/mimux-cli/src/agents/transcripts.rs)) and the MCP `transcripts` tool ([MCP](../mcp.md)) call `ListAgentTranscripts`, `SearchAgentTranscripts`, and `GetAgentTranscript`, whose request bounds and errors [the agent service contract](../../../crates/mimux-wire/proto/mimux/v1/agent_service.proto) owns.
To query another box's index, use `ssh <box> mimux agents transcripts … --json`.

## Sources

| Concern | Source |
| -- | -- |
| Which homes are read and which account each names | [Transcript files port](../../../crates/mimux-application/src/agents/transcript_files.rs) and [its filesystem adapter](../../../crates/mimux-infra/src/agent_transcripts/files.rs) |
| Which records count as prompts, answers, tool calls, failures, retries, interrupts, compactions, and titles | [Claude Code lines](../../../crates/mimux-wire/src/agents/transcript_line/claude.rs) and [Codex lines](../../../crates/mimux-wire/src/agents/transcript_line/codex.rs) |
| Turns, active and waiting time, token deduplication, and the resumable digest | [Digest](../../../crates/mimux-models/src/agents/transcripts/digest.rs) |
| Filters, time bounds, search queries, project matching, and page and text bounds | [Transcript models](../../../crates/mimux-models/src/agents/transcripts.rs) |
| Catch-up passes, subagent aggregation, list, search, and get | [Catch-up](../../../crates/mimux-application/src/agents/catch_up_agent_transcripts.rs), [list](../../../crates/mimux-application/src/agents/list_agent_transcripts.rs), [search](../../../crates/mimux-application/src/agents/search_agent_transcripts.rs), and [get](../../../crates/mimux-application/src/agents/get_agent_transcript.rs) |
| The cache database, its schema version, and full-text search | [Index store](../../../crates/mimux-infra/src/agent_transcripts/store.rs) |
| The worker, its pass and query-wait bounds, and the backlog | [Server worker](../../../crates/mimux-server/src/agent_transcripts.rs) |

## Behavior

- **Homes.** The configured `[[usage.accounts]]`, each harness's default home, and discovered `~/.claude-*` homes holding `projects/` and `~/.codex-*` homes holding `sessions/`, whose suffix names the account; Codex homes contribute their `archived_sessions/` rollouts too.
  An account is a harness and a name, so a Claude and a Codex account can share a name.
- **Sessions.** A Claude Code session is its main transcript, with the transcripts under its `subagents/` directory summed into it; a Codex session is its rollout, with rollouts naming it as their parent thread summed into it.
  A session belongs to the registered project whose path its first working directory equals or lies under, including the project's `.worktrees` sibling; the longest path wins, resolved when queried.
- **Turns.** A turn starts at a real user prompt and ends at the last record before the next prompt; active time runs from the prompt to that end, waiting time from a turn's end to the next prompt.
  The final answer is the text of the turn's last assistant message, or the last answer Codex names.
  Search reads main sessions' prompts and final answers, not subagents' or tool output; raw transcripts stay the source for those.
  Time bounds select sessions active in the range for the list, and turns prompted in the range for search.
- **Freshness.** Transcripts are append-only, so the index keeps a byte cursor per file and parses only complete lines appended since; a file that shrank or whose inode changed is read again from its start, and files gone from a home that listed completely leave the index.
  The worker builds the index after startup in bounded passes and runs a pass when a query arrives, which waits briefly for it; every answer carries the backlog of files and bytes still unread, which the CLI and tool print as a partial-answer notice.
- **Cache.** The index lives in `agent-transcripts.sqlite` in the server's state directory ([paths](../../../crates/mimux-server/src/paths.rs)), apart from the replicated main database, because it is per box and derived.
  The server drops and rebuilds the index if its schema version differs from the store's expected version. Deleting the file while the server is stopped also triggers a rebuild from transcripts on the next start.
  When the index cannot open, the server starts anyway and answers transcript RPCs as unavailable.

## Verification

[The digest](../../../crates/mimux-models/src/agents/transcripts/digest.rs) and [line parser](../../../crates/mimux-wire/src/agents/transcript_line.rs) tests cover counting rules over synthetic lines; [the infrastructure tests](../../../crates/mimux-infra/tests/agent_transcripts.rs) cover discovery, cursors, rebuilds, search, and paging; [the server tests](../../../crates/mimux-server/tests/agent_transcripts.rs) answer the RPCs from a hermetic server's synthetic transcripts; [the CLI test](../../../crates/mimux/tests/agent_transcripts.rs) drives the installed commands.
Fixtures are synthetic; text from real transcripts stays out of tests.
