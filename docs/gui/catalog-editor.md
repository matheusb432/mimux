# Catalog editor

A card over the terminal edits, creates, and deletes profiles and projects, in the session and [quake](quake.md#quake-window) windows.
It is the [session palette's](palette.md#session-palette) glass, dims the terminal as the palette does, and takes the keyboard while it shows; the terminal takes it back once the card closes.
One card shows at a time: opening the card closes the palette and the [task picker](task-picker.md#task-picker), and opening either, or the quake's session list, closes the card, asking first when its details are unsaved.
A palette with unsaved project changes stays instead and says so.
While no tab can take the palette's place, the palette waits beneath the card.
A [jump to a waiting agent](quake.md#needs-you-inbox) closes the card too, asking first alike.

## Opening it

- Edit project… in a project tab's [menu](tabs.md#sessions-and-profiles).
- The pencil or F2 on a profile or project in the [palette](palette.md#session-palette); F2 also edits a session row's project.
- New project… among the palette's commands and after the shown profile's projects, and New profile… after its profiles.
- Edit profile… and New profile… in the header's profile selector; Edit profile… edits the profile in use.

The window's actions `win.edit-profile` and `win.new-profile` open the card too.

## Look

A project or profile opens on its Look page, where choosing a color or icon saves at once and Undo or Ctrl+Z steps back through the choices made since the card opened; Ctrl+Z in a field with typed text undoes that text first.
Undo takes back what was chosen in the card and keeps what another client changed meanwhile beside it.
A project takes a preset color or any other, written as `#rrggbb`; Use inherited color drops its own.
It also chooses what its tabs show: the icon, the session's or the project's name, or both.
A profile takes a preset color, and a color or icon that another profile already uses together is dimmed, names that profile in its tooltip, and cannot be picked.
Typing searches the icons from the field or from a cell; Down goes from the field into the grid and Up from its first row back, arrows move between cells, and Enter picks the cell, or from the field the first match.
When a save fails, the look goes back and the footer says why.
Closing the card or the window still saves the look chosen last.

## Details

The Details page saves together, with Save or Ctrl+S, and its footer names what is unsaved.
A field that cannot be saved says why below it.
Saving also adds an extension still typed in its field; one that is refused stays there and the footer says why.
A project's details are its folder, which Choose folder… asks for in a dialog, its display name, its session name, its terminal layout, what Files and quick read show, where uploads go, and its push notifications; a profile's are its name, which folders Files lists, and its terminal layout.
Saving a folder or session name that leaves running sessions behind asks first.
Pause project and Resume project, Use this profile, and Edit projects…, which opens the palette's project editor, act at once; Delete, at the page's end, asks first.
A new project starts from its folder, whose name suggests the rest, and joins the profile the window shows; a new profile starts with its name.
Either then opens on its Look page.
Closing the window discards unsaved details without asking.

A change another client made to the project or profile shows in the card as it arrives, except in details edited here, and the footer says when it was deleted.

## Keys

Esc closes a confirmation, then clears the icon search, then closes the card, asking first when details are unsaved; a press outside the card closes it alike.
Ctrl+1 and Ctrl+2 show Look and Details, and Tab and Shift+Tab move through the card's controls and around.
[The card's keys](../../crates/mimux-gui/src/catalog_editor_keys.rs) are fixed and come before window keybindings, which still act while the card shows.

The card keeps one size across its pages and states; in a window too short for it, the icon grid shrinks, then the page scrolls.
[The editor](../../crates/mimux-gui/src/window_shell/catalog_editor.rs) owns its state and what it asks first, [the card](../../crates/mimux-gui/src/catalog_editor_view.rs) draws it, and [the desktop](../../crates/mimux-gui/src/desktop/catalog_editor.rs) calls the server for it.
