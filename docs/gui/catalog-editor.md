# Projects and profiles

A project is a folder Mimux starts terminals in. A profile is a named group of projects with its own row of tabs. You create and edit both on one card, in the session window or the [quake](quake.md), and changes reach every client.

Open the card in any of these ways:

- **Edit project…** in a tab's right-click menu.
- **Edit profile…** or **New profile…** in the profile list in the header.
- F2 or the pencil on a row of the [palette](palette.md), or its **New project…** and **New profile…** rows.

A new project starts from its folder, whose name suggests the rest, and joins the profile the window shows. Creating it returns to the palette with the project selected, so Enter opens its first terminal. A new profile needs only a name.

## Look

Choose a color and an icon. Each choice saves at once, and **Undo** or Ctrl+Z steps back through the ones you made since the card opened.

- A project takes a preset color or any `#rrggbb` value. **Use inherited color** clears it.
- **Tabs show** decides whether the project's tabs carry the icon, a name, or both.
- A profile takes a preset color. Two profiles cannot share both color and icon, so the card dims combinations in use and names the profile that has them.

Type to filter the icons and press Enter to pick the first match.

## Details

Edit the fields, then press **Save** or Ctrl+S to save them together. A field that cannot be saved says why.

A project has a folder, display name, session name, terminal layout for the phone, upload folder, push notifications, and rules for which files the Files view and quick read show. Quick read is the list of files recently mentioned in a terminal.
A profile has a name, which folders Files lists, and a default layout.

Changing a folder or session name asks first if it would leave running sessions behind.

These act at once, outside **Save**:

- **Pause project** hides it from profiles, Files, and Terminal until you choose **Resume project**.
- **Use this profile** switches the window to it, and **Edit projects…** opens its [list of projects](palette.md#profiles-and-their-projects).
- **Delete** asks first. Deleting a project removes it from Mimux and leaves its folder and sessions alone. Deleting a profile keeps its projects.

## Closing the card

Esc and a click outside the card ask before discarding unsaved details. So does opening the palette, the [task picker](task-picker.md), or the quake's session list, which takes the card's place. Closing the whole window discards them without asking.
Ctrl+1 and Ctrl+2 switch between **Look** and **Details**.

If another client changes the same project or profile, the card shows the change, except in fields you have edited.
