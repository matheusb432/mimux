# GNOME Shell extension

Mimux Shell, the extension in [`gnome-shell/mimux-shell@mimux.github.io`](../../gnome-shell/mimux-shell@mimux.github.io), docks, shows, and hides the quake window, shows the agents in its needs-you inbox in the top bar and notifications, starts the Ask window minimized at login and keeps it out of the window lists while minimized, and places mimux-gui's copies on the clipboard.
[The GUI guide](../gui/quake.md#mimux-shell) owns its user-facing behavior and setup.

## Boundary

The extension executes; the quake decides.
mimux-gui owns the placement, motion timings, autohide delay, size memory, and pin in [the dock](../../crates/mimux-gui/src/quake/dock.rs), so changing them needs `just update` rather than a re-login.
The extension keeps only what needs the shell: shortcuts, which must work while no quake runs, window adoption, geometry, motion, focus tracking, window flags, and launching.

- [`extension.js`](../../gnome-shell/mimux-shell@mimux.github.io/extension.js) wires shortcuts, windows, bus names, and `Shell1`.
- [`attention.js`](../../gnome-shell/mimux-shell@mimux.github.io/attention.js) shows the default quake's `Attention` as the top bar's button and notifications, whose source is the extension since GNOME drops those of an application without a desktop entry. GNOME Shell offers no hook for a notification's right-click, so it finds the banner and notification-list views GNOME builds for each of its notifications through the signals they connect on it, and takes their secondary-button clicks; a GNOME release that builds them otherwise loses only the right-click.
- [`quake.js`](../../gnome-shell/mimux-shell@mimux.github.io/quake.js) drives one quake's window; [`quake-link.js`](../../gnome-shell/mimux-shell@mimux.github.io/quake-link.js) is its `Quake1` client; [`ask.js`](../../gnome-shell/mimux-shell@mimux.github.io/ask.js) lists the Ask windows only while they show and raises one that asks; [`monitors.js`](../../gnome-shell/mimux-shell@mimux.github.io/monitors.js) maps monitors to connectors through Mutter's DisplayConfig, which GI lacks on GNOME 46.
- [`policy/`](../../gnome-shell/mimux-shell@mimux.github.io/policy) holds every decision as pure modules without `gi://` imports, tested by [`bun test`](../../gnome-shell/tests). Put a new decision there rather than in the executors.

quake-terminal is GPL-3.0-or-later and Mimux is MIT: take behavior from it, not code.

## Contract

The quake serves `io.github.mimux.Quake1` on its `GApplication` name at its object path, from [the dock bus](../../crates/mimux-gui/src/quake/dock_bus.rs); the extension serves `io.github.mimux.Shell1` on GNOME Shell's connection at `/io/github/mimux/Shell`, from `extension.js`.
Those two files hold the interface descriptions and [the dock](../../crates/mimux-gui/src/quake/dock.rs) the `Placement` keys; change them together with [the stand-in quake](../../gnome-shell/harness/stand-in-quake.js).

- `just update` replaces the quake while GNOME Shell keeps the extension it loaded until the next login, so both sides tolerate the other's age: add keys and methods rather than changing them, remove a method only when an older caller handles its failure as the newer side behaves, read missing keys as defaults, and ignore unknown ones. Bump `DOCK_CONTRACT_VERSION` and the extension's `CONTRACT_VERSION` together only for a change an older peer cannot ignore.
- The quake presents itself when no `Shell1` answers, so it works without the extension, and says what it lacks as [the quake's guide](../gui/quake.md#without-mimux-shell) describes; to learn whether the extension runs, the quake after it first shows itself, and the quake or Ask window after a failed `Show`, read `Shell1`'s properties with `GetAll`, so keep `Shell1` serving them.
- `Shell1.Show` given an Ask window's `application-id` raises and focuses that window, which [the Ask window](../../crates/mimux-gui/src/session_window/lifecycle.rs) asks for whenever it shows after mapping, since GNOME raises no window for its own request without an activation token. An extension that predates this, or one with no such window, fails the call, and the window presents itself.
- The extension docks a window only once the quake's `WindowPath` names it, which keeps dialogs undocked; it keeps a candidate transparent while it waits, so the quake reports its window before presenting it.
- Build every D-Bus argument tuple with `glib::Variant::tuple_from_iter` when it holds a `Variant`: a Rust tuple boxes it as `v`, which callers reject.
- `Quake1.Attention` lists the agents in the quake's inbox, and `AnswerAgent` and `ShowAgent` act on one by its `id`; [the quake's attention module](../../crates/mimux-gui/src/quake/attention.rs) owns the keys. An answer names the `revision` of the wait it answers, so the quake refuses one meant for an earlier wait, and an answer the entry does not list. An entry's `answer-typed` marks a wait whose answer was typed into its still open dialog: the extension then offers only Open for it, updating a notification it posted before in place, without a new banner, and reads a quake that predates the key as having typed none. `ShowAgent` only selects the session; the extension then shows the quake, and with a quake that predates it, shows it as the waiting-agent shortcut does. To open an entry in the session window instead, the extension launches `mimux-gui open` with the entry's `session` and `host` from the command line of the session window's launcher entry on the quake's port, with an activation token from GNOME Shell so the window comes forward, and shows the quake while that entry is missing. A refusal fails the call naming why, which the extension shows as a notification. `Attention`'s `available` is false while the quake cannot say what waits, as without its server; the extension then leaves its notifications as they are, as it does while the quake is absent, and reads a quake that predates the key as available. A quake that predates `Attention` shows nothing waiting.
- `Shell1.AttentionQuake` names the application id of the quake whose `Attention` the extension shows, the default quake's, or is empty while none is installed; the extension announces it as it enables, when the default quake changes, and empty as it disables. [The quake's desk presence](../../crates/mimux-gui/src/quake/desk_presence.rs) reports the desk only while it names that quake, so the server holds pushes only while the desktop can alert; an extension that predates the property reads as naming none.
- `Shell1.Copy` sets the clipboard or primary selection as GNOME Shell, which Mutter's focus and input-serial rules for a Wayland client's own copy do not limit; [the copy policy](../../gnome-shell/mimux-shell@mimux.github.io/policy/copy.js) reads its options. [mimux-gui's desktop clipboard](../../crates/mimux-gui/src/desktop_clipboard.rs) calls it for every copy and copies through GTK when it fails, as with an extension that predates it.

## Verification

`just fmt`, `just check`, and `just test` run `bun fmt`, `oxlint`, and the policy tests with the Rust gates; bun and oxlint come from the boxes' global tools.
[The quake dock tests](../../crates/mimux-gui-tests/tests/quake_dock.rs) call `Quake1` on a private session bus.

After changing the executors, the contract, or the harness, run `just gui shell-check`.
[The harness](../../gnome-shell/harness/run.sh) runs [the check extension](../../gnome-shell/harness/mimux-shell-check@mimux.github.io/extension.js) beside Mimux Shell in the private headless GNOME Shell that [the session runner](../../gnome-shell/harness/session.sh) starts on Wayland inside a bounded user scope, against [the stand-in quake](../../gnome-shell/harness/stand-in-quake.js), which also plays the quake's `Attention` for the top bar's and notifications' checks, a stand-in session window that [another window](../../gnome-shell/harness/other-window.js) plays, recording each launch's arguments and activation token, the built mimux-gui's quake, started without a server and opening a local shell, and its `dev-terminal`'s copies, which [a program](../../gnome-shell/harness/copy-program.sh) makes while another window has focus and after another application copied, and its scrolling under a wheel's whole and fractional notches and a touchpad, counted in the wheel reports [another program](../../gnome-shell/harness/scroll-program.sh) receives, and writes results, logs, and screenshots into `.artifacts/shell-check/`.
[A second run](../../gnome-shell/harness/monitor-off.sh) plugs the session's monitor in through [a virtual monitor process](../../gnome-shell/harness/virtual-monitor.js), ends it as a monitor switched off disconnects, and checks that the stand-in quake relaunches hidden and takes show and hide requests with no monitor, then shows once the monitor is back.
Under software rendering GNOME Shell turns animations off, which the checks undo, and a private display's frame clock runs a slide in a few milliseconds, so a check that needs a slide mid-flight slows it with `slow_down_factor`.
A nested shell cannot stand in for Wayland from GNOME 49 on; the headless shell can.

## Install and GNOME upgrades

`just gui shell-install`, which `just install` runs where GNOME Shell is installed or when named, copies the extension into `~/.local/share/gnome-shell/extensions/`, compiles its schema, and stamps a `mimux-build` hash into its metadata, which `Shell1.Build` reports, so the recipe can say when GNOME Shell still runs an older build.
Enabling it, disabling quake-terminal, and changing either's settings on a box need the owner's permission at the time.

`metadata.json` lists the GNOME Shell versions `just gui shell-check` passed on.
Before adding one, check these known changes:

- GNOME 47 removes `Clutter.Color`, and GNOME 49 `Meta.Rectangle`; the extension passes plain rectangles.
- GNOME 48 moves `get_window_actors` to `global.compositor`; the extension does not call it.
- GNOME 49 changes the maximize API, which `unmaximize` in `quake.js` detects, and adds Mutter's own way to keep a window out of window lists, which also refuses to minimize such a window; [`window-lists.js`](../../gnome-shell/mimux-shell@mimux.github.io/window-lists.js) uses it where it exists, lists the window again for each minimize, and otherwise overrides `skip_taskbar` in JavaScript, which only GNOME Shell 46 to 48 read.
- GNOME 49 turns X11 sessions off by default and GNOME 50 removes them, and GNOME 51's `gnome-shell` has no `--x11` option; the checks run on Wayland only.
- GNOME 51 learns a Wayland window's class before its GTK object path, so `considerWindow` in `quake.js` also adopts a candidate when its path arrives; the stand-in quake presents its window after naming it, as mimux-gui does, so the checks keep that order.
- Mutter aborts GNOME Shell, rather than throwing, when asked for the work area of a monitor index it does not have, as `-1` from a window or pointer on no monitor, or any index while every monitor sleeps; `quake.js` passes each index through `usableMonitor` in [the placement policy](../../gnome-shell/mimux-shell@mimux.github.io/policy/placement.js) and leaves the quake undocked while none is usable.
- GNOME 51 moves the one-monitor OSD to `osdWindowManager.showOne` and drops `Clutter.get_default_backend` for `global.stage.context.get_backend()`.
- GNOME 51 can crash while it shuts down; [the session runner](../../gnome-shell/harness/session.sh) runs a copy of `gnome-shell` outside the packaged directories, so Apport ignores a crash of the private shell instead of reporting it on the live display.
