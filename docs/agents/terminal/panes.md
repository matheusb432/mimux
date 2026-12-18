# Reading and typing into panes

`ListTerminalPanes`, `CaptureTerminalSession`, `SendTerminalInput`, and `RunTerminalCommand` in [the session RPCs](../../../crates/mimux-wire/proto/mimux/v1/terminal_session_service.proto) let agents and scripts work in sessions through `mimux terminal panes|capture|send|run`.
These RPCs require tmux or herdr-core. Direct shells return a failed precondition. [The server selects the adapter](../../../crates/mimux-server/src/mux/local_panes.rs).
Listings give each pane's window, foreground command, directory, process, and program title, and each session's attached clients, and name the socket of the server that runs them, which the MCP server compares with its caller's.
[The pane model](../../../crates/mimux-models/src/terminal/pane.rs) decides that a pane runs a shell when its foreground process is a [known shell](../../../crates/mimux-models/src/terminal_activity.rs) or the program its session starts in new panes, and no other process group leads its terminal; [the tmux listing](../../../crates/mimux-infra/src/tmux/panes.rs) reads that group from `/proc` on Linux, and elsewhere the name alone decides.
Captures read plain text without escape sequences, with wrapped rows joined, from the visible screen or from the last lines of history and screen.
[The capture operation](../../../crates/mimux-application/src/terminal/capture_terminal_session.rs) trims line ends and trailing blank lines and keeps the last lines within its byte bound, reporting what it dropped.
Input types literal text, then named keys by their tmux names, then Enter, each part on its own, so a program that reads a burst of input as one paste still reads the keys as keys; it types whatever the pane runs.
[Input values](../../../crates/mimux-models/src/terminal/pane_input.rs) own the key names and bound the text, keys, and command lines, and [the pane model](../../../crates/mimux-models/src/terminal/pane.rs) bounds capture lines.
`RunTerminalCommand` types one command line followed by Enter. It accepts three targets.

- For an active project, it can create a session under the first free name, in the project directory or an existing directory the caller specifies. It can also use a named session of that project if [its only pane is waiting at a shell](../../../crates/mimux-models/src/terminal/pane.rs).
- For a new scratch session, it uses the naming rules of `StartScratchTerminalSession` and starts in the home directory or the directory the caller specifies.
- For a running session, it types into the displayed pane if that pane runs a shell or the caller allows a busy session.

The busy-session error includes a distinct reason and the session name.
For a new session, it waits for the first screen line to give shell startup files time to finish. [The operation](../../../crates/mimux-application/src/terminal/run_terminal_command.rs) bounds that wait.
A request may require [a POSIX-family shell](../../../crates/mimux-models/src/terminal_activity.rs), the one the pane waits at or else its session's default shell, for a command line quoted for `sh`; the operation refuses others and ends a new session it refused.
A new session it started but could not type into fails with that session's name, so callers read it rather than retry.
New sessions get no saved tab.
Project and scratch creation share free-name selection, in the [project session index](../../../crates/mimux-models/src/project/session_index.rs) and [scratch names](../../../crates/mimux-models/src/terminal/scratch_session.rs), and [the creation retries](../../../crates/mimux-application/src/terminal.rs) with scratch starts and [thread resumes](agents.md#agent-status).
Requests that name a configured host run on its own Mimux through [the relay](../files.md#browsing-and-uploads); a host whose Mimux predates them answers with a failed precondition.
mimux-gui's [Ask window](../../gui/ask.md#ask-window) starts each Claude Code conversation through `RunTerminalCommand` in a scratch session on this machine named after `ask`, or `ask-<project session>` for a project's, so its agent reports and shows like any other; [the Ask task](../../../crates/mimux-gui/src/ask.rs) keeps which session holds each conversation, since scratch sessions belong to no project.

## herdr-core terminals

A herdr-core session has one pane, its terminal. The pane ID is the numeric part of the terminal address, such as 7 for `t7`. The CLI and MCP tools also accept the full address.
[The herdr-core adapter](../../../crates/mimux-infra/src/herdr_core/panes.rs) lists terminals through the API's full records, since `hc ls` leaves out their processes: the foreground group comes from herdr-core's foreground leader, the session's shell from the program the terminal started, and herdr-core counts no attached clients.
[The listing's decoder](../../../crates/mimux-infra/src/herdr_core/reply.rs) looks past recognized launchers to find the program. For example, herdr-core's `shell` setting can start a shell through `systemd-run` to [place it in Mimux's slice](../../platform-installation.md#session-slice-on-linux).
The listing reports that program as the foreground until herdr-core first samples the foreground.
Captures run `hc read`, which scrolls a full-screen program to read its history, and keys run `hc keys`, which encodes each for the program's keyboard modes and waits until a person has stopped typing into the terminal for a few seconds.
No `hc` command types text without Enter, so [a short `hc connect` session](../../../crates/mimux-infra/src/herdr_core/connection.rs) attaches as a viewer that sets no size and writes the text as automatic input, which herdr-core does not count as a person's typing.
