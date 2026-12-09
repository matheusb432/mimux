# mimux-pet

`mimux-pet` runs Clawd, a pixel-art desktop pet that reacts to Claude Code and Codex sessions, with a usage widget beside him.
It runs on Linux under X11 or XWayland and draws in Maple Mono; without Maple Mono, text falls back to a built-in bitmap font.
It installs with Mimux into `~/.local/bin/mimux-pet`, as [installing Mimux](platform-installation.md#installing) describes; `just pet update` installs it alone and restarts a running Clawd on the new build.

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
While no monitor is on, as while every display sleeps, Clawd waits for one to wake before he opens his windows; the launch says so and succeeds, and mimux-gui's Pet settings say so too.
Launching again remaps, raises, and repaints the existing pet; saved positions are fitted within a connected monitor.
`mimux-pet hide` hides him until the next `show`.

Clawd is 2D, 8-bit pixel art: the Claude Code logo's box, lit along his top row and shaded along his bottom, with a dark outline one art pixel wide around him, his props, his marks, and his badge, so he reads over light windows and dark ones alike.
Facing left or right, his eyes slide toward that side and his far arm tucks behind him; he types on a laptop he sets down beside him.
Everything he draws stands on one grid of art pixels.

He moves as a sprite does: he takes ten poses a second and holds each until the next, and every act is a script of drawn poses counted in those tenths.
Acts crouch before they move, hold their strongest pose, then squash and settle: he hops from place to place, leaps when a prompt arrives, and spins in the air when he cheers.
Standing idle he holds still between blinks, glances, and the occasional hop or fidget; asleep he changes only every two seconds, as he breathes and dreams.
While he holds a pose in place the pet draws nothing, and a new pose redraws only the rectangle that changed, so other windows do not wait on the X server behind him.
A thrown or dropped Clawd's window still moves sixty times a second, and takes the server's attention for each move.

`mimux-pet restart` restarts the running pet on the installed build.
It stops him the way a signal does, then starts the new build with his own command line and environment, so his frame size, visibility, and desktop session carry over, even from another terminal or over SSH.
It does nothing while no pet runs, and it also replaces a pet the earlier `clawd-stage` binary started.
A new build that cannot show him yet does not fail the restart: while no monitor is on it says he will appear when one wakes, and once no graphical session serves his display it says he will start at the next login, where an autostart entry runs `mimux-pet show`.
Earlier builds offered a second look through `--look`; the pet still accepts the flag and ignores it, so a pet such a build started restarts with its size.

## Menus

His menus are blocks of his own material: a warm dark face lit along its top edge, its far side and base in shade as his is, with choices as keys that press down in his clay.

Right-click Clawd or the usage widget for the same compact menu.
A strip along its top says how many sessions are asking and how many Clawd counted done, or that none are waiting, and each tracked account's usage as `93% wk | 41% 5h`, each percentage pink from 90%, or why it has none; a 5-hour window the service has not reported reads `–`.
While Clawd tracks several accounts each line is named, and the columns line up.
While any session waits on you, its rows come next, the same rows as [his card](#sessions-waiting-on-you), and choosing one opens that session in mimux-gui.
Below them come **Open Mimux**, **Settings…**, **Hide both**, the **Desktop pet** and **Usage widget** switches, each saying whether its window is shown or hidden, and **Quit Clawd**.

**Hide both** hides the pet and usage widget together. Restore them through mimux-gui’s Pet settings; `mimux-pet show` restores Clawd.
While only one is visible, **Hide both** hides that window too.
The switches show or hide each window independently: turn off **Desktop pet** to keep only usage on screen.
The widget keeps refreshing and can still be dragged or clicked to open mimux-gui.
Either window's menu can bring the other back.

Hover or use Up/Down and Enter to choose a row; Escape closes the menu, and closing it hands the keyboard back to the window that had it.
Clicking anywhere outside the menu or focusing another window closes it without acting on what was clicked.
Under GNOME on Wayland, a click on the bare desktop background reaches no X window and leaves the menu open, and the menu sees keys only when Mutter routes XWayland grabs to it (`xwayland-allow-grabs` with `ClawdDesk` in `xwayland-grab-access-rules` under `org.gnome.mutter.wayland`).

## Settings in mimux-gui

**Settings…** and `mimux-pet settings` open mimux-gui’s Settings tab.
Select **Pet** in its TUI picker to change Clawd’s visibility and size, set or pick his floor and walking range, and bring him back to the main screen.
The same section controls the usage widget’s visibility, look, size, 5-hour window, placement, and reset to its corner.
Left and Right adjust a choice; Enter applies an action such as picking a floor.
Changes apply to the running pet at once and persist across restarts.
The picker follows changes from the pet’s menus and reports when Clawd is not running.

Account visibility and mimux-gui’s sidebar choices live in the picker’s **Usage** section, which saves them whether or not Clawd runs.
Accounts and remote hosts are configured in Mimux’s `config.toml`.
Clawd has no separate settings window or tray icon.

The picker sends pet controls through `$XDG_RUNTIME_DIR/clawd-stage/desk.sock` and reads the current settings from `desk-settings.json` beside it.

## Usage widget

The usage widget is a flat, slightly see-through panel of Clawd's face with soft corners and a thin border.
It shows the weekly usage percentage of each tracked account and turns the meter or percentage pink once the percentage reads 90% or more.
Click the widget to open mimux-gui, using the same session priority as a click on Clawd.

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

Each tracked account has a choice in the Usage section of [mimux-gui's settings picker](gui/configuration.md#settings-picker), including when only one is tracked.
It offers these choices and saves them whether or not Clawd runs; a running Clawd takes them up within about a second.
These choices also control the native terminal’s Agents usage line and details, which an open sidebar redraws as soon as either saves them, and the usage strip of browsers connected to the server on the same machine, which follows them within a few seconds:

- **Show** keeps its row visible, with a compact `—` after its usage expires.
- **Hide** removes its row.
- **Only when current** shows its row only while the server has a current usage sample.

These choices survive restarts, and an account missing from the server's usage keeps its choice for when it returns. You can hide every account; while no account is eligible, the widget disappears and returns when one becomes eligible. Its **On screen** switch keeps your requested visibility, and mimux-gui’s settings remain available to restore it.
A widget that shows one of several accounts still names it.

## Size

Clawd's **Size** scales him and the menus immediately to **50**, **67**, **100**, **150**, **200**, or **300** percent; try 200 on a 4K display.
Every size keeps Clawd's art pixels whole, so the step below 100 is 67 rather than 75.
Below 100, only Clawd shrinks; the menus keep their 100 size so their text stays readable.
His size survives restarts in `desk-scale.json`, and a saved 400% size migrates to 300%.

## Sessions waiting on you

A session waits on you while its Claude Code asks a question, asks permission, or asks for input.
Clawd leads you to it in [mimux-gui](gui.md): opening a session runs `mimux-gui --port <port> open -- <session>`, with `--host <host>` before `--` for another host's session, on the port of the server Clawd follows, and mimux-gui shows that session in its main window, starting the window when none runs, or a session outside every project in its [quake window](gui/quake.md#needs-you-inbox).

Rest the pointer on Clawd for about 0.6 seconds while any session waits, and a card opens beside him in his menu's material.
It says how many sessions wait on you and lists each, the one waiting longest first: its session name, the project that owns it, and `on <host>` for another host's session.
A session outside every project shows only its name, and the card never shows what the session asks.
The card takes neither the pointer nor the keyboard from the window you work in.
It stays while the pointer is over Clawd or the card, and closes about 0.3 seconds after the pointer leaves both, once you click a row, or once nothing waits; click a row to open that session.
Dragging Clawd or opening his menu closes the card, and it opens again only after the pointer has left him.

A short click opens mimux-gui without picking Clawd up, moving him, or starting a drop animation.
It opens the longest-waiting session first, then a session counted done, then a session with a cooling cache.
With none of those, it opens or raises mimux-gui’s main window.
Holding briefly or moving beyond the drag threshold picks Clawd up; dragging and throwing still work.

A session belongs to the project Mimux's server gives it: the active project whose session name it is, or else the one whose session name it continues with `-` and a number.
Clawd reads the projects from the server, and again whenever the server reports they changed.

Clawd looks for `mimux-gui` on his `PATH`, then where `cargo install` puts it, in `$CARGO_HOME/bin` or else `~/.cargo/bin`.
The launch runs apart from Clawd, writes to `desk.log`, and keeps running after he quits, since it may become mimux-gui's window.
A click or a key that opens a session gives the launch an X startup notification ID ending in that input's time, which Clawd announces to the window manager and hands mimux-gui as `DESKTOP_STARTUP_ID`, so the desktop lets its window take the focus.

## Session activity

Clawd follows the Claude Code and Codex agents Mimux's server reports, on this machine and on the hosts it watches, as [mimux-gui's Agents panel](gui/agents.md#agents-panel) does; an agent appears once its session's hooks report to the server, and leaves when its session ends or its pane closes.
Answer questions and permissions in mimux-gui. Codex reports no prompt cache, so its sessions do not trigger a cache warning.
While the server is down, Clawd idles and the menu's status strip and the widget say so; he follows the server again as soon as it answers.

### While the server is down

While Clawd cannot reach Mimux's server, he idles trailing a cord from his back to an unplugged plug on the floor.
Clicking Clawd still opens mimux-gui, whose lost-server controls can restart the service.
The pet reconnects as soon as the server answers.

When an idle session's hour-long prompt cache holding more than 120k tokens of context is about to go cold, Clawd holds up an hourglass and points at it; while other sessions work he wears it over his act.
A waiting session outranks the warning, followed by completed sessions; otherwise a click opens a cooling session in mimux-gui.
Claude Code's status line reports when each session's cache goes cold, so a closed session never warns.

While a session thinks, three dots over Clawd's head fill and empty.
While its agents work, background agents included, he works at his computer as notes rise from his head, even after the session's own turn has ended, and its cache does not warn.

When a session finishes a turn while Clawd watches, a mint count on a dark backing off his top right counts it, so a session that finished while another still works stays noticeable after his celebration ends.
A turn you abort adds nothing, and a session whose subagents or background agents still work counts only once the last of them stops.
A session leaves the count once it takes another prompt, starts another turn, or closes.
The badge counts to nine, then shows a plus.
While no session asks, click Clawd to open the counted session in mimux-gui, which removes that session from the badge once its launch starts; agents counted in one Mimux session are one session to open.
With several sessions counted, each click opens one and leaves the others counted for the next click.

`mimux-pet sessions` opens mimux-gui, which owns the session overview and answers.

## Accounts and boxes

Clawd shows the Claude and Codex accounts Mimux's server reports: the accounts listed under `[[usage.accounts]]` in Mimux's `config.toml`, in their order, then each other home a session's status line reports, as [Claude and Codex usage](gui/agents.md#claude-and-codex-usage) describes.
Each account has its own visibility choice in mimux-gui’s Usage settings, including Codex.
A lone account goes unnamed on the widget.

The sessions on other hosts come from the hosts listed under `[remote]` in Mimux's `config.toml`, which the server watches, as [sessions on other hosts](connections.md#sessions-on-other-hosts) describes.
Another host’s sessions animate him and can warn of cooling caches; opening one forwards its host and session to mimux-gui.

No GNOME extension or desktop setting is installed or changed.

## Usage

The widget and menu show the usage Mimux's server reports for each account: both windows' shares and resets, or why an account has none.
The server takes it from its sessions' status lines, and fetches the listed accounts' usage itself, as [Claude and Codex usage](gui/agents.md#claude-and-codex-usage) describes; Clawd never reads a login or calls the usage service.
A window used past its limit shows as full; missing windows and elapsed reset windows show unavailable values instead of zero or old percentages.
Usage the server holds for too long without a new sample reads as `—`.

## Files

| Location | Holds |
| -- | -- |
| `$XDG_STATE_HOME/mimux-pet` (`~/.local/state/mimux-pet`) | Clawd's size, monitor, position, and walking bounds, the widget's placement, and account display choices |
| `$XDG_RUNTIME_DIR/clawd-stage` | The single-instance lock, control socket, published settings, and `desk.log` |

On its first start, when `$XDG_STATE_HOME/mimux-pet` does not exist yet, Clawd copies what the earlier `clawd-stage` binary saved in `$XDG_STATE_HOME/clawd-stage`, which stays in place; the settings picker makes the same copy before it first saves an account choice.
The runtime directory keeps the earlier name, so the earlier binary and `mimux-pet` share one lock and never run at once.
Clawd does not start without `XDG_RUNTIME_DIR`, since a shared temporary directory could hold another user's files under that name.
Diagnostics go to `desk.log`; a launch keeps the previous pet's log as `desk.log.1`.
