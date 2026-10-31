# Desktop pet work

[The user documentation](../pet.md) describes Clawd's behavior, menus, settings, and files.
`mimux-pet` builds only on Linux: [its manifest](../../crates/mimux-pet/Cargo.toml) declares every dependency under a Linux target, and [its entry point](../../crates/mimux-pet/src/main.rs) only reports the missing platform elsewhere.
It follows the local Mimux server through [its server link](../../crates/mimux-pet/src/server_link.rs), which streams `WatchAgents` and `WatchUsage`, lists projects through `ListProjects` whenever `WatchCatalogChanges` names them, and answers through `AnswerAgent`; [the session mapping](../../crates/mimux-pet/src/server_link/sessions.rs) turns agents into the reports Clawd, his menu, and his dashboard read, after [the MUX-0320 specification](../planning/specs/MUX-0320-pet-on-mimux.md#clawd), and into the sessions waiting on the owner, which [the project catalog](../../crates/mimux-pet/src/server_link/projects.rs) names by the server's own session ownership rule.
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
| `$XDG_STATE_HOME/mimux-pet` | [Saved state](../../crates/mimux-pet/src/desk/saved.rs) | A first start copies its saved files into a missing directory and leaves the old one for a rollback |
| `$XDG_RUNTIME_DIR/clawd-stage` | `RUNTIME_DIRECTORY_NAME` in [the desk](../../crates/mimux-pet/src/desk.rs) and [the launch](../../crates/mimux-pet/src/desk/launch.rs) | Shared unchanged |

A legacy pet uses the same runtime directory's lock, socket, and published files, so a legacy pet and `mimux-pet` share one single-instance lock and never run together, and [`mimux-pet restart`](../../crates/mimux-pet/src/desk/restart.rs) stops a legacy pet that holds it and starts its own image with that pet's arguments and environment.

## Shared usage account choices

The pet keeps account visibility in `accounts_shown` inside its existing `desk-usage.json`.
[The wire contract](../../crates/mimux-wire/src/usage_display.rs) owns Show, Hide, Only when current, and legacy decoding; [the native reader](../../crates/mimux-client/src/local_server/usage_display.rs) reads the same file for the GUI.
Widget placement, visibility, and window display remain pet settings.
The GUI reloads account choices during its periodic Agents refresh, including without new usage samples.
The reader uses legacy state only before the current state directory exists, matching the pet’s migration boundary.
