# Verification

[The root instructions](../../AGENTS.md#verification) list the required checks and explain concurrent runs, test layout, and test boundaries.
[Justfile](../../justfile) and its [modules](../../just) own recipes; discover them with `just --list` and `just --list <module>`.

## Dependency checks

`just check` runs `just check-dependencies` with the [pinned cargo-deny](../../mise.toml). It checks the locked workspace against RustSec advisories and applies the [license allowlist](../../deny.toml) outside the Android app. A separate pass rooted at [mimux-android](../../crates/mimux-android/Cargo.toml) uses the [app's allowlist](../../crates/mimux-android/deny.toml) for [Slint's royalty-free license](../../licenses/LICENSE-SLINT-ROYALTY-FREE). A shared dependency must pass both lists.

Review local forks against their upstream revisions when updating them. Registry advisories can miss path dependencies, and the scan cannot assess local changes. Check the patch notes for [wtransport](../../vendor/wtransport/MIMUX-PATCH.md), [wtransport-proto](../../vendor/wtransport-proto/MIMUX-PATCH.md), [libghostty-vt](../../vendor/libghostty-vt/MIMUX-PATCH.md) and [libghostty-vt-sys](../../vendor/libghostty-vt-sys/MIMUX-PATCH.md). The [Ghostty source built with Zig](../../vendor/libghostty-vt-sys/ghostty-pin.env) is outside Cargo's dependency graph.

## Test targets

`just test` runs Nextest, whose [configuration](../../.config/nextest.toml) starts integration targets first, since their tests start servers and wait on real timers, and ends a test that outlasts its slow timeout, so a hung test fails the run instead of stalling it.
Name a test by its module path when a fixture reruns its own binary.
Keep the browser's tests in its binary's modules, as [the PWA asset tests](../../crates/mimux-browser/src/pwa_assets.rs) are: an integration target there makes Cargo also build the host binary, which no test runs and which compiles for longer than any other unit.

### Sharing macro builds

On x86-64 Linux, [mimux-test-features](../../crates/mimux-test-features/Cargo.toml) aligns the host macro dependencies of focused native tests with the full suite.
These libraries feed many derives. Matching their features lets Cargo reuse downstream builds without bringing the broader Hakari graph, including TLS providers and browser libraries, into focused tests.
Keep the helper as a dev-dependency so application builds choose their own features.

To review feature drift with cargo-hakari, generate a diagnostic manifest in a scratch copy of the committed tree.

```sh
scratch=$(mktemp -d)
git archive HEAD | tar -x -C "$scratch"
(
    cd "$scratch" || exit
    cargo hakari init --yes workspace-hack
    cat > .config/hakari.toml <<'TOML'
hakari-package = "workspace-hack"
dep-format-version = "4"
resolver = "3"
platforms = ["x86_64-unknown-linux-gnu"]
unify-target-host = "none"

[traversal-excludes]
workspace-members = ["mimux-android", "mimux-browser", "mimux-browser-benchmarks", "mimux-test-features", "xtask"]
TOML
    cargo hakari generate
    cargo hakari explain proc-macro2
)
```

Inspect the host features under `[build-dependencies]` in `$scratch/workspace-hack/Cargo.toml` and remove the scratch copy after review.
Compare `cargo tree -e features -i proc-macro2 --workspace` with `cargo tree -e features -i proc-macro2 -p mimux-server` and check the matching versions of `syn` before adjusting the helper.
In separate prepared worktrees for the baseline and candidate, run `just _test-suite --no-run`, then run `time cargo test --locked --offline --no-run -p mimux-server --lib` twice.
Compare the first switch and the unchanged repeat separately, recording the cache state, elapsed time and number of crates compiled.

## Application and server changes

[Server tests](../../crates/mimux-server/tests) drive the built executable through [the isolated command builder](../../crates/mimux-server/tests/support/mod.rs), which builds the child environment from scratch so no server reaches user state; adapter tests isolate state and inject external executables through the child environment.
The [server and GUI database fixture](../../crates/mimux-server/tests/support/database.rs) copies a blank migrated database from the suite’s temporary directory into each fresh data home. Focused runs migrate in place. Tests that need independent initial identities, such as joining two workspaces, create their own databases through the runtime pool.
A test that waits out a configured host's periodic listings or retries shortens them through the builder's `RemoteHostTimerDivisor`, which divides those server waits.
A test of a box that sleeps uses [the network lab](../../crates/mimux-server/tests/support/network_lab.rs), which reruns the test inside unprivileged namespaces and puts each box it adds behind a link the test pauses and resumes, so `ssh`, HTTPS, gRPC, and WebTransport to that box time out as they do to a suspended machine, where stopping its server refuses them at once; its module documentation lists what it needs from the machine, and [the sleeping box check](../../crates/mimux-server/tests/sleeping_box.rs) shows a test that uses it.
[The GUI tests' server](../../crates/mimux-gui-tests/tests/support/mod.rs) also finds failing stand-ins for the tools that reach the user's agents, repositories, tasks, and hosts where a test provides none, and prints the end of its log when a test fails.

[The HTTPS proxy test](../../crates/mimux-gui-tests/tests/https_proxy.rs) uses the GUI harness for its paired CLI and server binaries. It serves the page through a local TLS proxy, pairs at the configured origin over gRPC-Web and exchanges terminal bytes over direct UDP.

For an isolated manual check, run `just up` and use the address and state directory it prints. Exercise the affected behavior through a browser or protocol client.
Use [Backend diagnostics](backend.md#diagnostics) to inspect the structured log.
Keep probes independent of installed application state.

## Git module changes

[gtl-tests](../../crates/gtl-tests/tests/main.rs) drive gtl's CLI, terminal UI, and client against the module that [the test harness](../../crates/gtl-server/src/harness.rs) serves on a local endpoint in a data root of the test's own, beside a database the harness creates with the git catalog.
The module's own crates test their SQL against the same catalog through gtl-infra's `testing` feature.
[mimux-server's git module tests](../../crates/mimux-server/tests/git_module.rs) cover the local socket and the authenticated listener through the isolated server, and [its local socket tests](../../crates/mimux-server/tests/local_socket.rs) that one socket serves core and every module.
`just check` runs `just git check-wasm`, which builds gtl-parser for wasm32 without its Tree-sitter grammars.

## Tasks module changes

[pwf-tests](../../crates/pwf-tests/tests/main.rs) runs pwf's application operations against its SQLite and file adapters and drives the module's services through `serve_alone` on a local endpoint of the test's own; the module's crates test their SQL against core's and the tasks catalog through pwf-infra's `testing` feature, whose [`migrated_test_database` and `copy_migrated_database`](../../crates/pwf-infra/src/database.rs) copy a template migrated once per catalog set rather than migrating per test as `sqlx::test` does.
[mimux-server's tasks module tests](../../crates/mimux-server/tests/tasks_module.rs) cover the local socket through the isolated server, and [its task tracker tests](../../crates/mimux-server/tests/task_tracker.rs) the in-process tracker.
`just tasks test-process` builds pwf's release binaries and [the test server](../../crates/pwf-tests/src/bin/pwf-test-server.rs) and runs pwf's process suites: the CLI contracts and user journeys, the Neovim plugin in headless Neovim, and the MCP server over stdio; `just test` leaves them out.

## Android app

[The Android guide](android.md) owns the app's build; this section owns its checks.
`just test` covers the screens on Linux: [the screen tests](../../crates/mimux-android/tests/screens.rs) drive them through Slint's testing backend, and [the render test](../../crates/mimux-android/tests/render.rs) draws every home screen state from [sample values](../../crates/mimux-android/tests/support/samples.rs) and every other screen in both languages, and one state in each theme, with Slint's software renderer, whose pixels differ from what Skia draws on a device.
[The release integration test](../../crates/mimux-server/tests/android_app.rs) publishes to a running hermetic server and reads the release and APKs without pairing. [The store tests](../../crates/mimux-infra/tests/android_app_releases.rs) cover retries and competing publishers. [The app's update tests](../../crates/mimux-android/src/update.rs) cover version selection, scheduling and install outcomes.
[The wake relay's checks](android.md#wake-relay) cover its listener in `just test`, its page in headless WebKit through `just android page-check`, and its WebTransport sessions from the web app through `just e2e-home-phone`, below.
UI automation sees the app's window as one opaque view, so checks on a device read the app's log and screenshots.
`just android check <serial>` runs [the device check](../../crates/mimux-android/tests/device.rs), which restarts the installed app, waits for its first frame in the log, and saves a screenshot of its home screen once the screen's lower band, below the cards of a few computers, shows mostly the background of one of the app's themes, which it names.
Use `adb devices -l` to identify the target and pass its serial to adb. To reach another screen, read the button's coordinates from the screenshot and run `adb -s <serial> shell input tap <x> <y>`.

- Check first on a headless emulator running [the minimum supported Android version](../android.md#devices). Stop it afterwards if you started it.
- `just android install <serial>` writes this box's computers onto the device. To show made-up computers on an emulator, push a hand-written list in [the product page's format](../android.md#the-computer-list) with `adb -s <serial> push computers.toml /sdcard/Android/data/com.mimux.android/files/`. Computers named in it that do not answer show as asleep or off.
- Check Brazilian Portuguese on a dedicated emulator that supports `adb root`. Android 8.1 uses the system language for the app. Record the original locale with `adb -s <serial> shell getprop persist.sys.locale`. Run `adb -s <serial> root`, then `adb -s <serial> shell setprop persist.sys.locale pt-BR`, `adb -s <serial> shell stop` and `adb -s <serial> shell start`. The locale can persist across restarts. Restore the original value the same way and run `adb -s <serial> unroot` when done.
- Use a physical phone with its owner's permission. Before installing Mimux, check that the device supports the APK's ABI and minimum API level shown by `aapt2 dump badging <apk>`.

To check [self-update](android.md#self-update-over-tailscale), start with an older signed build and keep the phone off USB during publication so the recipe leaves the install to the app.
Compare the version code from the server's [release route](backend.md#android-app-releases) with `adb -s <serial> shell dumpsys package com.mimux.android` before and after [installing from the home screen](../android.md#updating-over-tailscale). Check that the installed code advanced to the offered one and that [the wake relay](android.md#wake-relay) returned to the foreground without reopening Mimux.

For the [USB-started updater](android.md#usb-started-automatic-updates), use the Android 8.1 emulator with an earlier signed Mimux release installed. Run `just android build x86` and `just android auto-update-check <serial> <path-to-new-x86-apk>`. [The check](../../crates/mimux-android/auto-update/tests/UpdateCheck.java) exercises release selection, rejects a damaged APK and a version mismatch, installs the valid replacement and rejects a repeat. Exercise start, status and stop against the publishing host, then check the relay after a network upgrade.

## MCP server changes

[MCP verification](mcp.md#verification) owns the stdio contracts, the `tools/list` byte gate, and live checks of `mimux mcp`.

## Client and browser changes

Test pure client decisions on the host and validation, errors, transport, persistence, and recovery at their owning unit or integration boundary.
Do not test Leptos primitives or repeat model invariants already covered at their owner.
Browser journeys and rendering contracts are not part of the automated test suite.
Inspect focus, layout, routing, and renderer lifecycle in the running client when changing those behaviors.

After changes to the home phone screen, the relay's session protocol or certificates, how a server hands them on, the device lock, unlocking, or the server's refusals of a locked device, run `just e2e-home-phone` and `just e2e-device-lock`.
Each runs, in headless Chromium at phone size, in English with a light theme and in Brazilian Portuguese with a dark one, a hermetic server whose configuration names a wake relay that [the relay stand-in](../../benchmarks/browser/src/home_phone_relay.rs) runs from mimux-android's library on the loopback address, admitting the server's page, with stand-in computers, network, and wake packets, and writes a screenshot of each state into the directory it is given.
[The home phone check](../../benchmarks/browser/src/bin/home_phone_check.rs) opens Computers from Connections and directly from the status mark while no computer answers. It checks that the serving box stays awake when the phone cannot see it and follows the relay's states, a wake, the phone away from the home Wi-Fi, and the relay's own page once the relay is gone or the page's clock is past its certificates; [the device lock check](../../benchmarks/browser/src/bin/device_lock_check.rs) pairs through a code bound to a made-up passcode and follows the lock screen, unlocking, the server's refusal of a request without the unlock, relocking once the page's clock moved on, the home phone within the lock screen, and too many wrong passcodes.

Use `just up` for an isolated served client and `just build-client --release` for a release artifact.
`just up`'s hermetic server has no terminal adapter, so it serves no project workspace; [`mimux-dev demo`](cli.md#demo) serves its sample projects' workspaces through direct shells, and for tmux or another setup, check workspace behavior against a non-hermetic debug server whose `HOME` and `XDG_*` directories are temporary, whose `TMUX_TMPDIR` points a private tmux at a temporary directory, with stub `systemd-run`, `systemctl` and `tailscale` first on `PATH` and an explicit `MIMUX_CONFIG`.

When a change depends on physical-phone behavior or an installed iOS PWA, verify it on the device. Desktop Chromium checks cannot establish either.

### Installed iPhone app

Desktop browser automation uses Chromium because Linux Playwright WebKit lacks WebTransport, so check the installed iPhone app by hand.

1. With the owner's authorization, run `just ship` to build, verify, and restart the installed server.
2. Keep Tailscale connected on the computer and phone. If a firewall filters `tailscale0`, [allow the stream port](../connection-troubleshooting.md#the-app-opens-but-terminals-stay-empty).
3. Fully close and reopen the app from the Home Screen. The new service-worker cache version updates the client, so it needs no reinstall or new pairing.
4. Open several terminals, type, run a screen-redrawing program, switch tabs, and check that activity markers and shared profile tabs update.
5. Switch apps and return, lock and unlock the phone, then briefly disconnect and reconnect Tailscale. Confirm output resumes and input is neither lost nor duplicated.
6. Open **Pair a device** and pair another browser to check that completion appears immediately. Revoke that test device and confirm its streams stop.

## Release identity

Run `just check-release-tag vX.Y.Z` with the proposed tag. It uses Cargo and jq to check the tag against the version shared by the workspace packages.
CI jobs use the [build identity action](../../.github/actions/build-identity/action.yml) after tool installation and before building the client or executables. It checks tag builds and records the checked-out commit and its time for subsequent steps.
Compare installed programs' `--version` output with the tag and `git rev-parse --short=8 HEAD` in the checkout that produced them.

## Release notices

With cargo-about 0.9.3 installed and the dependencies fetched by `cargo fetch --locked`, run `just licenses <target>` for the archive's Rust target. Omitting the target uses the host.
[The release workflow](../../.github/workflows/release.yml) builds the executables under `target/<target>/release` and runs `just package <target>` to bundle the core notices with the executables and [Neovim plugin](../tasks/installation-and-update.md#neovim) in `target/packages`. For Linux desktop, run `just gui shell-pack` before `just package <target> --desktop` to include the stamped [Mimux Shell](gnome-shell.md) bundle.
The notices come from `target/licenses/<target>/core/` and `target/licenses/<target>/desktop/`. Each directory contains `LICENSE`, `THIRD_PARTY_NOTICES` and `THIRD_PARTY_LICENSES`. The sibling directories cover individual programs. The Mimux pair includes the browser compiled for WebAssembly, and pwf includes its Neovim and MCP helpers.

The [generator](../../xtask/src/verbs/licenses.rs) scans locked packages offline with [cargo-about policy](../../about.toml) and a [plain-text template](../../about.hbs). Check [MIT credits](../../licenses/mit-credits) against the upstream revision recorded in a crate's `.cargo_vcs_info.json` when the published package lacks its own text. Review the [handwritten notices](../../THIRD_PARTY_NOTICES) and the generator's asset lists when changing bundled files or native libraries.
To check reproducibility, compare the hashes of the generated files across two runs for the same target.

## Native platforms

Run desktop interaction checks in isolated, headless instances with disposable state and a private display and session bus.
Contain the entire fixture process tree in a separate systemd unit or container with explicit memory and process limits, and bound build/test concurrency on shared hosts.
Start a user scope with `systemd-run --user --scope --slice-inherit` to inherit the caller's slice and its CPU weight, such as [Mimux's slice](../platform-installation.md#session-slice-on-linux). The default is the user manager's `app.slice`.
Verify that the process tree is contained and the resource limits are in effect before starting the workload. Displays, session buses, and temporary directories isolate other parts of the fixture. The systemd unit or container enforces the resource limits.
Tear down the fixture process group, including daemonized helpers.
Do not open windows on the user's live displays.
Start a fixture's processes from a cleared environment of the fixture's own: a disposable `HOME` with its `XDG_*` directories beneath it, `XDG_RUNTIME_DIR` included, no `DBUS_SESSION_BUS_ADDRESS`, and stand-ins for agent harnesses and service managers, such as `systemctl`, first on `PATH`, as [the CLI tests' fixture](../../crates/mimux-cli/tests/support/mod.rs) does.
A `systemctl --user` that finds the user's runtime directory or session bus reaches the user's service manager, where a command under test can stop the user's Mimux server and delete its unit.
A fixture server gets a `DBUS_SYSTEM_BUS_ADDRESS` with no bus behind it, so its agents hold no sleep inhibitor on the box.
Claude Code started with the user's `HOME` and a redirected `XDG_DATA_HOME` installs itself into that directory and repoints the user's `~/.local/bin/claude` at the copy, which breaks `claude` in every shell once the directory is deleted.
A check that needs a real harness runs it with the user's environment unchanged apart from Mimux's own variables.
Xvfb's software OpenGL does not establish hardware-driver behavior, and a private headless compositor has none of the user's monitors, scales, or settings; changes to OpenGL setup also need a user-authorized check in a real session.
For [software rendering](../gui/configuration.md#software-rendering), run [the private GUI checks](gui-checks.md#private-gnome-shell) and `just oracle compare`. Use `MIMUX_GUI_SOFTWARE_RENDERING=1 just oracle bench --terminal mimux` to exercise the window’s startup switch as well as the oracle’s software driver.
For an authorized real-session check, use a short-lived `mimux-gui dev-terminal` with invented output, check the renderer and frame handoff, and let its program exit to close the window.
Get user authorization before focusing, minimizing, sending input to, restarting, or changing an application in a live session. This includes restarts triggered by [deployment](../../AGENTS.md#deployment).
Xvfb checks cover X11 clients, such as the pet and the oracle's Ghostty.

mimux-gui's scenes, GTK tests, renderer oracle, and Mimux Shell checks run in a private headless GNOME Shell or on Xvfb, as [mimux-gui checks](gui-checks.md) describe.
`just pet desktop` runs [the desktop pet's tests](../../crates/mimux-pet/tests/desktop.rs) under these rules, each on its own Xvfb display; the GUI startup check has a private session bus, and the other tests disable bus access.

Linux gates do not compile macOS or Windows conditional code. [Installation checks](installation-checks.md) lists what to run on each platform.
The [Linux workflow](../../.github/workflows/linux.yml) runs the workspace gates on main and release tags.
The [Windows workflow](../../.github/workflows/windows.yml) runs as part of a tagged release. It tests the packaged service and CLI on a disposable runner. The [macOS workflow](../../.github/workflows/macos.yml) runs on manual dispatch.
The [development database action](../../.github/actions/setup-dev-database/action.yml) runs `just infra migrate-dev` on tags. Other runs can reuse a database cached for the runner OS, migration catalogs and setup code.
[The CLI smoke recipe](../../just/cli.justfile) replaces user service registration and autostart; use disposable hosts for it. Pass the release directory containing the archive and `SHA256SUMS` after the binary directory and port to check service restart and settings retention through an update.
[The install recipe's test](../../xtask/tests/install_recipe.rs) runs the root `install` recipe with stand-ins for the commands it runs, which covers its choice of components and where it puts them; check a change to its build by installing into a disposable `HOME`, with its `XDG_*` directories beneath it, and a disposable `--prefix`; pass the real `CARGO_HOME`, `RUSTUP_HOME`, and `XDG_CACHE_HOME` through, so the build reuses the toolchain and caches, and leave the session's display and bus variables out.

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
| VT parsing and damage snapshots, including output a multiplexer wraps in synchronized output | `just bench terminal-engine`, [workloads](../../benchmarks/benches/terminal_engine.rs) using [generated streams](../../crates/mimux-terminal-oracle/src/stream.rs) |

`just oracle bench` builds a release `mimux-gui` and measures Ghostty and Mimux back to back on the oracle's private display: throughput, startup, idle CPU, key-to-frame latency, and CPU per frame with and without a custom shader, written as one JSON report under `.artifacts/benchmarks/`; `--terminal` measures one side.
Mimux's side is the [`mimux-gui dev-terminal` window](../../crates/mimux-gui/src/dev_terminal.rs), which draws a local program through the session window's terminal surface without a server.
[The runner](../../crates/mimux-terminal-oracle/src/bench.rs) defines the methods, measurement order, options, and defaults. It launches windows through a `TerminalLauncher` on a `BenchDisplay` and marks measurements as unsupported when a terminal lacks the required feature.
Compare terminals within one report to limit run-to-run variance; llvmpipe measurements do not establish hardware GPU performance.
`just oracle bench --hardware` takes the same measurements in the [private GNOME Shell](gui-checks.md#private-gnome-shell), on the box's GPU and with animations off, where [the session module](../../crates/mimux-terminal-oracle/src/gnome_session.rs) sees frames and types keys through the session extension; each report's `environment` and `methods` say which way it measured.
It is a [GPU-heavy check](#gpu-heavy-checks): run it when the question is how a change runs on the box's GPU, after changing how mimux-gui's terminal reads output, starts its window, redraws while idle, as for its cursor's blink, turns a key into a frame, or draws a frame with or without a custom shader.
There a frame is a compositor paint that showed damage the window committed, so frame rates stop at the virtual monitor's refresh, which [the recipe](../../just/oracle.justfile) sets, where Xvfb's Damage notifications count every redraw; a key goes through GNOME Shell's virtual keyboard and waits for the compositor's next frame, as real input does, and its latency ends at the window's next commit, before the compositor paints it.
In both modes the CPU time is the terminal's process alone, without the compositor's or the GPU's work.
[Browser benchmark support](../../benchmarks/browser/src/lib.rs) owns isolated server and browser processes for performance measurements, [the local app check](apps.md#verification), [the tool companions check](terminal/verification.md#verification), [the task session check](client.md#git-and-tasks-modules), and [the upload batch check](files.md#resumable-browser-uploads).
[Renderer metrics](../../benchmarks/browser/src/browser/metrics.rs) owns CPU and memory collection for the [terminal](../../benchmarks/browser/src/bin/terminal_browser_report.rs) and [file preview](../../benchmarks/browser/src/bin/file_preview_report.rs) reports.
`just bench-profile-projects` drives [the profile project editor](../../crates/mimux-browser/src/views/profiles/profile_projects/project_editor.rs) through removals, additions, and grip drags in both directions in fresh Chromium phone contexts and compares the style, layout, and paint CPU each gesture takes, from just before `pointerdown` until its transitions finish and two quiet frames follow `pointerup`; the editor changes a local draft, so measured gestures save nothing and wait for no RPC, and the figures say nothing of input latency, GPU work, or allocation.
[The runner](../../benchmarks/browser/src/bin/profile_projects_report.rs) owns the workload and its compatibility, and [its browser support](../../benchmarks/browser/src/profile_projects.rs) the touch paths and animation settling.
[The upload resume report](../../benchmarks/browser/src/bin/upload_resume_report.rs) sends a synthetic file through the browser's upload dialog behind a pacing proxy that drops connections mid-upload, with `just bench-upload-resume`.
Playwright remains a benchmark dependency; install its matching browsers with `just install-browsers` before running those workloads.
`just setup` does not install browsers, and the required test gates do not launch them.
[Custom reports](../../benchmarks/src/custom_report.rs), [options](../../benchmarks/src/report_options.rs), [statistics](../../benchmarks/src/statistics.rs), and [budgets](../../benchmarks/src/budget.rs) own baseline compatibility, launch counts, progress, comparisons, and acceptance.
Read these owners when changing a runner instead of copying their formulas or defaults into docs.
Keep fixture setup, assertions, persistence, and progress updates outside measured intervals.
Simulated suspension and loopback network measurements do not establish phone or Tailscale performance.

### GPU-heavy checks

`just gui frame-budget`, `just gui shader-pacing`, `just gui agents-drag`, `just gui tab-glow`, and `just oracle bench --hardware` keep the box's GPU drawing for more than a few seconds, as does a hand-run [session runner](../../gnome-shell/harness/session.sh) whose window animates; the other scenes and checks paint as their windows change and close once they have captured or checked them.
Run these checks when a change affects what they measure. See [mimux-gui checks](gui-checks.md#scenes-and-the-renderer-oracle) and [Benchmarks](#benchmarks) for the cases each check covers.
When one is called for:

- Run the smallest set of loads and monitors that answers the question: name the loads in `MIMUX_FRAME_BUDGET_LOADS` and the monitors as arguments to `just gui frame-budget`, whose [recipe](../../just/gui.justfile) lists both and their defaults.
- Give a monitor a refresh above the session runner's default 60 Hz only when the question is about that refresh, such as keeping up with a 240 Hz panel; scenes that check function rather than timing keep the default.
- Run each build once for a question, a baseline and a candidate as above, and read the reports it wrote rather than running an unchanged build again.
