# Terminal feature

The browser opens a terminal stream on the shared WebTransport connection.
The server calls the application open operation to resolve a logical session under the selected tmux, herdr-core, or shell lifecycle.
Infrastructure supplies terminal I/O; the server owns its bridge and the browser owns mounted runtimes.
Each page below covers one area; open the one a task touches.

| Area | Page |
| -- | -- |
| Which source owns each terminal concern, from session resolution to pwf tasks and panes | [Source owners](terminal/sources.md) |
| Saved tabs, their order and hosts, deletion, and navigation between tabs and sessions | [Tab intent and navigation](terminal/tabs.md) |
| Listing, capturing, typing into, and running commands in tmux panes and herdr-core terminals | [Reading and typing into panes](terminal/panes.md) |
| Stream limits, backpressure, resume, reconnects, renderer sizing, and repaint | [Streams and rendering](terminal/streams.md) |
| Bells, notifications, titles, foreground tracking, push delivery, and quick-read | [Activity and quick-read](terminal/activity.md) |
| Claude Code and Codex hooks, agent state, answers, threads, and other hosts' agents | [Agent status](terminal/agents.md) |
| The index of past Claude Code and Codex sessions: homes, turns, statistics, search, and freshness | [Agent transcripts](terminal/transcripts.md) |
| Touch selection, the software keyboard, shared terminal actions, pwf and gtl tabs, layouts, keybars, and floating controls in the browser | [Browser controls](terminal/browser-controls.md) |
| Terminal tests and where each behavior is checked | [Terminal verification](terminal/verification.md) |
