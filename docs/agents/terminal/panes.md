# Reading and typing into panes

`ListTerminalPanes`, `CaptureTerminalSession`, `SendTerminalInput`, and `RunTerminalCommand` in [the session RPCs](../../../crates/mimux-wire/proto/mimux/v1/terminal_session_service.proto) let agents and scripts work in sessions through `mimux terminal panes|capture|send|run`.
They need the tmux or herdr-core lifecycle and fail as a precondition under direct shells; [the server's local panes](../../../crates/mimux-server/src/mux/local_panes.rs) pick the adapter.
Listings give each pane's window, foreground command, directory, process, and program title, and each session's attached clients, and name the socket of the server that runs them, which the MCP server compares with its caller's.
[The pane model](../../../crates/mimux-models/src/terminal/pane.rs) decides that a pane runs a shell when its foreground process is a [known shell](../../../crates/mimux-models/src/terminal_activity.rs) or the program its session starts in new panes, and no other process group leads its terminal; [the tmux listing](../../../crates/mimux-infra/src/tmux/panes.rs) reads that group from `/proc` on Linux, and elsewhere the name alone decides.
Captures read plain text without escape sequences, with wrapped rows joined, from the visible screen or from the last lines of history and screen.
[The capture operation](../../../crates/mimux-application/src/terminal/capture_terminal_session.rs) trims line ends and trailing blank lines and keeps the last lines within its byte bound, reporting what it dropped.
Input types literal text, then named keys by their tmux names, then Enter, each part on its own, so a program that reads a burst of input as one paste still reads the keys as keys; it types whatever the pane runs.
[Input values](../../../crates/mimux-models/src/terminal/pane_input.rs) own the key names and bound the text, keys, and command lines, and [the pane model](../../../crates/mimux-models/src/terminal/pane.rs) bounds capture lines.
`RunTerminalCommand` types one command line and Enter into a shell: a new session of an active project under its first free session name, in the project's directory or an existing one the caller names; a new session outside every project, named as `StartScratchTerminalSession` names them, in the home directory or the named one; or the pane a running session shows, which it refuses unless that pane runs a shell or the caller allows a busy session.
A busy session's refusal carries its own reason and names the session, so a client tells it from the other refusals.
It types into a new session once its screen shows a line, so startup files finish first, or after the bounded wait [the operation](../../../crates/mimux-application/src/terminal/run_terminal_command.rs) sets.
A request may require [a POSIX-family shell](../../../crates/mimux-models/src/terminal_activity.rs), the one the pane waits at or else its session's default shell, for a command line quoted for `sh`; the operation refuses others and ends a new session it refused.
A new session it started but could not type into fails with that session's name, so callers read it rather than retry.
New sessions get no saved tab.
Project and scratch creation share free-name selection, in the [project session index](../../../crates/mimux-models/src/project/session_index.rs) and [scratch names](../../../crates/mimux-models/src/terminal/scratch_session.rs), and [the creation retries](../../../crates/mimux-application/src/terminal.rs) with scratch starts and [thread resumes](agents.md#agent-status).
Requests that name a configured host run on its own Mimux through [the relay](../files.md#browsing-and-uploads); a host whose Mimux predates them answers with a failed precondition.
mimux-gui's [Ask window](../../gui/ask.md#ask-window) starts each Claude Code conversation through `RunTerminalCommand` in a scratch session on this machine named after `ask`, or `ask-<project session>` for a project's, so its agent reports and shows like any other; [the Ask task](../../../crates/mimux-gui/src/ask.rs) keeps which session holds each conversation, since scratch sessions belong to no project.

## herdr-core terminals

On herdr-core a session's one pane is its terminal, and its pane id is the number the terminal's address writes, such as 7 for `t7`; the CLI and MCP tools also accept the address.
[The herdr-core adapter](../../../crates/mimux-infra/src/herdr_core/panes.rs) lists terminals through the API's full records, since `hc ls` leaves out their processes: the foreground group comes from herdr-core's foreground leader, the session's shell from the program the terminal started, and herdr-core counts no attached clients.
Captures run `hc read`, which scrolls a full-screen program to read its history, and keys run `hc keys`, which encodes each for the program's keyboard modes and waits until a person has stopped typing into the terminal for a few seconds.
No `hc` command types text without Enter, so [a short `hc connect` session](../../../crates/mimux-infra/src/herdr_core/connection.rs) attaches as a viewer that sets no size and writes the text as automatic input, which herdr-core does not count as a person's typing.
