# Mimux guides

New to Mimux? [Install it](../README.md#install-on-your-computer), [pair your phone](../README.md#pair-your-phone), then [connect Claude Code or Codex](#connect-claude-code-or-codex). The pages below go into more detail.

Watch the silent demos: [Switch between phone and desktop](demo/videos/mimux.webp) · [Push a commit from your phone](phone-controls.md) · [Orchestrate agents across projects](agent-orchestration.md)

| Topic | Guides |
| --- | --- |
| Install | [From a release](release-installation.md) · [Setup, files and settings](platform-installation.md) · [Tailscale](tailscale-access.md) |
| Phone | [Pair a phone](connections.md) · [Terminal controls and Git push](phone-controls.md) · [Notifications](terminal-notifications.md) |
| Several computers | [Terminals and workspaces across computers](several-computers.md) · [Wake and sleep](waking-computers.md) · [Wake app for Android](android.md) |
| Desktop | [Linux terminal](gui.md) · [Mimux Shell for GNOME](gui/quake.md#mimux-shell) · [Desktop pet](pet.md) |
| Agents | [Architecture and MCP integrations](architecture.md) · [Coordinate two agents with Mimux and pwf](agent-orchestration.md) |
| Tasks with pwf | [Setup](tasks/installation-and-update.md) · [Create and manage tasks](tasks/tasks.md) |
| Git with gtl | [Setup](git/installation-and-update.md) · [Git workflows](git/git-workflows.md) · [Review diffs](git/diffs.md) · [Sync checkouts](git/syncing-checkouts.md) |
| Configuration | [Configuration files and logs](platform-installation.md#files-and-logs) · [Terminal settings and themes](gui/configuration.md) · [Local apps](apps.md) |
| Security | [Report a vulnerability](../SECURITY.md) · [Security model](security-model.md) · [What Mimux sends off your computer](outbound-traffic.md) |
| Troubleshooting | [Setup](platform-installation.md#checking-the-setup) · [Connections](connection-troubleshooting.md) · [pwf](tasks/troubleshooting.md) · [gtl](git/troubleshooting.md) |

## Connect Claude Code or Codex

`mimux agents install` adds hooks to Claude Code and Codex, so Mimux can show what they are doing and [notify you](terminal-notifications.md) when they need you. It also gives them tools for terminals (`mimux mcp`) and tasks (`pwf-mcp`) through the Model Context Protocol (MCP).

Put `mimux` on your `PATH`, and `pwf-mcp` too if you use pwf. Without `pwf-mcp` there, Mimux leaves out the task tools. It also skips an agent if its default configuration directory is missing. If you keep the configuration elsewhere, pass `--claude-home` or `--codex-home` to both commands.

```sh
mimux agents install --dry-run
mimux agents install
```

Run the preview again with `--dry-run`. For each agent you use, it should say the hooks already report to Mimux and the servers are registered. Claude Code's status line has its own configuration.

Restart the agent session. In Codex, review and trust the new hooks. Ask the agent to call Mimux's `status` tool and check that it reports your server as reachable. To check the hooks, run the agent in a tmux or herdr-core session managed by Mimux and look for its activity in the [Agents panel](gui/agents.md).
