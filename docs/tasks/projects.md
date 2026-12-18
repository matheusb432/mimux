# Projects

A project connects a short ID and title to a task directory. It can also keep a source directory for [agent sessions](session.md).

pwf tracks tasks for projects on mimux's project list. Adding a project registers it in mimux or uses the existing project with the same ID and title. Pausing, resuming, or changing the title updates the shared project from either tool. Mimux keeps the registered project ID.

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

A paused or unmanaged project's tasks stay readable: `pwf task get` and the MCP `task_get` tool open them. The project must be active to add, edit, or delete notes, start agent sessions, or add, edit, claim, close, activate, backlog, land, or delete tasks. Commands that take a task ID, and the MCP tools, refuse with a message naming its status and the command that makes it active. CLI commands that take the project itself, such as `pwf task add`, `pwf note add`, and `pwf task clone --project`, choose among active projects only, so they reject it as an invalid project value.

`pwf project remove APP` removes the project from mimux's project list and drops the settings pwf and gtl keep for it, such as task numbering, groups, and gtl's comparison branch. The task files, notes, and checkout stay on disk. The command prints the task directory so you can open the files there after pwf stops opening or searching them. `mimux project delete APP` also removes the project. Use it to clear leftover pwf and gtl settings for an ID already missing from mimux's project list, since `pwf project remove` requires the project to be listed.

## Default scope

Outside a project's directories, task lists and the terminal UI use the projects shown by the active mimux profile. They use every active project if there is no active profile or it shows no projects. Run `pwf scope show` to see the scope. Change it with `mimux profile activate` and `mimux profile projects`.

See [Obsidian integration](obsidian.md) for vault removal and generated snapshots.
