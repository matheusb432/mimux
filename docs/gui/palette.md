# Session palette

The palette finds any session, here or on your other computers, and opens it in a tab, starting it if needed.
Press Ctrl+Shift+P, or the magnifier in the header, for every session plus commands. Press Ctrl+Shift+T, or the + button, for sessions that have no tab yet. That view starts on the next session for the project you are in, so Ctrl+Shift+T then Enter opens another terminal beside it.

Type part of a session, project, or computer name, then press Enter. Exact session names come first, then names that start with your text, then looser matches.

- **Sessions** lists sessions that are open or running.
- **Start new** lists what Enter would start: each project's own session, or its next number, such as `atlas-2`. Projects outside the current profile come last, dimmed, and choosing one adds it to the profile.
- **Commands** holds **Upload files…**, **Start an agent on a task…**, which opens the [task picker](task-picker.md), Settings, Appearance, Hosts, and **New project…**. Without projects, **New project…** comes first.

The label at the end of each row says what Enter does, such as **Switch to tab**, **Attach**, or **Start session**.

## Keys

| Key | Does |
| -- | -- |
| Enter | Runs the row's action, as a click does |
| Left, Right | Moves a new session between this computer and your other ones. The window remembers the choice for each project |
| Delete | Closes the session's tab and keeps the session |
| Ctrl+K or Ctrl+Delete | Kills the session, after asking |
| F2 | [Edits](catalog-editor.md) the row's project or profile |
| F5 | Asks every computer for its sessions again |
| Tab | Switches between sessions and profiles |
| Esc | Clears the search, then closes the palette |

These keys are fixed. Your other window keybindings, such as switching tabs, keep working while the palette is open.
The palette stays open while the window has no tab to show.

## Other computers

**Hosts** lists the computers [configured for Mimux](../several-computers.md#open-terminals-on-other-computers) and whether each answers. For one that does not, it shows how long it has been asleep or off, or its last message, such as "Went to sleep 14m ago (idle)". Press Right for diagnostics.
Enter runs **Retry**, or **Wake** where this computer [can wake that one](../waking-computers.md#wake-a-computer).
Below the computers are the tabs hidden while theirs is asleep or off. Enter shows one and Delete closes it.

Sessions on a computer that does not answer stay out of the search until you type its full name.

## Profiles and their projects

Press Tab for **Profiles**, and Enter to switch to one.
Press Right on a profile, or click its list button, to choose its projects:

- Enter adds or removes a project.
- Shift+Up and Shift+Down reorder the projects.
- Ctrl+S saves the list for every client. Esc leaves without saving.

If another client changed the list first, the save fails and shows the current list with your changes kept. Save again to replace the other change.
