# mimux-pet

`mimux-pet` runs Clawd, a pixel-art desktop pet that reacts to Claude Code and Codex sessions, with a usage widget beside him.
It runs on Linux under X11 or XWayland and draws in Maple Mono; without Maple Mono, text falls back to a built-in bitmap font.
`just pet install` installs it as `~/.local/bin/mimux-pet`, and on Linux `just update` installs it and restarts a running Clawd on the new build.

## Launch

```sh
mimux-pet
mimux-pet show
mimux-pet hide
mimux-pet settings
mimux-pet restart
```

`mimux-pet` and `mimux-pet show` show Clawd, starting the pet when none runs.
A new launch waits for his first frame to reach the X server and reports startup failures instead of silently succeeding.
Launching again remaps, raises, and repaints the existing pet; saved positions are fitted within a connected monitor.
`mimux-pet hide` hides him until the next `show`.

Clawd is a solid box who turns toward where he looks, his far side in shade, and types on a laptop.
`--look classic` draws him as the Claude Code logo seen face on, typing at a terminal; every other act plays alike in both looks.
The look applies when the command starts the pet; quit a running pet first.

`mimux-pet restart` restarts the running pet on the installed build.
It stops him the way a signal does, then starts the new build with his own command line and environment, so his look, frame size, visibility, and desktop session carry over, even from another terminal or over SSH.
It does nothing while no pet runs, and it also replaces a pet the earlier `clawd-stage` binary started.

## Menus

His menus and panels are blocks of his own material: a warm dark face lit along its top edge, its far side and base in shade as his is, with choices as keys that press down in his clay.

Right-click Clawd or the usage widget for the same compact menu.
A strip along its top says how many sessions are asking and how many Clawd counted done, or that none are waiting, and each tracked account's usage as `93% wk | 41% 5h`, each percentage pink from 90%, or why it has none; a 5-hour window the service has not reported reads `–`.
While Clawd tracks several accounts each line is named, and the columns line up.
While any session waits on you, its rows come next, the same rows as [his card](#sessions-waiting-on-you), and choosing one opens that session in mimux-gui.
Below them come **Sessions**, **Settings…**, **Hide both**, the **Desktop pet** and **Usage widget** switches, each saying whether its window is shown or hidden, and **Quit Clawd**.

**Hide both** hides the pet and usage widget together; once both are hidden, the tray menu offers **Show both** to bring them back with one click.
While only one is visible, **Hide both** hides that window too.
The switches show or hide each window independently: turn off **Desktop pet** to keep only usage on screen.
The widget keeps refreshing and can still be dragged or used to open **Sessions**.
Either window's menu can bring the other back.

Hover or use Up/Down and Enter to choose a row; Escape closes the menu, and closing it hands the keyboard back to the window that had it.
Clicking anywhere outside the menu or focusing another window closes it without acting on what was clicked.
Under GNOME on Wayland, a click on the bare desktop background reaches no X window and leaves the menu open, and the menu sees keys only when Mutter routes XWayland grabs to it (`xwayland-allow-grabs` with `ClawdDesk` in `xwayland-grab-access-rules` under `org.gnome.mutter.wayland`).

## Settings window

**Settings…** opens the settings window beside the window whose menu asked for it; `mimux-pet settings` opens it too.
Every choice applies at once, and the window shows changes made from the menus, the tray, or the command line too.
It stays open while another window has the focus; Esc or its close button closes it, and one opens at a time.

A rail on its left picks one of four sections.
**Clawd** shows him at his laptop over his visibility, size, floor, walk range, and **Lost him? → Bring him to the main screen**.
**Usage widget** shows him beside the widget as it draws right now, in its look, size, and accounts, with its 5-hour window and where it sits, over the widget's visibility, look, size, 5-hour window, accounts, placement, and **Dragged away? → Put it back in the corner**.
**Accounts** lists each tracked account's Claude home with its weekly meter and both windows' usage, and the rail flags the highest week at 90% or more.
**Boxes** lists the other hosts Mimux's server watches, and why it cannot reach one.
Clawd only reads those two lists; each pane names the file it comes from.
Choices are keys that press down in Clawd's clay while picked.

The window steers the running pet through `$XDG_RUNTIME_DIR/clawd-stage/desk.sock` and reads the settings he publishes in `desk-settings.json` beside it; while no pet runs, it says so.
The sessions dashboard asks him to open sessions through the same socket.

## Usage widget

The usage widget is a flat, slightly see-through panel of Clawd's face with soft corners and a thin border.
It shows the weekly usage percentage of each tracked account and turns the meter or percentage pink once the percentage reads 90% or more.
Click the widget to open the sessions dashboard with both the weekly and 5-hour windows.

**Look** offers two: **Block**, each account's name and bold weekly percentage, and **Card**, the default, a table of each account's week: its name, a ten-cell meter, the bold percentage, and how long until it resets.
Turn on **5-hour window** to show the 5-hour window beside each week: Block adds its percentage after the weekly one, and Card gives it a row of its own under the week with a thinner meter and its reset, every column aligned.
A 5-hour window the service has not reported reads as such instead of a percentage.
The choice is off by default and survives restarts.
Unavailable usage stays labeled as unavailable in both looks.
While Clawd tracks several accounts, both looks stack one per account, each named in place of the week label, with the percentages aligned.
Saved Line and Badge looks open as Block, and Ribbon as Card.

**Sits → At Clawd's feet** attaches either look to Clawd as he walks, moves, or flies.
The tag sits below his feet when there is room, beside them at the screen's bottom edge, and above him if neither side fits.
Dragging the tag detaches it.
Choosing **Where I drop it** or hiding the pet restores the tag's saved free position; showing the pet attaches it again.
**Put it back in the corner** detaches it and restores its default free position in the primary monitor's bottom-right corner.
Look and attachment preferences survive restarts.

The widget is a separate window that fits its style and text.
By default it starts beneath Clawd, or above him when there is no room below.
Its saved position uses desktop coordinates; older saved offsets are converted once when Clawd starts.

The usage widget has a **Size** of its own: **−** and **+** step it from 50 to 300 percent in steps of 10, apart from Clawd's.
A widget saved before it had its own size starts at the size it drew at beside Clawd.
The widget's size, visibility, and free position survive restarts.
Hiding Clawd keeps the usage widget visible.

Each tracked account has a choice in **Usage widget**, including when only one is tracked.
The Usage section of [mimux-gui's settings picker](gui.md#settings-picker) offers the same choices and saves them whether or not Clawd runs; a running Clawd takes them up within about a second.
These choices also control the native terminal’s Agents usage line and popover, which an open sidebar redraws as soon as either saves them:

- **Show** keeps its row visible, with a compact `—` after its usage expires.
- **Hide** removes its row.
- **Only when current** shows its row only while the server has a current usage sample.

These choices survive restarts, and an account missing from the server's usage keeps its choice for when it returns. You can hide every account; while no account is eligible, the widget disappears and returns when one becomes eligible. Its **On screen** switch keeps your requested visibility, and Clawd's menu, tray, and settings remain available to restore it.
The preview follows the same account choices. A widget that shows one of several accounts still names it.

## Size

Clawd's **Size** scales him and the menus and panels immediately to **50**, **67**, **100**, **150**, **200**, or **300** percent; try 200 on a 4K display.
Every size keeps Clawd's art pixels whole, so the step below 100 is 67 rather than 75.
Below 100, only Clawd shrinks; the menus and the panels keep their 100 size so their text stays readable.
His size survives restarts in `desk-scale.json`, and a saved 400% size migrates to 300%.

## Sessions waiting on you

A session waits on you while its Claude Code asks a question, asks permission, or asks for input.
Clawd leads you to it in [mimux-gui](gui.md): opening a session runs `mimux-gui --port <port> open -- <session>`, with `--host <host>` before `--` for another host's session, on the port of the server Clawd follows, and mimux-gui shows that session in its main window, starting the window when none runs.

Rest the pointer on Clawd for about 0.6 seconds while any session waits, and a card opens beside him in his menu's material.
It says how many sessions wait on you and lists each, the one waiting longest first: its session name, the project that owns it, and `on <host>` for another host's session.
A session outside every project shows only its name, and the card never shows what the session asks.
The card takes neither the pointer nor the keyboard from the window you work in.
It stays while the pointer is over Clawd or the card, and closes about 0.3 seconds after the pointer leaves both, once you click a row, or once nothing waits; click a row to open that session.
Dragging Clawd or opening his menu closes the card, and it opens again only after the pointer has left him.

Click Clawd without dragging him to open the session waiting on you, or, while several wait, to open the card at once.
While none waits, a click opens the only session done in mimux-gui, even while a cache cools, and clears its badge; with several sessions done or only a cooling cache, it opens the sessions dashboard, as [Session activity](#session-activity) describes.

Each session in the sessions dashboard ends in a key with an arrow leaving a box, which opens that session in mimux-gui and closes the dashboard.
The dashboard asks Clawd to open it, stamped with the time of the click, and he opens it as his card does; while no Clawd runs, the dashboard says so.

A session belongs to the project Mimux's server gives it: the active project whose session name it is, or else the one whose session name it continues with `-` and a number.
Clawd reads the projects from the server, and again whenever the server reports they changed.

Clawd looks for `mimux-gui` on his `PATH`, then where `cargo install` puts it, in `$CARGO_HOME/bin` or else `~/.cargo/bin`.
The launch runs apart from Clawd, writes to `desk.log`, and keeps running after he quits, since it may become mimux-gui's window.
A click or a key that opens a session gives the launch an X startup notification ID ending in that input's time, which Clawd announces to the window manager and hands mimux-gui as `DESKTOP_STARTUP_ID`, so the desktop lets its window take the focus.

### Answering from the dashboard

In the sessions dashboard, a session's **Answer** key opens an answer panel beside Clawd for its question.
The panel lists the session's questions down a rail on its left, each marked once answered, with **Submit** last saying how many are left.
The open question's choices sit beside it, each box filling with clay once picked, and a multi-select question moves on with its **Next question** or **Review answers** key.
Digits pick choices, Tab or the rail switches questions, and Esc cancels.
A question gets one panel at a time, and the choice is dropped if that session has moved on to another question by the time you pick it.
After you submit, Mimux's server types the answers into the session's dialog, on its host for another host's session, and the panel closes once the session moves on; it shows the server's reason when the answer could not be typed.
While the server is down, the panel shows [the lost-server strip](#while-the-server-is-down) and keeps your choices, faded and still, until it answers.
Typed answers are trimmed.

## Session activity

Clawd follows the Claude Code and Codex agents Mimux's server reports, on this machine and on the hosts it watches, as [mimux-gui's Agents panel](gui.md#agents-panel) does; an agent appears once its session's hooks report to the server, and leaves when its session ends or its pane closes.
A Codex session's questions are answered in its own terminal, so it shows no **Answer** key, and Codex reports no prompt cache, so it never warns of one.
Each session is named after its Mimux session, after its host for another host's agent, and titled by its title, or else its first linked pwf task.
While the server is down, Clawd idles and the menu's status strip and the widget say so; he follows the server again as soon as it answers.

### While the server is down

While Clawd cannot reach Mimux's server, he idles trailing a cord from his back to an unplugged plug on the floor.
The sessions dashboard and the answer panel show a strip at their top in their own material, with an amber edge, mimux-gui's plug, and **Lost the Mimux server**.
Below the title, the strip counts down to the next attempt, `retrying in 3 s`, then says `retrying…`, and adds that your sessions keep running.
**Retry now** tries at once, and **Start server** starts the registered Mimux service as `mimux up` does, then tries again; it says when the service was not set up, with `mimux setup`, or why it did not start.
**Details** shows the error behind the lost connection.
Beneath the strip, the dashboard keeps the last sessions and usage it read, faded and taking no clicks; one opened while the server was already down shows the strip alone.
A server too old to stream Claude usage reads as **Mimux's server is older than Clawd**, which asks you to update Mimux and restart its server, and offers no Start server.
The strip goes, and what it faded comes back, as soon as the server answers.

When an idle session's hour-long prompt cache holding more than 120k tokens of context is about to go cold, Clawd holds up an hourglass and points at it; while other sessions work he wears it over his act.
A question outranks the warning; click him while he warns to open the sessions dashboard, where the cooling sessions sit under the same hourglass, or, while one session is done, to open that session first and the dashboard on the next click.
Claude Code's status line reports when each session's cache goes cold, so a closed session never warns.

While a session thinks, three dots over Clawd's head fill and empty.
While its agents work, background agents included, he works at his computer as notes rise from his head, even after the session's own turn has ended; the dashboard lists that session as working, and its cache never warns.

When a session finishes a turn while Clawd watches, a mint badge off his top right counts it, so a session that finished while another still works stays noticeable after his celebration ends.
A turn you abort adds nothing, and a session whose subagents or background agents still work counts only once the last of them stops.
A session leaves the count once it takes another prompt, starts another turn, or closes.
The badge counts to nine, then shows a plus.
While no session asks, click Clawd to open the counted session in mimux-gui, which clears the badge once its launch starts; agents counted in one Mimux session are one session to open.
With several sessions counted, the click opens the sessions dashboard instead; opening the dashboard from anywhere marks the counted sessions **done** there and clears the badge.

## Sessions dashboard

The sessions dashboard (`mimux-pet sessions`) is a glance at every open session: what it is doing, how long its prompt cache stays warm, and both usage windows.
Sessions sit one to a line in groups by what they need from you, and a group with no sessions is left out.
**Asking you** comes first, each session with an **Answer** key that opens the answer panel beside Clawd for that exact question.
Then come **Done while you were away**, the sessions Clawd counted; **Cache cooling**, idle sessions whose cache is about to cool, under Clawd's hourglass; and **Working and idle**, each title led by what the session is doing.

Below the sessions, each tracked account gets a card, two to a row: its weekly percentage, a meter, and when the week resets, then the 5-hour window with its own meter and reset.
Each card is headed by its account's name while there are several.
It refreshes every second; Esc or a click elsewhere closes it.
It follows Mimux's server itself, so it shows what the widget shows without Clawd's help.
Quitting Clawd closes the dashboard and the settings window he opened; their output goes to the desk log.

## Accounts and boxes

Clawd shows the Claude and Codex accounts Mimux's server reports: the accounts listed under `[[usage.accounts]]` in Mimux's `config.toml`, in their order, then each other home a session's status line reports, as [Claude and Codex usage](gui.md#claude-and-codex-usage) describes.
Each session's agent reports the home it runs under, so the dashboard names each session's account beside its cache; a session from an unlisted home goes by its directory's name, such as `claude-work` for `~/.claude-work`, and a Codex session goes by the listed Codex account, else `codex`.
The Codex account has its own choice in **Usage widget**, as [the usage widget](#usage-widget) describes, so it can stay off the widget.
A lone account goes unnamed everywhere.

The sessions on other hosts come from the hosts listed under `[remote]` in Mimux's `config.toml`, which the server watches, as [sessions on other hosts](connections.md#sessions-on-other-hosts) describes.
Another host's sessions animate him, warn of cooling caches, and list in the dashboard under `host/session`, and their questions are answered there through the server.

No GNOME extension or desktop setting is installed or changed.

## Usage

The widget, the menu, the dashboard, and the settings window show the usage Mimux's server reports for each account: both windows' shares and resets, or why an account has none.
The server takes it from its sessions' status lines, and fetches the listed accounts' usage itself, as [Claude and Codex usage](gui.md#claude-and-codex-usage) describes; Clawd never reads a login or calls the usage service.
A window used past its limit shows as full; missing windows and elapsed reset windows show unavailable values instead of zero or old percentages.
Usage the server holds for too long without a new sample reads as `—`.

## Files

| Location | Holds |
| -- | -- |
| `$XDG_STATE_HOME/mimux-pet` (`~/.local/state/mimux-pet`) | Clawd's size, monitor, position, and walking bounds, the widget's placement, and account display choices |
| `$XDG_RUNTIME_DIR/clawd-stage` | The single-instance lock, control socket, published settings, the answer panels' locks, and `desk.log` |

On its first start, when `$XDG_STATE_HOME/mimux-pet` does not exist yet, Clawd copies what the earlier `clawd-stage` binary saved in `$XDG_STATE_HOME/clawd-stage`, which stays in place; the settings picker makes the same copy before it first saves an account choice.
The runtime directory keeps the earlier name, so the earlier binary and `mimux-pet` share one lock and never run at once.
Clawd does not start without `XDG_RUNTIME_DIR`, since a shared temporary directory could hold another user's files under that name.
Diagnostics go to `desk.log`; a launch keeps the previous pet's log as `desk.log.1`.
