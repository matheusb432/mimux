# Desktop pet work

[The user documentation](../pet.md) describes Clawd's behavior, menus, settings, and files.
`mimux-pet` builds only on Linux: [its manifest](../../crates/mimux-pet/Cargo.toml) declares every dependency under a Linux target, and [its entry point](../../crates/mimux-pet/src/main.rs) only reports the missing platform elsewhere.
The [server link](../../crates/mimux-pet/src/server_link.rs) reaches the [local socket](backend.md#local-socket) of the instance the port precedence selects, streams agents and usage and refreshes projects on catalog changes.
[Session mapping](../../crates/mimux-pet/src/server_link/sessions.rs) supplies the reports Clawd animates and the waiting sessions his hover card and menu list.
The [click policy](../../crates/mimux-pet/src/desk/click.rs) chooses a waiting session, then a completed session, then a cooling session, or the GUI’s main window.
[GUI launch](../../crates/mimux-pet/src/desk/gui_launch.rs) owns executable discovery, detached launches, and the input’s startup notification.
The pet’s Sessions and Settings entry points forward into mimux-gui.

The GUI’s [Pet section](../../crates/mimux-cli/src/gui/ui/pet.rs) edits the running pet through the [shared client boundary](../../crates/mimux-client/src/local_server/pet_control.rs).
[The wire contract](../../crates/mimux-wire/src/pet.rs) owns its choices, requests, and published settings; the pet’s [control socket](../../crates/mimux-pet/src/desk/control.rs) receives and applies them.
Account visibility remains in the picker’s Usage section.

## Recipes

[The pet recipes](../../just/pet.justfile) own installation, update, and the desktop test procedure; list them with `just --list pet`.
`just pet install` installs `~/.local/bin/mimux-pet`, the path the desktop launcher runs.
`just pet update` installs it and runs `mimux-pet restart`, which does nothing while no pet runs, on this box only; on Linux, `just update` installs and restarts the pet here, and its other-box step covers the pet there.
[The restart](../../crates/mimux-pet/src/desk/restart.rs) succeeds with a one-line notice when the new build cannot show Clawd yet, so an update goes on: the pet reports to [its launch](../../crates/mimux-pet/src/desk/launch.rs) that it waits for a monitor or that no graphical session serves its display, and other startup failures still fail it.
While it waits, the pet writes its process ID to the monitor-wait file [the pet control client](../../crates/mimux-client/src/local_server/pet_control.rs) names, which the GUI settings picker reads.
The desktop tests stand for sleeping displays by turning off the private display's CRTCs, the circuits that drive its outputs; `XWayland` instead drops its outputs and shrinks the root window to nothing while every display sleeps, and [the window](../../crates/mimux-pet/src/desk/window.rs) reads either as no monitor on.
[The workspace manifest](../../Cargo.toml) gives the pet its own release optimization level, since it rasterises every frame on the CPU.

Unit tests run in `just test`.
Run `just pet desktop` for the ignored [desktop tests](../../crates/mimux-pet/tests/desktop.rs), which the recipe isolates on private Xvfb displays with disposable state in a bounded user scope under [the native platform rules](verification.md#native-platforms).
[The server fixture](../../crates/mimux-pet/tests/support/server.rs) supplies a real server, stub tmux, and reported agents/projects, and can restart its server to exercise reconnection.
Tests replace mimux-gui with a recording stand-in; the offline-startup test uses the real GUI on its private display and session bus.
The recipe owns fixture executable variables and process isolation.

The hidden `mimux-pet clip` command plays [a scripted scene](../../crates/mimux-pet/src/clip.rs) through the stage offscreen and writes one raw RGBA frame per pose to standard output, so a review or an audition sees Clawd as he ships without opening a window.
`--scene audition` plays the scene the art was auditioned with, and `--scene tour` plays every act in turn; `--marks <file>` writes the second each part starts at, as a JSON object keyed by the part's name.
Run it after changing an act or a drawing and look at the frames, since unit tests check what each act does, not how it looks.

[The stage's tests](../../crates/mimux-pet/src/stage/tests.rs) count the canvas changes of an idle and of a sleeping Clawd over a minute of poses; keep those counts low when adding idle behavior, as each change costs the X server a redraw.

## Directories

| Directory | Owner | Legacy `clawd-stage` binary |
| -- | -- | -- |
| `$XDG_STATE_HOME/mimux-pet` | [The shared state directory](../../crates/mimux-client/src/local_server/pet_state.rs), which [the pet's saved state](../../crates/mimux-pet/src/desk/saved.rs) and the settings picker use | A first start or first picker save copies its saved files into a missing directory and leaves the old one for a rollback |
| `$XDG_RUNTIME_DIR/clawd-stage` | `RUNTIME_DIRECTORY_NAME` in [the desk](../../crates/mimux-pet/src/desk.rs) and [the launch](../../crates/mimux-pet/src/desk/launch.rs) | Shared unchanged |

A legacy pet uses the same runtime directory's lock, socket, and published files, so a legacy pet and `mimux-pet` share one single-instance lock and never run together, and [`mimux-pet restart`](../../crates/mimux-pet/src/desk/restart.rs) stops a legacy pet that holds it and starts its own image with that pet's arguments and environment.

## Shared usage display choices

Account visibility lives in `accounts_shown`, mimux-gui's sidebar windows in `sidebar_windows`, and how much its Agents sidebar's rows show in `agent_rows`, inside the widget's `desk-usage.json`, the only saved authority for all three.
[The wire contract](../../crates/mimux-wire/src/usage_display.rs) owns the shared fields, Show, Hide, Only when current, the sidebar windows, the agent rows, and legacy decoding; a missing or invalid field takes its default without resetting the others.
[The server's follower](../../crates/mimux-server/src/usage_display.rs) rereads `accounts_shown` through [its adapter](../../crates/mimux-infra/src/usage_display.rs) and `WatchUsage` carries it, so the browser applies the same choice.
[The shared file boundary](../../crates/mimux-client/src/local_server/usage_display.rs) owns reading the choices for native surfaces and every write to the file: each writer copies the legacy state first, then takes the file's lock, rereads it, changes only its own fields, and replaces it whole, so no writer saves a stale copy of another's fields.
The pet saves its placement and appearance fields through it and keeps the shared fields; the settings picker’s [Usage section](../../crates/mimux-cli/src/gui/ui/usage.rs) saves one account's choice, the sidebar windows, or the agent rows whether or not the pet runs, and older pet binaries may drop fields they do not know; update the pet when adding a shared field.
The running pet rereads the choices on its loop, as [the desk](../../crates/mimux-pet/src/desk.rs) times it, and redraws the widget.
mimux-gui watches the file and redraws an open Agents sidebar when it changes, and still rereads it on its periodic redraw.
Readers use legacy state only before the current state directory exists, matching the migration boundary.
