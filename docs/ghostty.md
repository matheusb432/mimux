# Ghostty desktop

The Linux desktop opens project terminals in native Ghostty tabs. Its profile
selection is local to the desktop. Opening or closing a saved project tab still
updates every client whose profile contains that project.

## Installation feature

The `ghostty` Cargo feature is enabled by default in both `mimux` and `mimux-cli`.
To install from this checkout without the desktop command, companion, or picker dependencies:

```sh
cargo install --path crates/mimux --locked --no-default-features
```

`just update --no-default-features` forwards the same option when rebuilding and installing from the checkout. `just update` then installs the same commit on gus through `loom box update`; `--force` also replaces a Gus build with commits this checkout lacks.
Add `--features ghostty` to enable the desktop explicitly when defaults are disabled.
`mimux terminal attach` remains available with the feature disabled.

## Setup and launch

Install the dedicated renderer through the installed CLI:

```sh
mimux ghostty setup
mimux ghostty open
```

Setup supports Linux x86_64 and requires Docker with an accessible daemon, Curl, Git, Tar, and GNU coreutils.
It downloads checksum-pinned Ghostty source and builds it in Docker using the patch embedded in Mimux.
It needs no repository checkout, Rust toolchain, Just, or running Mimux server.
Launching the desktop requires a running local server using the tmux terminal lifecycle.

Setup installs a versioned bundle under the local user data directory and saves its executable as `ghostty.binary` in Mimux's configuration.
It uses the user cache directory for source and build artifacts.
Use `mimux ghostty setup --directory PATH --cache-dir PATH` to override those directories.
Repeated setup reuses a complete matching bundle.
Failed builds leave the configured renderer intact; earlier versions remain available after upgrades.
The [setup adapter](../crates/mimux-infra/src/ghostty/setup.rs) owns the build pins, bundle identity, and time limits.

The renderer must be a separate build because the tab-control extension changes Ghostty itself.
Its configuration is an isolated copy of your ordinary Ghostty configuration: the first setup for a port copies Ghostty's configuration directory, normally `~/.config/ghostty`, so the desktop starts with your fonts, theme, shaders, keybindings, and window settings.
Later changes to your ordinary Ghostty configuration do not reach the desktop.
Pass `--reimport` to replace the copy, `--import-from DIRECTORY` to copy another directory, or `--no-import` to keep the current one.
Importing requires the port's desktop to be stopped and clears appearance choices made in the picker.
Without an import, the desktop uses Ghostty's defaults.
The [import adapter](../crates/mimux-infra/src/ghostty/config_import.rs) owns the copy limits.

Setup and the first launch register the port's desktop with the application launcher
under `$XDG_DATA_HOME/applications`, using the window's app id as the entry name, so
the window shows the Mimux logo and the dock tracks it as one pinnable app. The entry
runs the launching executable with the same Mimux configuration and port. A running
desktop refreshes a changed entry only after its window closes: GNOME Shell keeps an
open window bound to the entry it loaded, so a rewrite while the window is open would
separate the window from its pinned launcher.

`mimux ghostty open` starts the desktop in the background and returns once the
desktop answers control requests, so closing the launching terminal leaves it
running. Startup failures print and exit like other commands; afterwards the
desktop writes diagnostics to `ghostty/<port>/companion.log` beside the Mimux
configuration, and the renderer writes `ghostty.log` there. Each launch keeps the
previous launch's logs with a `.1` suffix.
The [launcher](../crates/mimux-cli/src/ghostty/open.rs) owns the startup time limit.

Use `--port` for another local server and `--profile NAME` to select a desktop
profile on launch. The desktop remembers its selection; its first launch uses
the server's active profile. Data handoff between machines keeps each machine's
active profile and desktop selections. Launching again raises the existing window on its
current tab. When a launcher passes an activation token, the window takes focus;
without one, the shell may only mark it as needing attention.

Run `mimux ghostty stop` to close the managed desktop for the selected port.
It waits for shutdown and succeeds when no desktop is running, reporting that
instead of a stop. Saved tabs, tmux sessions, and the Mimux server remain
available. Use `--port` when targeting another local desktop.

## Executable configuration

On Linux, Mimux reads `$XDG_CONFIG_HOME/mimux/config.toml`, normally `~/.config/mimux/config.toml`.
Set `MIMUX_CONFIG` to select a different configuration file.
To use an existing compatible bundle, configure its executable:

```toml
[ghostty]
binary = "/path/to/mimux-ghostty/bin/ghostty"
```

The executable precedence is `--binary`, `MIMUX_GHOSTTY_BINARY`, `ghostty.binary`, then `$XDG_DATA_HOME/mimux/ghostty/bin/ghostty`.
Relative paths in `ghostty.binary` resolve beside the configuration file; flag and environment paths resolve from the working directory.
Use literal paths; TOML values do not expand shell variables or `~`.
The [CLI resolver](../crates/mimux-cli/src/ghostty/binary.rs) owns executable selection.
`mimux data export` omits `ghostty.binary`, and `mimux data import` keeps the receiving
machine's value, so each machine launches its own renderer.

The ordinary Ghostty executable lacks Mimux's required tab-control interface.
Pointing the setting at an ordinary system Ghostty installation does not enable synchronization.
See [the GTK integration](ghostty-control.md) for the control protocol and contributor build commands.

## Profiles, sessions, and settings

A Ratatui picker opens on demand: Ghostty's new-tab button and shortcut add it as
a tab, and `mimux ghostty settings` opens it in another terminal. The desktop starts
on the picker and replaces it with the profile's saved tabs once they are restored;
with no saved tabs, the picker stays. Opening a session from the picker replaces the
picker tab with the session. When no session tab remains, the picker takes its place,
so the window stays open; quitting that last picker closes the desktop.

The picker opens on Sessions with its search focused. Each project lists its
main session, its running numbered sessions such as `mimux-4`, and the
lowest free number, which Enter starts. Type part of a session's
name, or of its project's name, and press Enter to open the highlighted result;
an exact name always ranks first, as the [shared search](../crates/mimux-models/src/terminal_catalog/search.rs)
ranks it for mimux-gui too. The highlighted row shows what Enter does:
switch to an open tab, attach a running session, or start one that is not
running. Active projects outside the desktop profile follow its members, dimmed
and marked `outside profile`; they remain searchable. Enter adds their project
to the profile and opens the chosen session. Ctrl+K kills the highlighted running session after a confirmation;
Delete closes its tab and keeps the session. Esc closes the confirmation, then
clears the search, then quits.

In Sessions, typed characters and Backspace edit the search, so only keys with
Ctrl or Alt, arrows, and other named keys run commands there. Moving up from the
first row selects the tab row, where Left and Right switch between Sessions,
Profiles, and Appearance and Down returns to the section. Tab and Shift+Tab
switch sections anywhere; in Profiles and Appearance, 1, 2, and 3 do too.
Space activates the highlighted profile and returns to its sessions; Enter opens
its project editor. Footer actions respond to clicks, a click on the selected row
performs its Enter action, the row's ✕ closes a tab, and the mouse wheel moves the selection.
Clickable controls have a subtle background highlight on hover. Section tabs
include their gaps and underline in the clickable area.

Profile changes keep the current native tabs until the new profile's saved tabs arrive.
The companion switches subscriptions on its existing streaming connection and
notifies the picker when its state changes, so completed work appears immediately.
Sessions shared by both profiles retain their terminals and scrollback; only sessions entering or leaving the profile create or close native tabs.
Native tab changes and ordering run as one batch.
GTK interface transitions complete immediately to avoid a libadwaita crash when
closing a tab during reordering. Custom terminal shader animation keeps its setting.
Background tabs initialize their terminal surface with the current appearance when
first selected, and the picker keeps focus while the tabs change.

Enter, P, Right, or a click on `projects ›` opens the highlighted profile's projects.
The profile's `Space use` label also activates it with a click.
The editor lists the profile's projects in order, then the active projects
outside it; typing filters both by name, ID, or path. Enter or the row's + and ✕
adds or removes the highlighted project, and Shift+Up and Shift+Down reorder it.
Ctrl+S saves the membership for every client, as the PWA's project manager does,
and the desktop's sessions follow. Esc clears the filter, then closes the editor
and discards unsaved changes. A save fails when another client changed the
profile's projects after the editor read them; saving again replaces that change.

When the desktop is not running, the picker offers to open it and connects once
the desktop answers, including a desktop started elsewhere.
Search, navigation, and resizing remain available while a request is pending.
Changes run one at a time; quitting waits for a change already being applied.

Appearance includes font, size, theme, padding, opacity, a GLSL shader stack,
shader animation, and the tab title. Each value comes from the imported Ghostty configuration until you change
it. Arrow keys or the row's ◀ and ▶ preview changes after a short debounce;
Backspace or a click on `custom ↺` returns a value to the Ghostty configuration.
Ctrl+S saves; R reverts. Closing the picker reverts
unsaved changes, and an interrupted picker's preview expires. Opacity changes can
require restarting the desktop, depending on the compositor.

Tab title chooses what session tabs show: the session name, the title of the
program the session displays, or both as `session | title`. A program without a
title is named after its process, such as `zsh`. Titles follow the program as it
sets them, so a title spinner animates. Unlike the other Appearance rows, Tab
title applies immediately and has no draft. It is the server's shared terminal
tab title setting, so the PWA's System settings and
`mimux settings terminal-tab-title` change it too.

Enter or an arrow on Shaders opens the stack editor. Left and Right move between
roles, Up and Down browse the role's shaders, and Space selects one. Trail,
landscape, typing, and cursor roles hold one shader each and preview the
highlighted shader live; overlays compose and apply once selected. A cursor
preview moves the terminal cursor so cursor shaders have motion to draw. Selecting
a shader saves the stack immediately; Enter and Esc return to Appearance and keep
the selected stack. Browsing previews do not change the selection. The selected
stack replaces the imported one, and other appearance changes keep their drafts.

Shader files come from the ordinary Ghostty shader directory; the desktop only
reads them. Set `ghostty.shader_catalog` in Mimux's `config.toml` to a catalog
that assigns each file a role and description; a relative path resolves beside
the configuration file. Without a catalog, every shader is an overlay. [The
catalog parser](../crates/mimux-cli/src/ghostty/ui/shaders.rs) owns the format.

The `[ghostty.settings.keys]` table in Mimux's `config.toml` rebinds picker keys.
Each entry names a picker command and replaces its default keys with one key or a
list, such as `save = ["ctrl+s", "f2"]`; an empty list unbinds the command.
[The keymap](../crates/mimux-cli/src/ghostty/ui/keymap.rs) owns command names,
default keys, and key syntax. The picker refuses to start when one key reaches
two commands on the same screen. Ctrl+C always quits.

Desktop settings, the imported configuration, and the generated renderer configuration
live beside the Mimux configuration under `ghostty/<port>/`. The renderer's
configuration home holds the import beside links to the rest of your configuration
directory, so GTK styling, fontconfig, and desktop settings still apply. The renderer loads the
import as its default configuration, then the generated file with picker choices
and the settings the desktop requires. A file included by an included file loads
after the generated file and can override it. Appearance reloads address only
this instance. `mimux ghostty status` reports the running desktop's state as JSON.

## Remote hosts

The desktop opens tmux sessions on the hosts configured as described in
[Sessions on other hosts](connections.md#sessions-on-other-hosts); a desktop
and the phone share those tabs through the profile's saved tabs.

The [server](../crates/mimux-server/src/remote_hosts.rs) lists each host's default
tmux server over SSH, without prompting for credentials, and shares its
observations with the desktop through the [remote host stream](../crates/mimux-wire/proto/mimux/v1/remote_hosts_stream.proto).
It owns polling, retry backoff, and refresh spacing. Opening the picker with
Ghostty's new-tab button or shortcut, or refreshing a picker, requests a fresh
listing of every host; updates arrive as each host answers. A failed listing
retains the last successful session names for display and reports their host as
offline. A host without a tmux server has no sessions. Sessions
whose names follow a project's session grammar appear under that project after
this machine's sessions, labelled with their host, such as `notebook: alpha-2`;
search also matches host names. A host shows only sessions it runs and saved
tabs, not sessions it could start. Instead, each project ends with one `+` row
offering a session on a configured host: its main session unless that host runs
it or has its tab, and otherwise its lowest free numbered session. With more
than one host, the row reads `+ ◀ notebook ▶ alpha-2`; Left and Right, or the
row's arrows, move it between hosts, and the picker remembers the choice for
the project. A search shows the chosen host's offer when it matches, and
otherwise the closest matching one. Opening a session that the host's listing
shows missing asks the server to start it there; on a host that stopped
answering, the offer shows `◌ offline` and Enter reports the SSH error instead.
Killing a session asks the server to end it there.

Opening a remote row creates its own tab running
`ssh -t <host> tmux attach-session -t =<session>` through `mimux ghostty
remote-attach`, so this machine runs no tmux client for it. The tab's title
names the host and follows no program title. Remote tabs are saved with the
profile's other tabs, after the project's tabs on this machine, and appear
while their host is configured.

When a host stops answering, its rows show `◌ offline`, the picker's status
line shows the SSH error for a selected row, and its tab titles end in
`(offline)`. A tab whose connection drops stays open, reports the
disconnection, and reattaches after a short backoff once the host answers
again; Enter retries at once and Ctrl+C closes the tab. Detaching from tmux, or
the session ending, closes the tab and keeps it in Sessions, as Ctrl+] does for
this machine's tabs. Each tab's `ssh` opens its own connection instead of
sharing one through `ControlMaster`: a shared connection outlives an `ssh`
killed abruptly, and Tailscale SSH then leaves the remote tmux client attached.
SSH keepalives detect a vanished host within about a minute; host listings may
share a connection, which uses the options of the client that started it.

## Terminal lifecycle

Closing a native session tab removes its shared saved-tab intent and detaches
the terminal. Closing the last session tab leaves the picker in its place. Closing the window,
quitting, switching profiles, or losing a
connection preserves saved tabs and tmux sessions. Reconnect reads a fresh
snapshot before accepting further tab changes. A renderer process failure or
Ctrl+] detaches while retaining intent; open the session in the picker to attach
again. When a session tab's tmux session is missing or has ended, Enter creates
it in its project and attaches. A numbered session's tab closes on every client
once its session ends; the project's main session keeps its tab. Killing a
session from the picker deletes its tmux session and closes its saved tab on
every client.

`mimux terminal attach <session>` exposes the same authenticated terminal stream
in an existing Linux terminal. It forwards input, output, and resize events;
Ctrl+] detaches and restores the calling terminal's settings.
Detach and process signals close the transport before exit so the server releases
the attachment without waiting for its idle timeout.

Mimux sets the attached tmux window's size policy to `smallest`. When phone and
desktop share that window, its application fits the smaller attached client;
the desktop regains space when the phone stops showing the session, such as
when it suspends, switches tabs, or leaves the terminal, and the phone's size
returns when it shows the session again. Input focus does not change the shared
geometry. This is a window option, not a global tmux configuration
change. See [tmux's window-size documentation](https://man.openbsd.org/tmux#window-size).

This version supports one managed Linux window per local server port and one
terminal per tab. Native splits, detached windows, remote desktop pairing, and
direct-shell fan-out are outside this version. Native focus is local and does
not change the phone's active tab.

## Verification

Application, server, API, and native adapter tests run through `just test`.
With `dbus-daemon` and `stty` available, run `just test -p mimux-cli --test ghostty_picker --run-ignored all` to check input, resize, and shutdown during delayed desktop replies in a private PTY and D-Bus session.
Build the pinned renderer with `just ghostty build` and use an isolated server from `just up` to inspect native tab creation, closure, profile selection, terminal input, and synchronization with the phone.
Use disposable application settings and tmux sessions for these runtime checks.
See [GTK integration verification](ghostty-control.md#verification) for the native control boundary.
