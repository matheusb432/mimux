# Ghostty GTK control integration

The managed desktop uses the upstream Ghostty renderer and a local GTK patch.
The build pins the source archive and checksum in
[the setup adapter](../crates/mimux-infra/src/ghostty/setup.rs) and pins Zig and the container base in
[the Dockerfile](../crates/mimux-infra/src/ghostty/setup/Dockerfile). This is a local integration;
it has not been submitted upstream.

Installed users run `mimux ghostty setup`; [the desktop guide](ghostty.md#setup-and-launch) covers prerequisites and configuration.
The patch, protocol, license, and Dockerfile ship inside the infrastructure crate and are embedded in the installed CLI.
Contributor command `just ghostty build` invokes the same setup command with installation, cache, and configuration paths under `.artifacts/ghostty/`.
Native build dependencies remain in the container.
The renderer links the system fontconfig, FreeType, libpng, and zlib that GTK loads, and the patch hides the bundled HarfBuzz, which is newer than the system's.
The executable must export none of these libraries' symbols: the dynamic linker would bind part of GTK's calls to the bundled copy, and fontconfig's cache reference counts would then free fonts the renderer still reads.
The bundle includes the executable, themes, shell integration, and shared library.

## Control protocol

Set `GHOSTTY_CONTROL=1` and configure a unique `class` and
`gtk-single-instance = true` in the last configuration file Ghostty loads, because
files loaded through `config-file` override command-line flags. Use `command` for the initial
command: Ghostty's `-e` flag overrides single-instance mode and prevents the
application from claiming its well-known D-Bus name. Set
`quit-after-last-window-closed = false`: controller tabs start their terminals when
first shown, and Ghostty otherwise quits once its last started terminal closes, even
while unopened tabs remain. The companion quits the renderer when its window closes.

[The interface](../crates/mimux-infra/src/ghostty/setup/control.xml) is exported on the instance's
session-bus name at `/io/github/mimux/Ghostty`. `ListTabs` returns protocol version
and tab identity, caller key, and title. The companion refuses a renderer with
another [protocol version](../crates/mimux-infra/src/ghostty/control.rs) and asks
for `mimux ghostty setup`, which rebuilds the renderer when the integration changes. Identifiers last for the process lifetime;
keys make `CreateTab` idempotent. Commands use an argument vector without shell
expansion. Background creation preserves the selected page throughout insertion, so it does not initialize a hidden terminal surface or briefly steal focus.

`TabClosed` distinguishes `user`, `controller`, and `process`. `WindowClosing`
precedes application/window teardown; teardown does not emit user tab closures.
`NewTabRequested` delegates the ordinary new-tab action to the companion.
Closing the final tab keeps the window alive and requests a replacement picker,
so GTK's last-window teardown cannot swallow its `TabClosed` event. The exception
is a final picker whose process exits, which closes the window like a final shell.
`Present` raises the window on its selected tab; a non-empty activation token
lets the compositor give it focus.
`Reload` applies only to the addressed instance. The extension has no profile,
database, session, or network synchronization logic.

`MoveTab` sets native order without replacing surfaces or changing selection.
`SetTabTitle` overrides a tab's title, so titles the terminal program sets cannot
replace it; the companion composes it from the shared tab title setting.
The companion supplies `GHOSTTY_CONTROL_OWNER` with its session-bus name;
Ghostty quits when that owner disappears. Managed windows reject native splits
and detached windows so every tracked tab has one terminal surface.

The extension caps its tracked tabs and validates keys, titles, argument counts,
and argument bytes before creating a surface. It is disabled without the opt-in
environment variable.

The [desktop guide](ghostty.md) covers the companion and its settings.

## Verification

Use a private D-Bus session and Xvfb with software rendering. Provide disposable
XDG directories, disable portal activation and cgroup integration in that test
environment, and opt out of normal Ghostty configuration. Native terminal surfaces
may initialize lazily, so select a tab before testing its child process.

Exercise tab creation, repeated creation with the same key, targeted closure,
keyboard closure, child exit, configuration reload, and application quit. Inspect
the corresponding native events and ensure ordinary Ghostty instances are isolated.
For profile-switch changes, compare overlapping and disjoint saved-tab sets, keep the picker selected, and check that shared tabs retain native identities and background tabs start only when selected.
Measure through a subsequent control response so a delayed GTK stall after the tab list changes is included.
Use [desktop verification](ghostty.md#verification) for setup and synchronization checks.
