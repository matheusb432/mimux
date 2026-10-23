# Ghostty GTK control integration

The managed desktop uses the upstream Ghostty renderer and a local GTK patch.
The build pins the source archive and checksum in
[the setup adapter](../crates/mimux-infra/src/ghostty/setup.rs) and pins Zig and the container base in
[the Dockerfile](../crates/mimux-infra/src/ghostty/setup/Dockerfile). This is a local integration;
it has not been submitted upstream.

Installed users run `mimux ghostty setup`; [the desktop guide](ghostty.md#setup-and-launch) covers prerequisites and configuration.
The patch, control modules, protocol, license, and Dockerfile ship inside the infrastructure crate and are embedded in the installed CLI.
Contributor command `just ghostty build` invokes the same setup command with installation, cache, and configuration paths under `.artifacts/ghostty/`.
Native build dependencies remain in the container.
The setup adapter stages the complete control module tree and includes every embedded asset in the bundle identity, so a module change selects a new bundle.
Its build arguments and container limits bound compiler concurrency, memory, and processes.
The renderer links the system fontconfig, FreeType, libpng, and zlib that GTK loads, and the patch hides the bundled HarfBuzz, which is newer than the system's.
The executable must export none of these libraries' symbols: the dynamic linker would bind part of GTK's calls to the bundled copy, and fontconfig's cache reference counts would then free fonts the renderer still reads.
The bundle includes the executable, themes, shell integration, and shared library.
The static HarfBuzz and ImGui archives consume FreeType's header paths; their Zig
modules link the shared library at the final link. Archiving the shared object
itself produces Zig's misleading `unexpected LLD stderr` failure diagnostic even
when the build exits successfully.

## Renderer boundary

The [GTK patch](../crates/mimux-infra/src/ghostty/setup/gtk.patch) calls only
[control.zig](../crates/mimux-infra/src/ghostty/setup/control.zig). That facade owns
the D-Bus registration, owner watch, shutdown state, and event translation. Keep
the callbacks there stable when changing the control implementation.

| Responsibility | Owner |
| -- | -- |
| Protocol version, GLib variant decoding, and bounded request allocation | [Protocol](../crates/mimux-infra/src/ghostty/setup/control/protocol.zig) |
| Request limits, duplicate keys, and active/departing capacity decisions, with no GTK or D-Bus dependencies | [Requests](../crates/mimux-infra/src/ghostty/setup/control/request.zig) |
| Native tab identity, keyed creation, title overrides, focus, ordering, and typed close events | [Tabs](../crates/mimux-infra/src/ghostty/setup/control/tabs.zig) |
| Worker shutdown ordering, retained tab references, and GTK-thread finalization | [Retirement](../crates/mimux-infra/src/ghostty/setup/control/retirement.zig) |
| Native window lookup and X11/Wayland activation tokens | [Window](../crates/mimux-infra/src/ghostty/setup/control/window.zig) |

Decode requests into bounded values before native mutations. Tab updates check
capacity from a plain identity snapshot, including surfaces still retiring, before
closing or creating pages. Native tab events carry a typed close reason; only the
facade translates it into a protocol string. These modules run on the GTK thread;
retirement polls worker exit flags without waiting for mailbox locks.

For a dedicated Mimux terminal, retain this renderer boundary: native widgets,
rendering, focus, and worker ownership belong here. Profile selection, persisted
tab intent, session creation, and target resolution belong in the shared server
and application operations described by [the architecture guide](agents/architecture.md).
The current D-Bus transport and picker command are integration adapters. Replacing
them does not require moving those product decisions into Zig. The current
last-tab callback still recognizes the picker's key and exit reason to preserve
window lifetime; a native picker can replace that presentation rule at the same
callback boundary.

## Control protocol

The managed process disables GTK animations before creating its window. In
[libadwaita's tab removal](https://github.com/GNOME/libadwaita/blob/1.5.0/src/adw-tab-box.c#L1946),
finishing a reorder can free a list link that the hover path then reads.
Replacing the picker with a session reorders tabs and closes the picker, exposing
this use-after-free. Immediate GTK transitions keep native mutations synchronous,
including user closures and child exits. Terminal shader animation is independent.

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
`Reload` applies only to the addressed instance. Initialized terminals receive the
new configuration immediately; unopened tabs read the current application
configuration when their terminal starts. They must not retain creation-time
appearance settings across a reload. The extension has no profile,
database, session, or network synchronization logic.

`MoveTab` sets native order without replacing surfaces or changing selection.
`UpdateTabs` applies a bounded batch of closures, keyed creations, and final key
order in one GTK dispatch. It validates the whole request before changing tabs;
repeating a completed batch preserves existing keys and native identities.
Departing tabs disappear while their terminal, renderer, and search workers finish
in the background. The extension removes these surfaces from application event
dispatch and retains their tab trees until their workers exit, then releases one
per timer tick on the GTK thread. Keeping the tree also preserves each surface's
signal owners. Finalization still joins the workers before freeing shared
resources. The renderer worker stays alive until terminal and search workers have
finished and its pending messages have been consumed. Late input, focus,
clipboard, and search callbacks ignore a surface once its shutdown starts.
An open inspector detaches before the workers are stopped.
The surface retains its GL context for deferred image-texture cleanup.
The extension bounds active and departing surfaces together; closing a full tab
set leaves room for its replacement. Both sets can temporarily retain terminal
state. Application shutdown drains any remaining surfaces. Tabs that require
close confirmation keep the normal shutdown path.
The companion computes the changes from saved intent, so the renderer does not
need profile or session ownership rules. Unlisted tabs, including the picker,
follow the ordered session tabs.
`SetTabTitle` overrides a tab's title, so titles the terminal program sets cannot
replace it; the companion composes it from the shared tab title setting.
The companion supplies `GHOSTTY_CONTROL_OWNER` with its session-bus name;
Ghostty quits when that owner disappears. Managed windows reject native splits
and detached windows so every tracked tab has one terminal surface.

The extension caps its tracked tabs and validates keys, titles, argument counts,
and argument bytes before creating a surface. It is disabled without the opt-in
environment variable.

The managed process preserves GDK debug diagnostics in `ghostty.log`, including the Wayland library's protocol failures.
GTK otherwise sends these diagnostics through debug logging, which release builds discard, leaving only the final display disconnect message.
This captures the compositor's error without enabling the full `WAYLAND_DEBUG` event trace.

The [desktop guide](ghostty.md) covers the companion and its settings.

## Verification

Follow the [native isolation boundary](agents/verification.md#native-platforms).

Run `just ghostty test-requests` for bounded request and batch-capacity decisions;
it uses setup's builder image and needs no GTK runtime, session bus, or display.
After changing the renderer or its build, run `just ghostty fmt-check` and
`just ghostty test BINARY` with the executable printed by the new setup build.
The [native regressions](../crates/mimux-infra/tests/ghostty_control.rs) require
Xvfb, dbus-daemon, xdotool, and xwd. They run the real renderer on private displays
and buses. Tab coverage repeatedly reorders and closes tabs with the pointer over
the tab bar, replays batches, selects remaining surfaces, and checks clean shutdown.
Request coverage checks malformed batches leave the inventory unchanged and
replayed creations keep their native identities.
Appearance coverage checks rendered shader replacement, removal, and stack order
in visible, hidden, unopened, and newly created tabs. Each terminal has a distinct
unshaded color, so capturing the previously selected tab cannot satisfy an assertion.
The host suite lists these tests as ignored because they require a separately built renderer.
Keep the pointer position in this regression: repeated creation and closure with
the pointer outside the tab bar does not exercise the failing libadwaita branch.

For Wayland minimize/restore failures, use GNOME Shell's headless mode with virtual monitors, a private session bus, and disposable XDG directories.
Confirm the shell's D-Bus owner is the spawned compositor before sending input through its remote-desktop interface.
Exercise the relevant dock shortcut, active terminal output, tab changes while hidden, and monitor transitions; a passing X11 tab test does not verify these paths.

Use a private D-Bus session and Xvfb with software rendering. Provide disposable
XDG directories, disable portal activation and cgroup integration in that test
environment, and opt out of normal Ghostty configuration. Native terminal surfaces
may initialize lazily, so select a tab before testing its child process.

Exercise tab creation, repeated creation with the same key, targeted closure,
keyboard closure, child exit, configuration reload, and application quit. Inspect
the corresponding native events and ensure ordinary Ghostty instances are isolated.
Check batch replay and verify that malformed or over-capacity batches leave the
tab inventory unchanged.
For profile-switch changes, compare overlapping and disjoint saved-tab sets, keep the picker selected, and check that shared tabs retain native identities and background tabs start only when selected.
Measure both unopened and previously selected tabs: initialized surfaces include
renderer, I/O worker, and child-process shutdown costs. Check terminal input and
tmux session survival after repeated switches, and reconnect after a server restart.
Measure through a subsequent control response so a delayed GTK stall after the tab list changes is included.
The native shutdown regression keeps a child alive after hangup and checks control
responses, appearance reload, and a rendered replacement before that child exits.
It checks focus and rendering again after the child exits to catch delayed cleanup stalls.
Use [desktop verification](ghostty.md#verification) for setup and synchronization checks.
