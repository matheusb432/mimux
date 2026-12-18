# Catalog editor

Use the catalog editor to create, edit, or delete profiles and projects in the session and [quake](quake.md#quake-window) windows.
The editor uses the [session palette's](palette.md#session-palette) glass styling and dims the terminal behind it. The editor has keyboard focus until it closes, then focus returns to the terminal.
One card shows at a time: opening the card closes the palette and the [task picker](task-picker.md#task-picker), and opening either, or the quake's session list, closes the card, asking first when its details are unsaved.
A palette with unsaved project changes stays instead and says so.
While no tab can take the palette's place, the palette waits beneath the card.
A [jump to a waiting agent](quake.md#needs-you-inbox) also closes the card and asks first if there are unsaved details.

## Opening it

- Edit project… in a project tab's [menu](tabs.md#sessions-and-profiles).
- The pencil or F2 on a profile or project in the [palette](palette.md#session-palette); F2 also edits a session row's project.
- New project… among the palette's commands and after the shown profile's projects, and New profile… after its profiles.
- Edit profile… and New profile… in the header's profile selector; Edit profile… edits the profile in use.

The window's actions `win.edit-profile` and `win.new-profile` open the card too.

## Look

A project or profile opens on its Look page, where choosing a color or icon saves at once and Undo or Ctrl+Z steps back through the choices made since the card opened; Ctrl+Z in a field with typed text undoes that text first.
Undo reverts choices made in the card and preserves concurrent changes from other clients.
Choose a preset project color or enter any color as `#rrggbb`. Use inherited color clears the override.
Choose whether project tabs show the icon, the session or project name, or both.
A profile uses a preset color. If another profile already uses a color and icon together, the editor dims the choice, names that profile in the tooltip, and prevents selection.
Type in the search field or while an icon has focus to filter the icons. Press Down to enter the grid and Up from its first row to return to the field. Use the arrow keys to move between icons. Enter picks the focused icon, or the first match from the search field.
When a save fails, the look goes back and the footer says why.
Closing the card or the window still saves the look chosen last.

## Details

Save or Ctrl+S saves all details together. The footer lists unsaved changes.
A field that cannot be saved says why below it.
Saving also adds an extension still typed in its field. If the editor rejects it, the text stays in the field and the footer explains why.
Project details include the folder (selected with Choose folder…), display name, session name, terminal layout, what Files and quick read show, the upload location, and push notifications. Profile details include the name, which folders Files lists, and the terminal layout.
Saving a folder or session name that leaves running sessions behind asks first.
Pause project and Resume project, Use this profile, and Edit projects…, which opens the palette's project editor, act at once; Delete, at the page's end, asks first.
A new project starts from its folder, whose name suggests the rest, and joins the profile the window shows; a new profile starts with its name.
Either then opens on its Look page.
Closing the window discards unsaved details without asking.

A change another client made to the project or profile shows in the card as it arrives, except in details edited here, and the footer says when it was deleted.

## Keys

Esc closes a confirmation first, then clears the icon search, then closes the card. Esc and a click outside the card both ask before closing it with unsaved details.
Ctrl+1 and Ctrl+2 show Look and Details, and Tab and Shift+Tab move through the card's controls and around.
[The card's keys](../../crates/mimux-gui/src/catalog_editor_keys.rs) are fixed and come before window keybindings, which still act while the card shows.

The card keeps one size across its pages and states; in a window too short for it, the icon grid shrinks, then the page scrolls.
The [editor model](../../crates/mimux-gui/src/window_shell/catalog_editor.rs) tracks changes and prompts for confirmation. The [card view](../../crates/mimux-gui/src/catalog_editor_view.rs) renders the form, and the [desktop editor code](../../crates/mimux-gui/src/desktop/catalog_editor.rs) sends requests to the server.
