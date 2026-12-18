# Mimux guides

Start with [installation and setup](platform-installation.md), then [set up private access with Tailscale](tailscale-access.md) and [pair your phone](connections.md).

| Topic | Guides |
| --- | --- |
| Phone | [Android wake relay](android.md) · [Terminal notifications](terminal-notifications.md) |
| Desktop | [Linux terminal](gui.md) · [Mimux Shell for GNOME](gui/quake.md#mimux-shell) · [Desktop pet](pet.md) |
| Tasks with pwf | [Setup](tasks/installation-and-update.md) · [Create and manage tasks](tasks/tasks.md) |
| Git with gtl | [Setup](git/installation-and-update.md) · [Git workflows](git/git-workflows.md) · [Review diffs](git/diffs.md) |
| Configuration | [Server configuration and log paths](platform-installation.md#platform-ownership) · [Terminal settings and themes](gui/configuration.md) · [Local apps](apps.md) |
| Security | [Report a vulnerability](../SECURITY.md) · [Addresses and trust](connections.md#addresses-and-trust) · [What Mimux sends off your computer](outbound-traffic.md) |
| Troubleshooting | [Mimux](platform-installation.md#checking-the-setup) · [pwf](tasks/troubleshooting.md) · [gtl](git/troubleshooting.md) |

## Connect Claude Code or Codex

`mimux agents install` adds hooks that report agent activity to Mimux and registers two Model Context Protocol (MCP) servers. These give the agent tools to work with terminal sessions (`mimux mcp`) and tasks (`pwf-mcp`).

Make sure `mimux` and `pwf-mcp` are on your `PATH`. Preview the changes, then apply them. Mimux skips missing default configuration directories. Use `--claude-home` or `--codex-home` for a custom location.

```sh
mimux agents install --dry-run
mimux agents install
```

Run the preview again. For each agent you use, it should say the hooks already report to Mimux and both servers are registered. Claude Code's status line is configured separately.

Restart the agent session. In Codex, review and trust the new hooks. Ask the agent to call Mimux's `status` tool and check that it reports your server as reachable. To check the hooks, run the agent in a tmux or herdr-core session managed by Mimux and look for its activity in the [Agents panel](gui/agents.md).
