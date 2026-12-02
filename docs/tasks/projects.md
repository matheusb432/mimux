# Projects

A project connects a short ID and title to a task directory. It can also keep a source directory for [agent sessions](session.md).

pwf's projects are projects of mimux's project list that pwf tracks tasks for: adding one registers it there, or tracks the mimux project with the same ID and title, and pausing, resuming, or retitling one in pwf or in mimux changes both. Project IDs stay as mimux registered them.

## Creating

Register a project in an Obsidian vault:

```bash
pwf project add-vault ~/notes --id app --tasks-path projects/my-app --source-path ~/code/my-app
```

`--tasks-path` is relative to the vault root. The title defaults to `my-app`, based on the final directory name. Omit the vault path to use the current directory. Omit `--source-path` when the project does not need agent sessions.

Obsidian is optional. A project can point directly to any task directory:

```bash
pwf project add --kind directory '{"id":"APP","title":"my-app","source":{"value":"~/code/my-app"},"tasks":{"kind":"directory","path":"~/notes/my-app"}}'
```

## Listing and reading

List projects or inspect the full record for one project:

```bash
pwf project list
pwf project get APP
```

Adding, editing, renaming, pausing, and resuming a project print one summary line; add `--json` when a script needs the structured result. `pwf project remove` prints what it kept and what it dropped.

## Pausing and removing

`pwf project pause APP` and `pwf project resume APP` pause and resume a project in mimux's project list. `pwf project list` marks a paused project `(paused)` and one mimux does not manage `(unmanaged)`.

A paused or unmanaged project's tasks stay readable: `pwf task get` and the MCP `task_get` tool open them. Until it is active again, pwf refuses to add tasks or notes to it and to edit, claim, close, activate, backlog, land, or delete its tasks, start agent sessions for them, or edit and delete its notes. Commands that take a task ID, and the MCP tools, refuse with a message naming its status and the command that makes it active. CLI commands that take the project itself, such as `pwf task add`, `pwf note add`, and `pwf task clone --project`, choose among active projects only, so they reject it as an invalid project value.

`pwf project remove APP` removes the project from mimux's project list and drops the settings pwf and gtl keep for it, such as task numbering, groups, and gtl's comparison branch. Its task files, notes, task directory, and checkout stay on disk, and the command prints the task directory it kept. pwf no longer opens or searches a removed project's tasks; read their files in that directory. `mimux project delete APP` removes a project the same way, and also clears the settings pwf and gtl still keep for an ID that mimux's project list no longer holds, which `pwf project remove` cannot find.

## Default scope

Outside a project's directories, task lists and the terminal UI cover the projects the active mimux profile shows, or every active project while no profile is active or it shows none. `pwf scope show` prints them; change them with `mimux profile activate` and `mimux profile projects`.

See [Obsidian integration](obsidian.md) for vault removal and generated snapshots.
