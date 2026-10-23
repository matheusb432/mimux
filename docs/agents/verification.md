# Verification

[The root instructions](../../AGENTS.md#verification) own the required finishing gates.
[Justfile](../../justfile) and its [modules](../../just) own recipes; discover them with `just --list` and `just --list <module>`.
Focused commands select feedback while working and do not replace the root gates.

## Application and server changes

Test pure decisions beside their application operation and persistence, protocol, or process behavior at its owning integration boundary.
[Server tests](../../crates/mimux-server/tests) drive the built executable through [the isolated command builder](../../crates/mimux-server/tests/support/mod.rs), which builds the child environment from scratch so no server reaches user state; adapter tests isolate state and inject external executables through the child environment.

For a live hermetic drive, use `just up`, read its emitted address and state location, and exercise the affected surface through a browser or protocol client.
Use [Backend diagnostics](backend.md#diagnostics) to inspect the structured log.
Keep probes independent of installed application state.

## Client and browser changes

Test pure client decisions on the host and validation, errors, transport, persistence, and recovery at their owning unit or integration boundary.
Do not test Leptos primitives or repeat model invariants already covered at their owner.
Browser journeys and rendering contracts are not part of the automated test suite.
Inspect focus, layout, routing, and renderer lifecycle in the running client when changing those behaviors.

For story work, use [the dev gallery](../../crates/mimux-browser/dev/stories) and `just preview-components` to inspect mobile and desktop states, keyboard use, overflow, pending work, and errors.
Use `just up` for an isolated served client and `just build-client --release` for a release artifact.
`just test-all` runs host tests and doctests; `just coverage` collects Nextest and doctest coverage.
The ship preflight runs `just check` and `just test-all` before building the release.

Desktop Chromium checks do not establish physical-phone or installed iOS PWA behavior.
Verify those on the device when the change depends on them.

## Native platforms

Run desktop interaction checks in isolated, headless instances with disposable state and a private display and session bus.
Contain the entire fixture process tree in a separate systemd unit or container with explicit memory and process limits, and bound build/test concurrency on shared hosts.
Verify the resource boundary before starting the workload; private displays, session buses, and temporary directories do not provide it.
Teardown must remove every process in that group, including daemonized helpers.
Focusing, minimizing, sending input to, restarting, or changing the user's running application requires explicit permission.
Xvfb checks cover X11; reproduce Wayland window lifecycle failures with a private headless Wayland compositor.

Use [Ghostty verification](../ghostty.md#verification) for native desktop runtime checks.
`just gui launch` runs `mimux-gui` against an isolated server under these rules and checks the [launch contract](../gui.md#launch), launcher entries, log rotation, the window restoring seeded saved tabs, the shown tab drawing its text on X11, an invented custom shader animating it, the session palette over it taking keys, tab keybindings, a configuration edit reloading, and the [quake window](../gui.md#quake-window) beside it; [its recipe](../../just/gui.justfile) owns the display, bus, and scope limits.
`just gui input` checks [terminal input](../gui.md#input) and [keybindings](../gui.md#keybindings) on X11 under the same rules by driving the `dev-terminal` window with XTEST; change it with keyboard, input method, pointer, selection, clipboard, keybinding, or configuration reload behavior.
`just oracle references` captures Ghostty 1.3.1 screenshots of the [oracle fixtures](../../crates/mimux-terminal-oracle/fixtures/manifest.toml) under these rules, and `just oracle compare` renders the same fixtures through Mimux's offscreen renderer and reports per-fixture pixel differences with diff images.
[The oracle recipe](../../just/oracle.justfile) owns the display, bus, scope limits, and software GL both sides draw with; [the oracle crate](../../crates/mimux-terminal-oracle/src/lib.rs) owns the capture procedure, tolerances, and artifact paths.
Renderer changes finish with `just oracle compare`; inspect a new or changed reference image before trusting it.
Shader fixtures list invented `.glsl` files beside the manifest; `just oracle references` prints what Ghostty logged about them, since Ghostty draws a fixture whose shader it rejects without any shader.
[Renderer font tests](../../crates/mimux-terminal-renderer/tests/system_fonts.rs) use the host's fontconfig configuration and packaged fonts, skipping with a message when a font is missing; their Ghostty reference values record how they were measured.
[Sprite tests](../../crates/mimux-terminal-renderer/src/sprite/tests.rs) compare every sprite with [Ghostty's reference images](../../crates/mimux-terminal-renderer/testdata/ghostty-sprites/PROVENANCE) at four cell sizes and own the edge tolerance of the anti-aliased path sprites.
When changing renderer setup or packaging, verify the packaged build assets and invoke `mimux ghostty setup` from outside the checkout with isolated configuration, data, and cache paths.
Launch native runtime checks through the configuration produced by setup.

Linux gates do not compile macOS or Windows conditional code.
The manually dispatched [macOS](../../.github/workflows/macos.yml) and [Windows](../../.github/workflows/windows.yml) workflows build installed binaries, exercise native lifecycle, and run host tests and Clippy.
[The CLI smoke recipe](../../just/cli.justfile) replaces user service registration and autostart; run it only on disposable hosts.

## Benchmarks

Save reports, raw measurements, and baselines under ignored `.artifacts/benchmarks/`.
Capture a fresh baseline immediately before implementation and compare the candidate under the same tooling and machine conditions.
Do not treat an old report as a current performance contract.

Discover workload recipes under `just --list`.
[Directory listing workloads](../../benchmarks/benches/file_listing.rs) measure warm first, middle, and last pages through the production operation and filesystem adapter with `just bench file-listing`.
[File search workloads](../../benchmarks/benches/file_search.rs) measure warm recursive name matches, path matches, and misses through the production operation and filesystem adapter with `just bench file-search`.
[Terminal activity workloads](../../benchmarks/benches/terminal_activity.rs) measure title decoding and title/notification normalization through model constructors with `just bench terminal-activity`.
[Terminal glyph workloads](../../benchmarks/benches/terminal_glyphs.rs) measure shaping and placing a full screen through the native renderer's font grid, with warm caches and from empty atlases, with `just bench terminal-glyphs`; they need the packaged DejaVu Sans Mono font.
[Terminal frame workloads](../../benchmarks/benches/terminal_frame.rs) measure rebuilding a full screen's cells from an engine frame, warm, cold, and after one typed character, and drawing them on a headless EGL context, with `just bench terminal-frame`; they need the same font and skip the draw cases without EGL.
[Terminal engine workloads](../../benchmarks/benches/terminal_engine.rs) measure parsing [generated plain, SGR-heavy, and wide or emoji output](../../crates/mimux-terminal-oracle/src/stream.rs) and copying each chunk's damage into a frame with `just bench terminal-engine`.
`just oracle bench` builds a release `mimux-gui` and measures Ghostty and Mimux back to back on the oracle's private display: throughput, startup, idle CPU, key-to-frame latency, and CPU per frame with and without a custom shader, written as one JSON report under `.artifacts/benchmarks/`; `--terminal` measures one side.
Mimux's side is the [`mimux-gui dev-terminal` window](../../crates/mimux-gui/src/dev_terminal.rs), which draws a local program through the session window's terminal surface without a server.
[The runner](../../crates/mimux-terminal-oracle/src/bench.rs) owns the method, measurement order, options, and defaults, launches every window through a `TerminalLauncher`, and reports a measurement as unsupported for a terminal that lacks its feature.
Run-to-run variance reaches twofold, so compare terminals within one report; its llvmpipe numbers do not establish GPU performance.
[Browser benchmark support](../../benchmarks/browser/src/lib.rs) owns isolated server and browser processes for performance measurements.
[Renderer metrics](../../benchmarks/browser/src/browser/metrics.rs) owns CPU and memory collection for the [terminal](../../benchmarks/browser/src/bin/terminal_browser_report.rs) and [file preview](../../benchmarks/browser/src/bin/file_preview_report.rs) reports.
Playwright remains a benchmark dependency; install its matching browsers with `just install-browsers` before running those workloads.
`just setup` does not install browsers, and the required test gates do not launch them.
[Custom reports](../../benchmarks/src/custom_report.rs), [options](../../benchmarks/src/report_options.rs), [statistics](../../benchmarks/src/statistics.rs), and [budgets](../../benchmarks/src/budget.rs) own baseline compatibility, launch counts, progress, comparisons, and acceptance.
Read these owners when changing a runner instead of copying their formulas or defaults into docs.
Keep fixture setup, assertions, persistence, and progress updates outside measured intervals.
Simulated suspension and loopback network measurements do not establish phone or Tailscale performance.
