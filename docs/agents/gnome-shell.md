# GNOME Shell extension

Mimux Shell, the extension in [`gnome-shell/mimux-shell@mimux.github.io`](../../gnome-shell/mimux-shell@mimux.github.io), docks, shows, and hides the quake window.
[The GUI guide](../gui.md#mimux-shell) owns its user-facing behavior and setup.

## Boundary

The extension executes; the quake decides.
mimux-gui owns the placement, motion timings, autohide delay, size memory, and pin in [the dock](../../crates/mimux-gui/src/quake/dock.rs), so changing them needs `just update` rather than a re-login.
The extension keeps only what needs the shell: shortcuts, which must work while no quake runs, window adoption, geometry, motion, focus tracking, window flags, and launching.

- [`extension.js`](../../gnome-shell/mimux-shell@mimux.github.io/extension.js) wires shortcuts, windows, bus names, and `Shell1`.
- [`quake.js`](../../gnome-shell/mimux-shell@mimux.github.io/quake.js) drives one quake's window; [`quake-link.js`](../../gnome-shell/mimux-shell@mimux.github.io/quake-link.js) is its `Quake1` client; [`monitors.js`](../../gnome-shell/mimux-shell@mimux.github.io/monitors.js) maps monitors to connectors through Mutter's DisplayConfig, which GI lacks on GNOME 46.
- [`policy/`](../../gnome-shell/mimux-shell@mimux.github.io/policy) holds every decision as pure modules without `gi://` imports, tested by [`bun test`](../../gnome-shell/tests). Put a new decision there rather than in the executors.

quake-terminal is GPL-3.0-or-later and Mimux is MIT: take behavior from it, not code.

## Contract

The quake serves `io.github.mimux.Quake1` on its `GApplication` name at its object path, from [the dock bus](../../crates/mimux-gui/src/quake/dock_bus.rs); the extension serves `io.github.mimux.Shell1` on GNOME Shell's connection at `/io/github/mimux/Shell`, from `extension.js`.
Those two files hold the interface descriptions and [the dock](../../crates/mimux-gui/src/quake/dock.rs) the `Placement` keys; change them together with [the stand-in quake](../../gnome-shell/harness/stand-in-quake.js).

- `just update` replaces the quake while GNOME Shell keeps the extension it loaded until the next login, so both sides tolerate the other's age: add keys and methods rather than changing them, remove a method only when an older caller handles its failure as the newer side behaves, read missing keys as defaults, and ignore unknown ones. Bump `DOCK_CONTRACT_VERSION` and the extension's `CONTRACT_VERSION` together only for a change an older peer cannot ignore.
- The quake presents itself when no `Shell1` answers, so it works without the extension.
- The extension docks a window only once the quake's `WindowPath` names it, which keeps the recovery window and dialogs undocked; it keeps a candidate transparent while it waits, so the quake reports its window before presenting it.
- Build every D-Bus argument tuple with `glib::Variant::tuple_from_iter` when it holds a `Variant`: a Rust tuple boxes it as `v`, which callers reject.

## Verification

`just fmt`, `just check`, and `just test` run `bun fmt`, `oxlint`, and the policy tests with the Rust gates; bun and oxlint come from the boxes' global tools.
[The quake dock tests](../../crates/mimux-gui-tests/tests/quake_dock.rs) call `Quake1` on a private session bus.

After changing the executors, the contract, or the harness, run `just gui shell-check`.
It runs [the check extension](../../gnome-shell/harness/mimux-shell-check@mimux.github.io/extension.js) beside Mimux Shell in a private headless GNOME Shell inside a bounded user scope, once on X11 over Xvfb and once on Wayland, against [the stand-in quake](../../gnome-shell/harness/stand-in-quake.js) and the built mimux-gui's recovery window, and writes results, logs, and screenshots into `.artifacts/shell-check/<mode>/`.
Under software rendering GNOME Shell turns animations off, which the checks undo, and a private display's frame clock runs a slide in a few milliseconds, so a check that needs a slide mid-flight slows it with `slow_down_factor`.
A nested shell cannot stand in for Wayland from GNOME 49 on; the headless shell can.

## Install and GNOME upgrades

`just gui shell-install`, which `just update` runs on each box, copies the extension into `~/.local/share/gnome-shell/extensions/`, compiles its schema, and stamps a `mimux-build` hash into its metadata, which `Shell1.Build` reports, so the recipe can say when GNOME Shell still runs an older build.
Enabling it, disabling quake-terminal, and changing either's settings on a box need the owner's permission at the time.

`metadata.json` lists the GNOME Shell versions `just gui shell-check` passed on.
Before adding one, check these known changes:

- GNOME 47 removes `Clutter.Color`, and GNOME 49 `Meta.Rectangle`; the extension passes plain rectangles.
- GNOME 48 moves `get_window_actors` to `global.compositor`; the extension does not call it.
- GNOME 49 changes the maximize API, which `unmaximize` in `quake.js` detects, and adds Mutter's own way to keep a window out of window lists; `hideFromWindowLists` in `quake.js` overrides `skip_taskbar` in JavaScript, which only GNOME Shell 46 to 48 read.
- GNOME 49 turns X11 sessions off by default and GNOME 50 removes them; the Wayland checks cover what remains.
