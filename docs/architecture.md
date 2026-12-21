# How Mimux connects terminals, agents and tasks

In the [rollout review](agent-orchestration.md#try-a-two-agent-release-review), one agent asks another to check a release. You can open the reviewer's terminal on your phone, see when it needs help and read the final decision in the task after both agents exit. Three parts of Mimux make that possible.

- **Terminal sessions** keep the work running on your computer while you switch devices.
- **Agent hooks** report activity so Mimux can show which session needs attention.
- **pwf** keeps the assignment and the final report with the project.

## One host, two ways to reach it

The Rust service `mimux-server` runs under your account. The browser streams terminal output over WebTransport. Claude Code and Codex use the Model Context Protocol (MCP) to call tools through two local programs. Each speaks MCP over standard input and output and uses gRPC to call the corresponding service on the host.

```mermaid
flowchart TD
    A[Claude Code or Codex] -->|MCP| M[mimux mcp]
    A -->|MCP| P[pwf-mcp]
    A -.->|Hooks| H[mimux agents report]
    subgraph Server [mimux-server]
        T[Terminals and agent activity]
        W[Project tasks]
    end
    M -->|gRPC| T
    P -->|gRPC| W
    H -.->|Activity| T
    B[Phone browser] <-->|WebTransport| T
    T <--> S[tmux or herdr-core]
    W <--> F[Task files]
```

The diagram follows a local project with persistent sessions. See [terminal clients](agents/terminal-client-architecture.md) for the native desktop path and [the security model](security-model.md) for access from other devices.

## Follow a second opinion

1. **Claim the review.** The lead reads the assignment with `task_get` and calls `task_claim` through [pwf-mcp](agents/tasks/mcp.md). Other agents can see who is responsible. A claim leaves filesystem permissions unchanged.
2. **Start a reviewer.** Through [mimux mcp](agents/mcp.md), the lead calls `agent_dispatch` with the project, model and prompt. Mimux starts the requested agent in a new project terminal and returns the session and pane identifiers. The reviewer starts in the selected project’s checkout. For a [cross-project handoff](agent-orchestration.md), supply the other project’s ID. Include the task ID so it can read the original criteria.
3. **Observe the work.** Hooks report events as the reviewer works. Mimux matches the conversation to a terminal pane, the part of the session running the agent. The lead can locate it with `agent_find`, and you can follow it in the [Agents panel](gui/agents.md).
4. **Verify and record.** An idle agent may still be waiting at its initial prompt. The lead reads the actual reply with `session_read`, checks it against the source data and saves the decision with `task_update`. The report outlives the terminal session.

## Why the pane matters

Several Codex conversations can share one background process and one working directory. Using that process's environment to locate an agent could send you to the wrong terminal. Mimux matches the conversation to the interactive client and skips an ambiguous report. The [agent registry](agents/terminal/agents.md) tracks these associations in memory.

If a dispatch times out, inspect the returned session before retrying. The reviewer may already be running or waiting for permission. Open the terminal to see what happened and respond there.

[Connect your agents](README.md#connect-claude-code-or-codex) · [Try the review](agent-orchestration.md#try-a-two-agent-release-review) · [Explore the Rust workspace](agents/architecture.md)
