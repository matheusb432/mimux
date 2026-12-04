# Session palette

The header's new-tab and command palette buttons and the `new_tab` and `toggle_command_palette` [keybindings](input.md#keybindings), Ctrl+Shift+T and Ctrl+Shift+P by default, open the palette over the shown terminal, which dims behind it and keeps its size.
The new-tab button and `new_tab` list only sessions without a tab in the window, running or not, and an empty search selects the shown tab's project's first such session, on the shown tab's machine where it has one: with tabs for `mux` and `mux-1` it selects `mux-2`, which Enter attaches while it runs, and with a tab for `pwf` alone New pwf-1.
The palette is a card of the [panels'](panels.md#panels) smoked glass, with text in the tab row's sizes and the selected row raised; while it lies over the terminal alone and the terminal runs [custom shaders](configuration.md#custom-shaders), the window blurs the picture beneath the card, brightened by what the dimming takes, so it glows through the card's tint as through a panel's; elsewhere, such as over the Agents sidebar, the card is opaque.
The palette takes the keyboard while it shows; the terminal takes it back once the palette closes.
It keeps one size while the search narrows its rows, a notice shows, or nothing matches: long names end in an ellipsis, and only a window too short for it shrinks it, its rows then scrolling.
Type part of a session's, project's, or host's name; an exact session name is selected first, then prefixes, other matches in the name, project names, host names, and scattered letters, as [the search ranking](../../crates/mimux-models/src/terminal_catalog/search.rs) orders them.
Another host's offer follows the matching sessions that start its project on this machine, so with `kite` open in a tab, searching `kite` selects New kite-1 here before New kite on another host, though that offer names the search exactly.
Sessions lists sessions with a tab or a running multiplexer session; Start new lists sessions Enter would start, such as a project's lowest numbered session that neither runs nor has a tab.
Each row shows its project's icon in the project's color, as the PWA's picker does, with a question mark for an icon the catalog lacks; then its host's monogram and name, this machine's in gray under its host name, and what Enter does: Switch to tab, Reattach a stopped tab, Attach a running session, Start session, or Start on another host.
Each project offers a session on one reachable configured host; Left and Right, or the arrows around its host, move the offer between reachable hosts, and the window remembers the choice for the project.
The Hosts command opens each configured host's connection status, which says why a host does not answer and how long it has been asleep or off, or what it announced and how long ago, such as "Went to sleep 14m ago (idle)", when the server last reached it, a Retry action, and expandable diagnostics. In the session and quake windows, the row of a host that does not answer and that this computer's Mimux can wake says Wake in place of Retry, and Enter wakes it as [Waking a host](../connections.md#waking-a-host) describes; the row then says how the wake goes, such as "Waking tower… usually about 30 s", or why this computer cannot wake the host. Searching a host's full name also reveals it and its sessions while it is not answering; where the Hosts page offers Wake, a row that offers a new session on such a host, which otherwise says Offline, says Wake ‹host›, and Enter wakes the host. Under the hosts, the page lists the window's tabs on hosts that are asleep or off, which the [tab row](tabs.md#sessions-and-profiles) tucks away: Enter shows the tab and Delete closes it. Offline hosts stay out of ordinary creation offers and unsaved session suggestions; open remote tabs remain available. [Sessions on other hosts](../connections.md#sessions-on-other-hosts) describes discovery and outage behavior shared with the PWA.
Active projects outside the profile follow its members, dimmed and marked outside this profile; Enter adds the project to the profile and opens the session.
F2 opens [the card that edits the row's project](catalog-editor.md#catalog-editor), as does the pencil on a Start new row.
Ctrl+Delete or Ctrl+K asks inline before killing a running session, on this machine or through its host's Mimux; Enter or Kill session confirms and Esc keeps it.
Delete, or the row's close button, closes the session's tab and keeps the session.
Esc closes the confirmation, then clears the search, then closes the palette, which stays while no session tab can take its place.
A click runs a row's Enter action, and a click outside the palette acts as Esc.
F5 asks the server for fresh host listings and says so; rows change as hosts answer.
Changes run one at a time; searching and moving stay available meanwhile.

Tab switches to Profiles, each with its icon in its color, where Enter uses the highlighted profile and returns to its sessions.
F2, or the row's pencil, opens [the card that edits the profile](catalog-editor.md#catalog-editor), and New profile… the card that creates one.
Right, or the row's list button, opens the profile's projects: its members in order, then active projects outside it, filtered by name, ID, or path.
Enter adds or removes the highlighted project, Shift+Up and Shift+Down reorder members, and Ctrl+S saves them for every client, as the PWA's project manager does.
A save fails when another client changed the members since the editor read them; the editor then reads them again and keeps its changes, so saving again replaces that change.
F2, or the row's pencil, opens the card for the highlighted project, and New project…, while the window shows that profile, the card that creates one; both wait while member changes are unsaved.
Esc clears the filter, then leaves the editor and discards unsaved changes.
[The palette keys](../../crates/mimux-gui/src/palette_keys.rs) are fixed, since Ghostty has no keybinding actions for them; window keybindings, such as switching tabs, still act while the palette shows.

Upload files…, beside Settings and Appearance, hides the palette and asks for files in a dialog for the tab behind it, which receives them as [dropped files](input.md#uploading-files) do; its row says where they go, or why that tab takes none.
New project… opens the card that creates a project in the shown profile.
Settings opens the session window's [Settings tab](configuration.md#settings), and Appearance shows or hides the [Appearance panel](configuration.md#appearance-panel).
