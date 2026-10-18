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
[Browser benchmark support](../../benchmarks/browser/src/lib.rs) owns isolated server and browser processes for performance measurements.
[Renderer metrics](../../benchmarks/browser/src/browser/metrics.rs) owns CPU and memory collection for the [terminal](../../benchmarks/browser/src/bin/terminal_browser_report.rs) and [file preview](../../benchmarks/browser/src/bin/file_preview_report.rs) reports.
Playwright remains a benchmark dependency; install its matching browsers with `just install-browsers` before running those workloads.
`just setup` does not install browsers, and the required test gates do not launch them.
[Custom reports](../../benchmarks/src/custom_report.rs), [options](../../benchmarks/src/report_options.rs), [statistics](../../benchmarks/src/statistics.rs), and [budgets](../../benchmarks/src/budget.rs) own baseline compatibility, launch counts, progress, comparisons, and acceptance.
Read these owners when changing a runner instead of copying their formulas or defaults into docs.
Keep fixture setup, assertions, persistence, and progress updates outside measured intervals.
Simulated suspension and loopback network measurements do not establish phone or Tailscale performance.
