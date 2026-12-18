# Sessions, profiles, and tabs

## Sessions and profiles

The window shows the selected profile's saved tabs, the same tabs the phone and other clients open, and follows their changes.
It opens on the session palette and shows the first saved tab once the tabs are restored; with no saved tab, the palette stays.

When another viewer sizes a shared herdr-core session, the desktop follows [the program's grid](../agents/terminal/streams.md#shared-herdr-core-screens).
If the grid is taller or wider than the window, the desktop shrinks the cells to fit and restores the configured size when there is room.

The window remembers its profile; its first launch uses the server's active profile.
Profile and project edits from any client or box, including additions, deletions, and changes to names, icons, or colors, appear shortly in both the session window and the quake. If the window's profile is deleted, it switches to the server's active profile, or to the first profile if there is no active one. See [catalog refresh](../../crates/mimux-gui/src/desktop/catalog_refresh.rs).
The header's profile selector button shows the profile's icon in its color, and the selector lists each profile with its icon, its projects' colors, and its project and open tab counts, and marks the profile in use with a check and In use.
Up and Down choose a profile, Enter or a click uses it, as `--profile` does, and Esc closes the selector; Edit projects… opens the palette's project editor, and Edit profile… and New profile… the [card](catalog-editor.md#catalog-editor) that edits the profile in use or creates one.
The [profile selector](../../crates/mimux-gui/src/window_shell/profile_selector.rs) counts the open tabs in other profiles each time it opens, so their counts appear a moment later.
The terminal keeps the keyboard after the profile selector closes and after a tab's close button.
Sessions in both profiles keep their tabs and terminals; only sessions entering or leaving the profile open or close tabs.

Each tab names its session and, depending on the shared tab title setting, the title of the program it shows; the PWA's System settings and `mimux settings terminal-tab-title` change that setting.
A project's tabs follow the tab title in its PWA appearance settings, as the PWA's tabs do: the project's icon in its color before the session's or the project's name, either name alone, or the icon alone.
Neighboring tabs of one project share an underline in the project's color.
The active tab glows in its project's color, brightest above the underline and fading toward the top. The glow sits beneath the label and the amber or red tint for a waiting or failed agent. The Settings tab and tabs without a project glow white when active. Hovering over a tab doesn't give it a glow.
When you select a tab, the glow rises from its underline and settles. The previously selected tab's glow fades out faster than the new one rises. The glow changes instantly for the first tabs, restored tabs, and when reduced animations are enabled. It follows its tab as it grows, slides, closes, or is dragged.
While the window is in the background, the glow dims to a faint trace and rises again once the window is active.
In the quake, whose row runs along the window's bottom edge, it rises from the underline toward the terminal.
The [tab glow code](../../crates/mimux-gui/src/tab_row/tab_glow.rs) sets its appearance and timing.
A tab outside every project shows a terminal glyph where a project tab shows its icon, and the Settings tab a gear.
A tab on another host shows the host's monogram right after its name: a small rounded square holding its initial, or two letters when another configured host or this machine shares the initial, tinted by the host's place in the configuration, as [host monograms](../../crates/mimux-gui/src/window_shell/host_monogram.rs) decide; it turns into a dashed gray outline while the host does not answer, and the tab's tooltip names the host.
When a host reports that it is going to sleep or shutting down, or the server infers that state, its tabs collapse into a chip at the end of the row. The chip shows the host's dashed monogram and the number of hidden tabs. The active tab stays visible. Hosts that stop responding for other reasons, such as network trouble or a stopped Mimux server, keep their tabs in place.
Click the chip to open that host's tab list on the palette's [Hosts page](palette.md#session-palette). Choose a tab to show it with its status card. It stays visible until you switch tabs.
The tabs keep their saved places, here and on every client, and return to them when the host answers, without moving the selection.
The window moves off a tab whose host goes away to the nearest tab the row shows, unless the window has the keyboard focus, when the tab stays with its card; a launch, a restore, and a closed tab land on a tab the row shows too.
Tab keybindings count the tabs the row shows: stepping, numbered positions, closing the other tabs or those to the right, and `move_tab`, which steps the shown tab over its project's tucked tabs.
The [host shelf code](../../crates/mimux-gui/src/window_shell/host_shelf.rs) groups sleeping or powered-off hosts' tabs and determines which tabs stay visible.
While a tab shows its session's scratch companion, which Alt+w toggles on a herdr-core session, a pencil and `scratch` on a near-black pill follow its name, as the status line of [Mimux's tmux bindings](../platform-installation.md#tmux-bindings) marks tmux's scratch popup, and its tooltip says so, and an amber frame lines the terminal's edges, in the session window and the quake, over the terminal rather than taking room from its grid; they go once the session shows again or the tab reattaches, which shows the session.
A tab carries one mark for whatever in its session most needs you:

- An amber spark, with the whole tab tinted and ringed in amber, while a Claude Code agent there waits on you; it stays while you look at the tab, until the agent is answered, and the shown tab drops the ring so it still outranks the tabs asking for you.
- A red spark, with a red tint and ring, while an agent's turn there failed, until it is retried or moves on.
- A green check once an agent there finished its turn while nobody looked at the session.
- The dot, for a session without agents whose program rang the bell or asked for attention since it was last shown.

Working agents mark nothing; the tab's tooltip names an agent's mark, and [the shared rule](../../crates/mimux-models/src/agents/session_mark.rs) picks it.
Tabs share the row's width equally. As space runs out, the [tab layout](../../crates/mimux-gui/src/tab_row/tab_fit.rs) hides the program title first, then the host monogram, then fades out the end of the tab name. It reserves space for the status mark, project icon, scratch pill, and active tab's close button.
The shown tab keeps a close button, and the row scrolls once tabs would get less room than the shown tab's close button and mark need.
Another tab shows its close button while the pointer is over it, in room its program title, monogram, and name give up rather than by widening, and goes without one when too narrow for it beside its mark and icon; clicking it closes that tab without showing it, as [the tab content](../../crates/mimux-gui/src/tab_row/tab_content.rs) lays out.
Click a tab, press a tab [keybinding](input.md#keybindings), such as Ctrl+Page Up and Ctrl+Page Down or Alt+1 through Alt+9, or swipe sideways on a touchpad over the terminal, as [Input](input.md#input) describes, to switch tabs.

Drag a project's tab past GTK's drag threshold to move it; the shown tab stays shown and keeps the keyboard, so a drag never redirects typing or a paste, while a click still switches tabs and a middle click still closes one.
While the pointer stays within the tab's run of its project's tabs, the tab follows it and its siblings slide aside.
Once the pointer passes the run's edge, the tab slides back into its slot and the whole run lifts and follows the pointer among the other projects' runs until you let go; a project's only tab moves its run from the start.
Tabs outside every project and the Settings tab stay where they are and do not drag.
Letting go keeps the new order for every client and profile showing the project: a tab's place within its project, or the project's place in the profile, right after the run it now follows, or before the run it now leads; Esc puts everything back.
The row scrolls while the pointer nears either of its ends, and shows the new order at once; when another client changed the tabs or the profile's projects first, the tabs return to the server's order and the row says why at its end for a few seconds.
The [tab drag code](../../crates/mimux-gui/src/tab_row/tab_drag.rs) determines which tabs move and where they can be dropped.
Ctrl+Shift+Page Up and Ctrl+Shift+Page Down, the default `move_tab` [keybindings](input.md#keybindings), also move the shown tab one place left or right within its project's run, wrapping from either end of the run to its other end.

Right-click a tab for its menu, headed by its session's name and its program's title:

- Reopen or Retry now, while the tab's card offers it.
- New session in the tab's project, which starts the project's lowest numbered session that neither runs nor has a tab on the tab's machine, as the palette's Start new does, and shows it in a new tab right after the clicked one; it says why it waits while the tab's host is offline or has not answered yet.
- Edit project…, which opens [the card](catalog-editor.md#catalog-editor) that edits the tab's project.
- Close tab, as its close button does.
- Kill session, while the session runs: the first click turns it into a red Kill ‹session›?, and the second ends the session on its machine, as the palette's kill does; Esc or a click outside keeps it. It waits while the tab's host is offline.
- One section per agent thread in the session, under its title and maker's mark: Show in Agents panel opens the panel at its row, which lights for a moment, unfolding the Closed list when the row sits there; and Pin to top or Unpin pins the session as the row's menu does.

The Settings tab's menu offers Close tab alone.
[The menu's items](../../crates/mimux-gui/src/window_shell/tab_menu.rs) derive from the tab's state when it opens.
The shown tab draws its terminal as Ghostty 1.4.0 draws a surface: a blinking cursor blinks while the window is active, and an inactive window shows the cursor hollow.

## Closing tabs and the window

Closing a tab, with its close button, a middle click, or the `close_tab` keybinding, Ctrl+Shift+W by default, removes its saved tab on every client and keeps the session running.
While the window is reconnecting to the server, the saved tab stays and its tab returns once the window reconnects.
When a tab's session exits or detaches, the tab stays, shows why it stopped, and offers Reopen, which attaches the session again or starts it in its project when it is missing; its saved tab stays.
A tab whose connection drops shows that it is disconnected and reattaches on its own; Retry now reattaches at once.
A tab on another host waits to reattach until the server reports that host running again, then reattaches at once, and in the session window, while hidden, waits until it is shown.
The tab's card explains why the host is unreachable when the server refuses an attachment or when a tab disconnects or waits to start while its host is asleep or off. It shows when the host went to sleep or shut down and why if the host reported it, how long it has been asleep or off if known, or when the server last reached it. Times follow GNOME's clock settings and include the date for earlier days. The card says the tab will reattach when the host answers. Retry now immediately retries the attachment and asks the server to retry the host.
In the session and quake windows, the card also offers Wake while this computer's Mimux can wake the host, and says below its buttons how the wake goes, or why this computer cannot wake the host, as [Waking a host](../connections.md#waking-a-host) describes; the tab reattaches as soon as the server lists the host answering.
While the host is asleep or off, the card of a project's tab also offers the project on this machine, such as Open atlas on desk, or Start atlas on desk when its session does not run here: it shows the window's tab of that session, or else opens the session in a new tab, as [the card's offer](../../crates/mimux-gui/src/window_shell/status_card.rs) decides.
In the session window, a tab on another host that stays hidden for [the shared grace period](../../crates/mimux-transport/src/pause.rs) detaches, so its output stops crossing the network, and attaches afresh when shown, with its program's current screen and without the scrollback it had; the [quake](quake.md#quake-window) keeps such tabs attached.
A hidden tab stops sizing its session's windows, on this machine or the host, until it shows again, so the clients that show the session size it.
A window counts as hidden while it is unmapped, minimized, or suspended. It also counts as hidden after the compositor keeps it off all monitors for a moment. On GNOME under Wayland, that includes windows on another workspace and minimized windows GTK still reports as visible. Under X11, a window on another workspace counts as visible.
The session, quake, and Ask windows use the same [visibility check](../../crates/mimux-gui/src/session_window/visibility.rs).
While the terminal under such a card has the keyboard, Enter runs Reopen or Retry now instead of reaching the terminal; holding Enter runs it once and types nothing until released, Enter with Ctrl, Shift, Alt, or Super keeps its keybindings, and a card that shows the tab connecting offers nothing to run.

When the window loses its server, the header reads Server unreachable beside an amber dot, and a panel over the terminal replaces the tabs' cards: it counts down to the next attempt, names the machines whose sessions keep running, and shows the error behind Details.
The [server connection](../../crates/mimux-gui/src/desktop/server_updates.rs) retries at increasing intervals up to its configured limit. When the server answers, the window reattaches every tab.
Retry now tries at once; Start server starts the registered Mimux service, as `mimux up` does, then tries at once, or says why it could not, such as a service `mimux setup` never registered.
If the server is reachable and a host stops responding, the affected tabs show their own cards.
The [quake](quake.md#quake-window) and [Ask](ask.md#ask-window) windows show the same panel. The quake also offers a [local shell](quake.md#without-a-server). When the server answers, both windows reconnect their requests. If that fails, they show the error and retry at increasing intervals up to the [connection's retry limit](../../crates/mimux-gui/src/controller.rs).

Closing the window, `mimux-gui stop`, or losing the server keeps every saved tab and session.
The window closes once its terminals have detached, or after a few seconds.
