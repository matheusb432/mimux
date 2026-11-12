# Verification

[The root instructions](../../AGENTS.md#verification) own the required finishing gates.
[Justfile](../../justfile) and its [modules](../../just) own recipes; discover them with `just --list` and `just --list <module>`.
Other checkouts may run the same gates concurrently; stop your run through its own process or job rather than broad command-line matching such as `pkill -f`.
Within one checkout, stop an earlier run, including one a tool timeout left running, before starting another: tests execute the binaries Cargo copies into `target/debug`, and a later build rewriting them fails those tests with "Text file busy".

## Test targets

`just test` runs Nextest, whose [configuration](../../.config/nextest.toml) starts integration targets first, since their tests start servers and wait on real timers, and ends a test that outlasts its slow timeout, so a hung test fails the run instead of stalling it.
Each crate builds its `tests/` files as one `integration` target whose `main.rs`, such as [the server's](../../crates/mimux-server/tests/main.rs), declares every file as a module, so a dependency change links one test binary per crate.
Declare a new file there, select one with `just test -p <crate> --test integration <file>::`, and name a test by its module path when a fixture reruns its own binary.
Keep the browser's tests in its binary's modules, as [the PWA asset tests](../../crates/mimux-browser/src/pwa_assets.rs) are: an integration target there makes Cargo also build the host binary, which no test runs and which compiles for longer than any other unit.
Size fixtures to the behavior under test rather than to production scale, such as a small edge bound for image downscaling.

## Application and server changes

Test pure decisions beside their application operation and persistence, protocol, or process behavior at its owning integration boundary.
[Server tests](../../crates/mimux-server/tests) drive the built executable through [the isolated command builder](../../crates/mimux-server/tests/support/mod.rs), which builds the child environment from scratch so no server reaches user state; adapter tests isolate state and inject external executables through the child environment.
[The GUI tests' server](../../crates/mimux-gui-tests/tests/support/mod.rs) also finds failing stand-ins for the tools that reach the user's agents, repositories, tasks, and hosts where a test provides none, and prints the end of its log when a test fails.

For a live hermetic drive, use `just up`, read its emitted address and state location, and exercise the affected surface through a browser or protocol client.
Use [Backend diagnostics](backend.md#diagnostics) to inspect the structured log.
Keep probes independent of installed application state.

## MCP server changes

[MCP verification](mcp.md#verification) owns the stdio contracts, the `tools/list` byte gate, and live checks of `mimux mcp`.

## Client and browser changes

Test pure client decisions on the host and validation, errors, transport, persistence, and recovery at their owning unit or integration boundary.
Do not test Leptos primitives or repeat model invariants already covered at their owner.
Browser journeys and rendering contracts are not part of the automated test suite.
Inspect focus, layout, routing, and renderer lifecycle in the running client when changing those behaviors.

For story work, use [the dev gallery](../../crates/mimux-browser/dev/stories) and `just preview-components` to inspect mobile and desktop states, keyboard use, overflow, pending work, and errors.
Stories carry no tests; `just check` lints the gallery's build.
Use `just up` for an isolated served client and `just build-client --release` for a release artifact.
`just up`'s hermetic server has no terminal adapter, so it serves no project workspace; check workspace behavior against a non-hermetic debug server whose `HOME` and `XDG_*` directories are temporary, whose `TMUX_TMPDIR` points a private tmux at a temporary directory, with stub `systemd-run`, `systemctl` and `tailscale` first on `PATH` and an explicit `MIMUX_CONFIG`.

Desktop Chromium checks do not establish physical-phone or installed iOS PWA behavior.
Verify those on the device when the change depends on them.

## Native platforms

Run desktop interaction checks in isolated, headless instances with disposable state and a private display and session bus.
Contain the entire fixture process tree in a separate systemd unit or container with explicit memory and process limits, and bound build/test concurrency on shared hosts.
Start a user scope with `systemd-run --user --scope --slice-inherit`, which keeps it in the caller's slice, such as agents' `agents.slice` and its CPU weight, where it would otherwise run in the user manager's `app.slice`.
Verify the resource boundary before starting the workload; private displays, session buses, and temporary directories do not provide it.
Tear down the fixture process group, including daemonized helpers.
Do not open windows on the user's live displays.
Give a fixture a whole environment of its own, a disposable `HOME` with its `XDG_*` directories beneath it, and stand-ins for agent harnesses.
Claude Code started with the user's `HOME` and a redirected `XDG_DATA_HOME` installs itself into that directory and repoints the user's `~/.local/bin/claude` at the copy, which breaks `claude` in every shell once the directory is deleted.
A check that needs a real harness runs it with the user's environment unchanged apart from Mimux's own variables.
A private display's software OpenGL does not establish hardware-driver behavior; changes to OpenGL setup also need a user-authorized check in a real session.
Focusing, minimizing, sending input to, restarting, or changing the user's running application requires user authorization; [the root update rule](../../AGENTS.md#rules) already authorizes its deployment restarts.
Xvfb checks cover X11; reproduce Wayland window lifecycle failures with a private headless Wayland compositor.

`just oracle references` captures the [oracle fixtures](../../crates/mimux-terminal-oracle/fixtures/manifest.toml) against the Ghostty version its runner requires; `just oracle compare` renders them through Mimux and reports pixel differences with diff images.
[The oracle recipe](../../just/oracle.justfile) owns the display, bus, scope limits, and software GL both sides draw with; [the oracle crate](../../crates/mimux-terminal-oracle/src/lib.rs) owns the capture procedure, tolerances, and artifact paths.
Renderer changes finish with `just oracle compare`; inspect a new or changed reference image before trusting it.
Shader fixtures list invented `.glsl` files beside the manifest; `just oracle references` prints what Ghostty logged about them, since Ghostty draws a fixture whose shader it rejects without any shader.
`just gui agents-preview` draws [invented Agents sidebar scenes](../../crates/mimux-gui/src/dev_agents.rs) on a private display into `.artifacts/agents-sidebar/`; inspect them after sidebar visual changes.
[Scene definitions](../../crates/mimux-gui/src/invocation.rs) cover zones, thread actions, host outages, compact rows, timers, and restart failures.
The `arrival` scene replays rows changing zone, asks changing, the column resizing, and the column closing and opening through [the session window's column](../../crates/mimux-gui/src/agents_column.rs), and fails when [its check](../../crates/mimux-gui/src/dev_agents/layout_check.rs) finds a row or zone spilling out of its box; extend it when a sidebar change can alter a row's height.
The `glass-` scenes draw over an animated terminal shader under llvmpipe; use `mimux-gui dev-agents --help` for glass tuning and custom shader arguments.
After changing how the column resizes, run `just gui agents-drag`: it [drags the column's edge](../../crates/mimux-gui/src/dev_agents/glass/drag.rs) with xdotool on a private display and fails when a drawn frame's edge strays from the pointer or the grid reflows other than once, as the drag ends.
It writes the frame log, a screencast, and the final picture into `.artifacts/agents-sidebar-resize/`; its paint times are llvmpipe's, not a GPU's.
`just gui ask-chrome` draws [the Ask window's label row over invented conversation text](../../crates/mimux-gui/src/dev_ask.rs) on a private display into `.artifacts/ask-chrome/`, or the directory it is given; inspect it after Ask chrome changes.
`just gui task-picker` opens [the task picker on invented pwf tasks](../../crates/mimux-gui/src/dev_task_picker.rs), as a headless window shell derives it, over invented tabs and terminal text on a private display, one scene per state, including a failed reading, a card too narrow for the preview, a window shorter than the card, and the New task row's, whose adds and drafts the scene answers with invented tasks, and writes each window into `.artifacts/task-picker/`, or the directory it is given; inspect them after task picker visual changes.
`just gui tab-menu` opens [the tab menu on invented tabs](../../crates/mimux-gui/src/dev_tab_menu.rs) on a private display, one scene per tab state, including Kill asking to confirm and a quake too short for its menu, and writes each window with its open menu into `.artifacts/tab-menu/`, or the directory it is given; inspect them after tab menu visual changes. Its `quake-list` scenes open [the quake's session list](../../crates/mimux-gui/src/quake_overlay.rs) instead, with and without a kill to confirm; inspect them after quake list visual changes.
`just gui panels` draws [the session window's chrome over the glass scenes' terminal](../../crates/mimux-gui/src/dev_agents/glass/panels.rs), filled with text under a status line on its first row, as tmux draws one at the top, and blurring beneath the top bar: with no panel open, with and without a shader, so its pictures show whether the bar hides that row, and with each [overlay panel](../gui.md#panels) open, the Appearance panel's choice list included, blurring beneath a panel over the terminal alone, so its pictures show whether anything reads through a panel; then [the session palette and the task picker](../../crates/mimux-gui/src/dev_agents/glass/cards.rs) over it with and without a shader, then runs the tab menu's scenes, writing into `.artifacts/panels/`, or the directory it is given; inspect them after top bar, panel, palette, or task picker visual changes.
Every scene runs through [one runner and takes its picture just after its window paints](../../crates/mimux-gui/src/dev_scene.rs), so the picture holds what the window drew rather than nothing; the `glass-` scenes and panel captures also turn GTK's animations off, so a slow private display draws the open column or panel rather than a frame of its motion. `mimux-gui dev-agents --stylesheet` draws a scene with an audition's rules over the window's own.
After changing how tabs drag or share the row's width, run `just gui tab-drag`: it [drags invented tabs](../../crates/mimux-gui/src/dev_tab_drag.rs) with xdotool on a private display, within a run, as a run, and with Esc, then closes a tab that is not shown with the close button it shows while hovered, moves the pointer off the row, and clicks another tab that is not shown. It fails when a drop leaves another order than the drag asked for, when a drag selects a tab, when the hovered tab shows no close button or its click selects the tab, when the next tab does not slide into the closed tab's place, when the tabs do not fill the row once the pointer leaves, or when a click on a tab that is not shown does not select it, and writes the window mid-drag in each mode, after each drop, and before and after the tabs widen into `.artifacts/tab-drag/`, or the directory it is given.
[Glass strip and pane tests](../../crates/mimux-terminal-oracle/tests/glass_strip.rs), several panes in one frame included, verify the affected pixels on a headless context; the oracle also covers ordinary frames.
`just gui shell-check` drives Mimux Shell in private headless GNOME Shells on X11 and Wayland, as [the extension's guide](gnome-shell.md#verification) describes.
`just gui gtk-tests` runs mimux-gui's tests marked `#[ignore = "requires GTK on a private display"]`, which `just test` skips, such as [the Agents sidebar's](../../crates/mimux-gui/src/agents_panel/tests.rs), each in its own process, since GTK refuses a second thread's initialization, on one private display with a private session bus and a disposable `HOME`; mark a new test that needs GTK the same way, and run the recipe after changing a widget such a test covers.
`just pet desktop` runs [the desktop pet's tests](../../crates/mimux-pet/tests/desktop.rs) under these rules, each on its own Xvfb display; the GUI startup check has a private session bus, and the other tests disable bus access.
[Renderer font tests](../../crates/mimux-terminal-renderer/tests/system_fonts.rs) use the host's fontconfig configuration and packaged fonts, skipping with a message when a font is missing; their Ghostty reference values record how they were measured.
[Sprite tests](../../crates/mimux-terminal-renderer/src/sprite/tests.rs) own fixture sizes and edge tolerances against [Ghostty reference images](../../crates/mimux-terminal-renderer/testdata/ghostty-sprites/PROVENANCE).

Linux gates do not compile macOS or Windows conditional code.
The manually dispatched [macOS](../../.github/workflows/macos.yml) and [Windows](../../.github/workflows/windows.yml) workflows build installed binaries, exercise native lifecycle, and run host tests and Clippy.
[The CLI smoke recipe](../../just/cli.justfile) replaces user service registration and autostart; use disposable hosts for it.

## Benchmarks

Save reports, raw measurements, and baselines under ignored `.artifacts/benchmarks/`.
Capture a fresh baseline immediately before implementation and compare the candidate under the same tooling and machine conditions.
Do not treat an old report as a current performance contract.

Discover workload recipes with `just --list` and read their source for case selection and prerequisites.

| Workload | Recipe and source |
| -- | -- |
| Filesystem listing and search | `just bench file-listing`, [listing](../../benchmarks/benches/file_listing.rs); `just bench file-search`, [search](../../benchmarks/benches/file_search.rs) |
| Terminal title and notification normalization | `just bench terminal-activity`, [workloads](../../benchmarks/benches/terminal_activity.rs) |
| Agent thread zoning and native sidebar projection | `just bench agents`, [workloads](../../benchmarks/benches/agents.rs) |
| Font shaping and glyph placement | `just bench terminal-glyphs`, [workloads](../../benchmarks/benches/terminal_glyphs.rs); requires packaged DejaVu Sans Mono |
| Terminal cell building and drawing | `just bench terminal-frame`, [workloads](../../benchmarks/benches/terminal_frame.rs); requires the same font, with draw cases skipped without EGL |
| VT parsing and damage snapshots | `just bench terminal-engine`, [workloads](../../benchmarks/benches/terminal_engine.rs) using [generated streams](../../crates/mimux-terminal-oracle/src/stream.rs) |

`just oracle bench` builds a release `mimux-gui` and measures Ghostty and Mimux back to back on the oracle's private display: throughput, startup, idle CPU, key-to-frame latency, and CPU per frame with and without a custom shader, written as one JSON report under `.artifacts/benchmarks/`; `--terminal` measures one side.
Mimux's side is the [`mimux-gui dev-terminal` window](../../crates/mimux-gui/src/dev_terminal.rs), which draws a local program through the session window's terminal surface without a server.
[The runner](../../crates/mimux-terminal-oracle/src/bench.rs) owns the method, measurement order, options, and defaults, launches windows through a `TerminalLauncher`, and reports a measurement as unsupported for a terminal that lacks its feature.
Compare terminals within one report to limit run-to-run variance; llvmpipe measurements do not establish hardware GPU performance.
[Browser benchmark support](../../benchmarks/browser/src/lib.rs) owns isolated server and browser processes for performance measurements and [the Heron check](apps.md#verification).
[Renderer metrics](../../benchmarks/browser/src/browser/metrics.rs) owns CPU and memory collection for the [terminal](../../benchmarks/browser/src/bin/terminal_browser_report.rs) and [file preview](../../benchmarks/browser/src/bin/file_preview_report.rs) reports.
[The upload resume report](../../benchmarks/browser/src/bin/upload_resume_report.rs) sends a synthetic file through the browser's upload dialog behind a pacing proxy that drops connections mid-upload, with `just bench-upload-resume`.
Playwright remains a benchmark dependency; install its matching browsers with `just install-browsers` before running those workloads.
`just setup` does not install browsers, and the required test gates do not launch them.
[Custom reports](../../benchmarks/src/custom_report.rs), [options](../../benchmarks/src/report_options.rs), [statistics](../../benchmarks/src/statistics.rs), and [budgets](../../benchmarks/src/budget.rs) own baseline compatibility, launch counts, progress, comparisons, and acceptance.
Read these owners when changing a runner instead of copying their formulas or defaults into docs.
Keep fixture setup, assertions, persistence, and progress updates outside measured intervals.
Simulated suspension and loopback network measurements do not establish phone or Tailscale performance.
