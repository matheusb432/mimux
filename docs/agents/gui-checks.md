# mimux-gui checks

These checks follow the isolation rules of [native verification](verification.md#native-platforms).
[The GUI guide](../gui.md) owns the behavior they check.

## Integration tests

[The GUI integration tests](../../crates/mimux-gui-tests/tests) drive the desktop task and a headless window shell against a real server with a stub multiplexer executable.

- [Quake](../../crates/mimux-gui-tests/tests/quake) covers sessions, inbox answers, peeks and jumps, waking an unreachable host, and startup without a server alongside a local shell.
- [Catalog changes](../../crates/mimux-gui-tests/tests/catalog_changes.rs) checks that both windows follow profile and project edits from other clients.
- [Catalog editor](../../crates/mimux-gui-tests/tests/catalog_editor.rs) covers editing, creating, and deleting profiles and projects, including opening the editor from a tab menu or palette row.
- [Ask](../../crates/mimux-gui-tests/tests/ask.rs) covers starting, reusing, and ending conversations, context pointers, the Ask home and overrides, failed launches and summons, invalid models or settings overrides, server restart, and failed reconnection.
- [Task picker](../../crates/mimux-gui-tests/tests/task_picker.rs) covers task listings, which command and tab each Enter shortcut uses, busy tabs, pwf failures, remembered options, and New task drafts, adds, retries, and adds that finish after the picker closes.
- [Agents](../../crates/mimux-gui-tests/tests/agents.rs) covers sidebar rows, answers, closing and reopening threads, and opening tabs, including through `mimux-gui open` and in the quake for sessions outside projects. It also checks usage, waiting-agent tab marks, and the tab menu's pin and Show in Agents panel actions.
- [Uploads](../../crates/mimux-gui-tests/tests/uploads.rs) checks dropping and picking files for project uploads and pasting the resulting paths.
- [Git window](../../crates/mimux-gui-tests/tests/git_window.rs) checks that the client reaches the git module on the server's local socket.

[The summon context's tests](../../crates/mimux-gui/src/summon_context.rs) cover what the session and quake windows publish for the Ask window, and [the tab menu's tests](../../crates/mimux-gui/src/window_shell/tab_menu/tests.rs) what each item runs, on a headless window shell.
[The quake dock tests](../../crates/mimux-gui-tests/tests/quake_dock.rs) call the dock interface on a private session bus, as Mimux Shell does. They use a stand-in GNOME screen saver to test desk presence.

`just gui shell-check` exercises [Mimux Shell](../gui/quake.md#mimux-shell), a quake started without a server, its local shell, and terminal copying and scrolling in a private headless GNOME Shell.

The Ask toggle checks which window has focus and can minimize Ask. This requires a display and a session bus that the Ask integration tests do not open. `just gui ask-chrome` captures the header bar over invented text and shows its conversation startup message in a private headless GNOME Shell.

## Private GNOME Shell

Prefix `just gui scale-check`, `just gui gtk-tests` or `just gui frame-budget` with `MIMUX_GUI_SOFTWARE_RENDERING=1` to check [software rendering](../gui/configuration.md#software-rendering) while GNOME Shell keeps its own driver.
Check for memory textures in the scale report and llvmpipe in the frame budget report. GTK test binaries bypass application startup, so [the recipe](../../just/gui.justfile) supplies their renderer settings.

mimux-gui's scenes, GTK tests, and Mimux Shell checks run on Wayland in the private GNOME Shell that [the session runner](../../gnome-shell/harness/session.sh) starts headless in a bounded user scope, with a disposable `HOME`, a private session bus, an empty private system bus in place of the real one, and one virtual monitor at a whole or fractional scale, which `--scale` sets from the scales Mutter offers for the monitor's size; reproduce Wayland window lifecycle failures there.
[Its extension](../../gnome-shell/harness/mimux-session@mimux.github.io/extension.js) gives the seat a keyboard and a pointer, without which Mutter focuses no new window, serves a screenshot of the monitor with the focused window's place, and records a watched process's window's frames and types on its keyboard for [the hardware bench](verification.md#benchmarks); the runner turns the hot corner off and centers new windows.
By default its windows render with the box's GPU drivers, as the user's session does, and read GNOME's default settings, such as its 11-point interface font.
This setup measures rendering costs without using the live display. `GDK_DEBUG=frames` prints frame timings, and the runner's `--monitor` accepts a refresh rate, such as `2560x1440@144`. See [GPU-heavy checks](verification.md#gpu-heavy-checks) for when to use one.
Scenes that drag or type [emulate input](../../crates/mimux-gui/src/dev_input.rs) through libei on Mutter's remote desktop: a Wayland window cannot learn its place on the monitor, so the scene first finds its window under the monitor's middle, then aims at points on its window.

## Scenes and the renderer oracle

`just oracle references` captures the [oracle fixtures](../../crates/mimux-terminal-oracle/fixtures/manifest.toml) against the Ghostty version its runner requires; `just oracle compare` renders them through Mimux and reports pixel differences with diff images.
[The oracle recipe](../../just/oracle.justfile) owns the display, bus, scope limits, and software GL both sides draw with, and the hardware bench's session; [the oracle crate](../../crates/mimux-terminal-oracle/src/lib.rs) owns the capture procedure, tolerances, and artifact paths.
Renderer changes finish with `just oracle compare`; inspect a new or changed reference image before trusting it.
Shader fixtures list invented `.glsl` files beside the manifest; `just oracle references` prints what Ghostty logged about them, since Ghostty draws a fixture whose shader it rejects without any shader.
`just gui agents-preview` draws [invented Agents sidebar scenes](../../crates/mimux-gui/src/dev_agents.rs) in the private GNOME Shell at scale 2 into `.artifacts/agents-sidebar/`; inspect them after sidebar visual changes.
[Scene definitions](../../crates/mimux-gui/src/invocation.rs) cover zones, thread actions, host outages, compact rows, timers, restart failures, and the quake's [needs-you strip and sheet](../../crates/mimux-gui/src/dev_agents/inbox.rs) at the widths [the `agents-preview` recipe](../../just/gui.justfile) gives them; inspect those after inbox visual changes.
The `session-window` scene draws the column in [the session window's own frame and features](../../crates/mimux-gui/src/session_window/chrome_preview.rs) below its top bar, where the other scenes compose their own; inspect it after changing how the window places the column or its top bar.
`just gui branches-preview` draws [the Branches panel over invented projects](../../crates/mimux-gui/src/dev_agents/branches.rs) in the private GNOME Shell at scale 2 into `.artifacts/branches-sidebar/`, or the directory it is given: the panel alone at the slot's opening width, with Push all asking to confirm, and in the session window's own frame beside the open Agents column; inspect them after Branches panel visual changes.
The `arrival` scene moves rows between sections, changes agent requests, and resizes, closes, and reopens [the session window's Agents sidebar](../../crates/mimux-gui/src/agents_column.rs). [Its layout check](../../crates/mimux-gui/src/dev_agents/layout_check.rs) fails if a row or section extends past its bounds. Extend the scene when a sidebar change can alter row height.
The `glass-` scenes draw over an animated terminal shader; use `mimux-gui dev-agents --help` for glass tuning and custom shader arguments.

After changing how [the Agents column](../../crates/mimux-gui/src/agents_column.rs) resizes or how terminal frames follow the window's geometry, run `just gui agents-drag`. It is a [GPU-heavy check](verification.md#gpu-heavy-checks).

1. The check [drags the column's edge](../../crates/mimux-gui/src/dev_agents/glass/drag.rs) with emulated input in the private GNOME Shell.
2. It fades the column's glass out and in, then narrows and widens the window one step per frame.
3. It pauses until [the geometry wait](../../crates/mimux-gui/src/render_thread/geometry_wait.rs) would wait again, then resizes once more.

The check fails if a drawn frame's edge strays from the pointer, if the grid reflows other than once at the end of the drag, or if the geometry wait violates [its guarantees](../../crates/mimux-gui/src/dev_agents/glass/drag/wait_promises.rs), even under load. It logs frames that lagged behind the window after a wait timed out or was skipped, along with the delay, the render thread's wait for CPU time, and the load average.

[`mimux-gui dev-record`](../../crates/mimux-gui/src/dev_record.rs) records `drag.webm` through Mutter's screencast and the session runner's `--media` PipeWire instance. Its session manager opens no devices.
The video, frame log, and final picture go into `.artifacts/agents-sidebar-resize/`. The frame rate and paint times reflect the headless compositor's frame callbacks and the box's GPU.

After changing how [the shader animation](../../crates/mimux-gui/src/shader_animation.rs) paces the render thread for `custom-shader-fps`, run `just gui shader-pacing`. It is a [GPU-heavy check](verification.md#gpu-heavy-checks).

[The pacing check](../../crates/mimux-gui/src/dev_pacing.rs) runs an animated shader with a `custom-shader-fps` target at 60 Hz and 144 Hz in the private GNOME Shell. At each refresh rate it runs with and without a spinner that keeps the window's frame clock painting on every refresh. The check counts presentations that contain a new terminal frame. It fails if their rate or median spacing misses the expected value for that refresh rate. The refresh rate affects the pacing target, so the 144 Hz runs are part of the check. Each run writes its log to `.artifacts/shader-pacing/`.

`just gui git-window` runs [the git window's scene](../../crates/mimux-gui/src/git_window/scene.rs) in the private GNOME Shell at scale 2, against an isolated server with invented projects. `gtl diff` requests the window through [the harness script](../../gnome-shell/harness/git-window.sh).

The recipe saves a screenshot of each flow, the clipboard text from copying every row, and the text of selections made with the pointer. It writes to `.artifacts/git-window/scene/` or the supplied directory. The check fails if a step never completes, a copied long line is truncated, or selected text differs from the corresponding characters in the full source. Inspect the output after git window changes.

`just gui frame-budget` measures how much time the terminal uses on the GTK main thread and how long it draws on the render thread. It uses a release build in the private GNOME Shell. [The frame budget scene](../../crates/mimux-gui/src/dev_agents/glass/frame_budget.rs) maximizes the panel scenes' window under each [load](../../crates/mimux-gui/src/invocation.rs) (`FrameLoad`), with [a dot circling](../../crates/mimux-gui/src/dev_agents/glass/frame_budget/turning_dot.rs) over the terminal's corner. [A frame probe](../../crates/mimux-gui/src/frame_probe.rs) on the terminal canvas records when each snapshot takes a frame on the main thread, each render-thread draw stage, and each frame-clock cycle and presentation.

[The report](../../crates/mimux-gui/src/dev_agents/glass/frame_budget/report.rs) includes the following measurements.

- Main-thread time per frame and render-thread time per draw, broken down by stage.
- GPU time by stage, custom shader pass, held shader output copy, and glass blur step.
- Missed refreshes and what delayed each late frame.
- The number of snapshots that show a terminal frame behind the window geometry, and the maximum lag in snapshots. [The geometry wait](../../crates/mimux-gui/src/render_thread/geometry_wait.rs) allows this lag under heavy load.

The recipe writes logs, reports, and a table of runs to `.artifacts/frame-budget/` or the supplied directory. `mimux-gui dev-frame-budget --stall-ms` blocks the main thread once per second to check that the report counts the missed refreshes.

During the same recording, the scene reads [each DRM client's GPU time](../../crates/mimux-gui/src/dev_agents/glass/frame_budget/gpu.rs) from `fdinfo`, separately for the render thread, GTK renderer, and the compositor the window uses. NVIDIA's driver may omit engine time. The scene also samples the clock on an Intel GPU.

- `--custom-shader` and `--custom-shader-fps` measure a shader stack in place of the load's shader.
- `--type-interval-ms` types through the harness and [tracks each key to the screen](../../crates/mimux-gui/src/dev_agents/glass/frame_budget/input_latency.rs). The match is exact only under the idle, shader, and glass loads. Other loads can produce terminal output between a key and its echo. Under the glass load, the palette receives keys while open.
- `MIMUX_FRAME_BUDGET_LOADS` selects loads, `MIMUX_FRAME_BUDGET_ARGUMENTS` adds arguments to each run, and `MIMUX_FRAME_BUDGET_ENVIRONMENT` sets variables for the window, such as `GSK_RENDERER=vulkan`. See [the recipe](../../just/gui.justfile).

Run this [GPU-heavy check](verification.md#gpu-heavy-checks) after changes to terminal drawing, custom shader passes, or glass blur on [the render thread](../../crates/mimux-gui/src/render_thread.rs), to how [the terminal canvas](../../crates/mimux-gui/src/terminal_canvas.rs) takes frames on the main thread, or to how frames reach GTK. Use the loads and monitors affected by the change and compare runs on the same box.

`just gui ask-chrome` draws [the Ask window's header bar](../../crates/mimux-gui/src/dev_ask.rs) over invented conversation text, including the conversation startup message. It runs in the private GNOME Shell at scale 2 and writes to `.artifacts/ask-chrome/` or the supplied directory. Inspect the output after changes to the Ask window's header.

`just gui task-picker` draws [the task picker with invented pwf tasks](../../crates/mimux-gui/src/dev_task_picker.rs) over invented tabs and terminal text. A headless window shell supplies the picker state. The recipe renders one scene per state in the private GNOME Shell at scale 2. It covers marked tasks hidden by a search, group marking that skips a task an agent is running, a failed task read, a card too narrow for the preview, a window shorter than the card, and the New task row. The New task scene returns invented tasks for drafts and adds. Inspect the screenshots after task picker visual changes. They go into `.artifacts/task-picker/` or the supplied directory.

`just gui tab-menu` opens [the tab menu on invented tabs](../../crates/mimux-gui/src/dev_tab_menu.rs) in the private GNOME Shell at scale 2. It saves one screenshot per tab state, including the Kill confirmation and a quake too short for its menu. The output goes into `.artifacts/tab-menu/` or the supplied directory. Inspect the screenshots after tab menu visual changes.

- `quake-list` scenes show [the quake's session list](../../crates/mimux-gui/src/quake_overlay.rs) with and without a Kill confirmation. Inspect them after quake list visual changes.
- `host-unavailable` and `host-went-to-sleep` show [the status card](../../crates/mimux-gui/src/surface_status.rs) over an unreachable host's tab. The first shows sleep or shutdown inferred by the server. The second shows sleep announced by the host. Inspect them after changing the tab cards.
- `host-away` scenes use a headless window shell to show [a window whose host is asleep or off](../../crates/mimux-gui/src/dev_tab_menu/host_away.rs). They capture the host chip in the tab row, the palette it opens, one of the host's tabs with its card, and the quake's list. `host-woken` shows the row once the host answers. Inspect them after changing where the window puts tabs from sleeping or powered-off hosts.
- `host-away-lost-card` and `host-away-paused-card` show Wake on the cards of two tabs. One lost its stream when the host went to sleep. The other was hidden and waits when shown while its host sleeps. `host-away-quake-hosts`, `host-away-session-rows`, and `host-away-waker` also cover the quake's Hosts page, the new-session offer in the palette, and the card that names another host that can wake it. Inspect these scenes after changing where the window offers Wake.

`just gui panels` draws [the session window over the glass scenes' terminal](../../crates/mimux-gui/src/dev_agents/glass/panels.rs). The terminal shows text below a tmux-style status line on its first row. The top bar blurs the terminal beneath it.

- With no panel open, screenshots with and without a shader show whether the top bar obscures the status line.
- The answers scene shows the header controls for [visiting waiting agents](../gui/agents.md#return-to-work).
- The recipe captures each [overlay panel](../gui/panels.md#panels), including the Appearance panel's choice list. Screenshots of a panel entirely over the terminal show whether text can be read through its blur.
- The Appearance panel's [shader strip](../gui/configuration.md#appearance-panel) uses an invented catalog and shaders. The shader workshop renders their pictures.
- The active tab shows its scratch companion to capture the terminal's [scratch frame](../gui/tabs.md).
- The recipe captures [the session palette, its Profiles page, and the task picker](../../crates/mimux-gui/src/dev_agents/glass/cards.rs) over the same terminal with and without a shader. It then runs the tab menu scenes.

The output goes into `.artifacts/panels/` or the supplied directory. Inspect it after changes to the top bar, panels, palette, task picker, or [glass light](../gui/panels.md#glass-light).

`just gui catalog-editor` draws [each catalog editor state](../../crates/mimux-gui/src/dev_agents/glass/catalog_editor.rs) over the same terminal, with and without a shader. A headless window shell supplies the state from invented profiles and projects. The recipe runs at scale 2, or scale 1 with `MIMUX_SCENE_SCALE=1`, and writes to `.artifacts/catalog-editor/` or the supplied directory. Use `MIMUX_CATALOG_EDITOR_STATES` to select states. Inspect the screenshots after changes to [the card](../../crates/mimux-gui/src/catalog_editor_view.rs) or the look widgets.

`just gui panels`, `catalog-editor`, `tab-menu`, `task-picker`, and `ask-chrome` pass arguments after the output directory to each scene.

`mimux-gui dev-agents`, `dev-tab-menu`, `dev-task-picker`, and `dev-ask` accept `--glass-light` for the window's usual lighting, one of [the audition's presets](../../crates/mimux-gui/src/dev_glass_light.rs), or `off`. For example, `just gui panels .artifacts/<topic>/bold --glass-light bold` renders the bold preset into its own directory.

The scenes use the owner's GNOME button layout, with minimize, maximize, and close in the header bars. The private GNOME Shell defaults to close alone.

[The shared scene runner](../../crates/mimux-gui/src/dev_scene.rs) takes each screenshot just after the window paints. The `glass-` scenes and panel captures disable GTK animations so even a slow private display captures the fully open sidebar or panel. `mimux-gui dev-agents --stylesheet` applies the audition's stylesheet over the window's own.
[Scene recipes](../../just/gui.justfile) that write several pictures also tile them in capture order into contact sheets of up to six. They save `contact-sheet-1.png` and subsequent sheets in the output directory and print their paths last. For recipes that draw at scale 2, use `MIMUX_SCENE_SCALE=1` to keep the same logical monitor size and render a quarter as many pixels when the check can use scale 1.
Use `--tab-glow` to compare [named styles for the active tab's glow](../../crates/mimux-gui/src/dev_tab_glow.rs), including `off`. The option works in the `panel-` scenes of `mimux-gui dev-agents` and in `dev-tab-menu` and `dev-task-picker`.

`just gui tab-glow` uses `dev-record` to record [the tab glow scene](../../crates/mimux-gui/src/dev_tab_glow.rs) in the private GNOME Shell at scale 2.

1. With GTK animations enabled, the session window uses the glass scenes' terminal and selects project tabs in turn, then a tab outside every project.
2. The session window goes into the background behind another window, then returns to the foreground.
3. A quake window shows a project tab and the tab outside every project.

The recipe writes the video and screenshots of each glow after its animation settles to `.artifacts/tab-glow/` or the supplied directory. It passes extra arguments such as `--tab-glow bold` to the scene. Recording the animated scene at scale 2 makes it a [GPU-heavy check](verification.md#gpu-heavy-checks). Watch the recording after changing [the active tab's glow](../../crates/mimux-gui/src/tab_row/tab_glow.rs).

After changing how tabs drag or share the row's width, run `just gui tab-drag`: it [drags invented tabs](../../crates/mimux-gui/src/dev_tab_drag.rs) with emulated input in the private GNOME Shell, within a run, as a run, and with Esc, then closes a tab that is not shown with the close button it shows while hovered, moves the pointer off the row, and clicks another tab that is not shown. It fails when a drop leaves another order than the drag asked for, when a drag selects a tab, when the hovered tab shows no close button or its click selects the tab, when the next tab does not slide into the closed tab's place, when the tabs do not fill the row once the pointer leaves, or when a click on a tab that is not shown does not select it, and writes the window mid-drag in each mode, after each drop, and before and after the tabs widen into `.artifacts/tab-drag/`, or the directory it is given.
[Glass strip and pane tests](../../crates/mimux-terminal-oracle/tests/glass_strip.rs), several panes in one frame included, verify the affected pixels on a headless context, and [frame destination tests](../../crates/mimux-terminal-oracle/tests/frame_destination.rs) verify that a frame drawn through an sRGB view of its texture, as the render thread draws, stores the same bytes as one drawn into the texture itself; the oracle also covers ordinary frames.
`just gui scale-check` draws [invented terminal text](../../crates/mimux-gui/src/dev_scale_check.rs) in the private GNOME Shell at 100%, 125%, 150%, and 200%, inside GTK's title bar and shadow at 125% and 150%, and at 125% switched to 150% with the window open, and fails unless each screenshot of the terminal matches the frame it rendered offscreen and handed GTK, which a frame GTK resamples does not; it writes each run's screen, frame, and differences into `.artifacts/scale-check/`, or the directory it is given, and names the kind of texture each frame reached GTK as. `MIMUX_GUI_FRAME_HANDOFF=readback just gui scale-check` checks the frames [the render thread](../../crates/mimux-gui/src/render_thread.rs) reads back into memory, which reach GTK when the driver cannot export them as DMABUFs or GTK cannot take those. `mimux-gui dev-scale-check --output <dir>` also runs in a Hyprland session, screenshotting with grim; there it opens its window on that session's display, and Hyprland draws its pointer into the screenshot, so hide it first with `cursor.invisible`, which `hyprctl reload` undoes. Run it after changing [the terminal canvas](../../crates/mimux-gui/src/terminal_canvas.rs), how it sizes its frames, or the scale conversions in [the surface layout](../../crates/mimux-gui/src/surface_layout.rs).
`just gui shell-check` drives Mimux Shell and mimux-gui's copies and scrolling in the private GNOME Shell, as [the extension's guide](gnome-shell.md#verification) describes; run it after changing how mimux-gui copies or scrolls.
`just gui gtk-tests` runs mimux-gui's tests marked `#[ignore = "requires GTK on a private display"]`, which `just test` skips, such as [the Agents sidebar's](../../crates/mimux-gui/src/agents_panel/tests.rs), each in its own process, since GTK refuses a second thread's initialization, in one private GNOME Shell; mark a new test that needs GTK the same way, and run the recipe after changing a widget such a test covers.

## Renderer tests

[Renderer font tests](../../crates/mimux-terminal-renderer/tests/system_fonts.rs) use the host's fontconfig configuration and packaged fonts, skipping with a message when a font is missing; their Ghostty reference values record how they were measured.
[Sprite tests](../../crates/mimux-terminal-renderer/src/sprite/tests.rs) own fixture sizes and edge tolerances against [Ghostty reference images](../../crates/mimux-terminal-renderer/testdata/ghostty-sprites/PROVENANCE).
