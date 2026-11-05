# Desktop pet work

[The user documentation](../pet.md) describes Clawd's behavior, menus, settings, and files.
`mimux-pet` builds only on Linux: [its manifest](../../crates/mimux-pet/Cargo.toml) declares every dependency under a Linux target, and [its entry point](../../crates/mimux-pet/src/main.rs) only reports the missing platform elsewhere.
It follows the local Mimux server through [its server link](../../crates/mimux-pet/src/server_link.rs), which streams `WatchAgents` and `WatchUsage`, lists projects through `ListProjects` whenever `WatchCatalogChanges` names them, and answers through `AnswerAgent`; [the session mapping](../../crates/mimux-pet/src/server_link/sessions.rs) turns agents into the reports Clawd, his menu, and his dashboard read, after the MUX-0320 specification's Clawd section, in that pwf task's docs, and into the sessions waiting on the owner, which [the project catalog](../../crates/mimux-pet/src/server_link/projects.rs) names by the server's own session ownership rule.
The desk, the dashboard, the answer panel, and the settings window each keep a link of their own.
The desk opens a session in mimux-gui through [its launch](../../crates/mimux-pet/src/desk/gui_launch.rs), which owns how it finds mimux-gui and the command it runs, with the startup notification [the startup module](../../crates/mimux-pet/src/desk/startup.rs) composes.
The dashboard asks the desk to open one through [the control socket](../../crates/mimux-pet/src/desk/control.rs), with the X server's time [its panel window](../../crates/mimux-pet/src/panel_window/hints.rs) reads at the click.
[The lost-server strip](../../crates/mimux-pet/src/lost_server.rs) heads the dashboard and the answer panel while their link has lost the server, and starts the service through mimux-native-service as `mimux up` does.

## Recipes

[The pet recipes](../../just/pet.justfile) own installation, update, and the desktop test procedure; list them with `just --list pet`.
`just pet install` installs `~/.local/bin/mimux-pet`, the path the desktop launcher runs.
`just pet update` installs it and runs `mimux-pet restart`, which does nothing while no pet runs, on this box only; on Linux, `just update` installs and restarts the pet here, and its Gus step covers the pet there.
[The workspace manifest](../../Cargo.toml) gives the pet its own release optimization level, since it rasterises every frame on the CPU.

Unit tests run in `just test`.
[The desktop tests](../../crates/mimux-pet/tests/desktop.rs) each start their own Xvfb display, xdotool input, and private dbus-daemon, and are ignored outside `just pet desktop`, which runs them in a bounded user scope under the [native platform rules](verification.md#native-platforms).
They never use the live `DISPLAY` or `WAYLAND_DISPLAY`; never run the pet, its panels, or `mimux-pet restart` against the live session without permission.
Each desktop test also starts its own Mimux server from `MIMUX_TEST_SERVER`, which `just pet desktop` builds, with a stub tmux whose panes run Claude Code, and reports agents and adds projects to it as the hooks and the clients would, through [the server fixture](../../crates/mimux-pet/tests/support/server.rs).
The pet runs the executable `MIMUX_TEST_GUI` names in place of mimux-gui; each desktop test points it at a stand-in that records its arguments and `DESKTOP_STARTUP_ID`, and can keep running as a launch that becomes mimux-gui's window does, so no test starts mimux-gui.
Each desktop test's pet also finds a `systemctl` stand-in first on its `PATH`, which records its calls and reports the Mimux service registered and stopped, so Start server never reaches the user's service manager; the server fixture stops its server with SIGTERM, as the service manager does, and restarts it on its port.

## Directories

| Directory | Owner | Legacy `clawd-stage` binary |
| -- | -- | -- |
| `$XDG_STATE_HOME/mimux-pet` | [The shared state directory](../../crates/mimux-client/src/local_server/pet_state.rs), which [the pet's saved state](../../crates/mimux-pet/src/desk/saved.rs) and the settings picker use | A first start or first picker save copies its saved files into a missing directory and leaves the old one for a rollback |
| `$XDG_RUNTIME_DIR/clawd-stage` | `RUNTIME_DIRECTORY_NAME` in [the desk](../../crates/mimux-pet/src/desk.rs) and [the launch](../../crates/mimux-pet/src/desk/launch.rs) | Shared unchanged |

A legacy pet uses the same runtime directory's lock, socket, and published files, so a legacy pet and `mimux-pet` share one single-instance lock and never run together, and [`mimux-pet restart`](../../crates/mimux-pet/src/desk/restart.rs) stops a legacy pet that holds it and starts its own image with that pet's arguments and environment.

## Shared usage display choices

Account visibility lives in `accounts_shown` and mimux-gui's sidebar windows in `sidebar_windows`, inside the widget's `desk-usage.json`, the only saved authority for both.
[The wire contract](../../crates/mimux-wire/src/usage_display.rs) owns the shared fields, Show, Hide, Only when current, the sidebar windows, and legacy decoding; a missing or invalid field takes its default without resetting the others.
[The shared file boundary](../../crates/mimux-client/src/local_server/usage_display.rs) owns reading the choices and every write to the file: each writer copies the legacy state first, then takes the file's lock, rereads it, changes only its own fields, and replaces it whole, so no writer saves a stale copy of another's fields.
The pet saves its placement and appearance fields through it and keeps the shared fields; its settings window asks for one account's choice at a time, and the settings picker's [Usage section](../../crates/mimux-cli/src/ghostty/ui/usage.rs) saves one account's choice or the sidebar windows whether or not the pet runs.
The running pet rereads the choices on its loop, as [the desk](../../crates/mimux-pet/src/desk.rs) times it, and republishes them for its settings window.
mimux-gui watches the file and redraws an open Agents sidebar when it changes, and still rereads it on its periodic redraw.
Readers use legacy state only before the current state directory exists, matching the migration boundary.
