# Session palette

The header's new-tab and command palette buttons and the `new_tab` and `toggle_command_palette` [keybindings](input.md#keybindings), Ctrl+Shift+T and Ctrl+Shift+P by default, open the palette over the shown terminal, which dims behind it and keeps its size.
The new-tab button and `new_tab` list sessions without a tab in the window, including sessions that aren't running. With an empty search, they select the first such session for the active tab's project, on the same machine if the project is available there. With tabs for `mux` and `mux-1`, the selection is `mux-2`, which Enter attaches to if it's running. With just `pwf` open, the selection is New pwf-1.
The palette uses the [panels'](panels.md#panels) smoked glass and the tab row's text sizes. The selected row is raised. When the card sits entirely over a terminal running [custom shaders](configuration.md#custom-shaders), the window blurs the shader beneath it and brightens it to offset the dimming. The card is opaque elsewhere, including over the Agents sidebar.
The palette takes keyboard focus and returns it to the terminal when it closes.
The palette stays the same size as results and notices change. Long names end in an ellipsis. In a shorter window, the palette shrinks and its rows scroll.
Type part of a session, project, or host name. The [search ranking](../../crates/mimux-models/src/terminal_catalog/search.rs) puts exact session names first, then prefixes, other matches within the session name, project names, host names, and matches on scattered letters.
Another host's offer follows the matching sessions that start its project on this machine, so with `kite` open in a tab, searching `kite` selects New kite-1 here before New kite on another host, though that offer names the search exactly.
Sessions lists sessions with a tab or a running multiplexer session; Start new lists sessions Enter would start, such as a project's lowest numbered session that neither runs nor has a tab.
Each row shows the project's icon and color, as in the PWA. Unknown icons appear as question marks. The row also shows the host's monogram and name, with this machine's monogram in gray below its name. The action label tells you what Enter does: Switch to tab, Reattach a stopped tab, Attach a running session, Start session, or Start on another host.
Each project offers a session on one reachable configured host; Left and Right, or the arrows around its host, move the offer between reachable hosts, and the window remembers the choice for the project.
The Hosts command shows each configured host's connection status. It shows why an unreachable host stopped responding and how long it has been asleep or off, or the host's last announcement, such as "Went to sleep 14m ago (idle)". It also shows when the server last reached the host, with Retry and expandable diagnostics.

In the session and quake windows, Wake replaces Retry on the row of an unreachable host that this computer can wake. Press Enter to wake it. The row shows progress, such as "Waking tower… usually about 30 s", or explains why this machine cannot wake the host. See [Waking a host](../connections.md#waking-a-host). Searching for an unreachable host by its full name reveals it and its sessions. A new-session row for that host shows Wake ‹host› if the Hosts page offers Wake, or Offline otherwise. Pressing Enter on Wake ‹host› wakes the host.

Below the hosts, the page lists tabs that the [tab row](tabs.md#sessions-and-profiles) hides while their hosts sleep or are off. Enter shows the selected tab and Delete closes it. Offline hosts stay out of ordinary session creation offers and unsaved session suggestions. Open remote tabs remain available. The PWA follows the same [session discovery and outage behavior](../connections.md#sessions-on-other-hosts).
Active projects outside the profile follow its members, dimmed and marked outside this profile; Enter adds the project to the profile and opens the session.
F2 opens [the card that edits the row's project](catalog-editor.md#catalog-editor), as does the pencil on a Start new row.
Ctrl+Delete or Ctrl+K asks inline before killing a running session, on this machine or through its host's Mimux; Enter or Kill session confirms and Esc keeps it.
Delete, or the row's close button, closes the session's tab and keeps the session.
Esc closes the confirmation, then clears the search, then closes the palette, which stays while no session tab can take its place.
A click runs a row's Enter action, and a click outside the palette acts as Esc.
F5 asks the server for fresh host listings and says so; rows change as hosts answer.
Changes run one at a time. Search and navigation stay available.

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
