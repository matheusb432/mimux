# Verification

## Command authority

Use `just --list` and the `cli`, `frontend`, `infra`, and `server` module listings as the current command authority. Focused Cargo commands are useful while iterating, but every finished change must pass the root binding gate:

```sh
just fmt
just check
just test
```

## Server and application changes

- Exercise pure feature decisions with focused tests beside the owning application operation.
- Exercise endpoint and CLI contracts with the relevant integration target under `crates/mimux-server/tests`.
- Use `just up` for a hermetic live server drive. Read the emitted address and state location, then exercise the affected surface through a browser or protocol client. The structured log lands in `.run/dev-state/logs/mimux-server.jsonl`; set `MIMUX_LOG=debug` before starting to include tmux pane scans.
- Keep adapter verification hermetic: isolate configuration and data, provide external executables through the child environment, and do not read the user's live application state.

A focused command such as `just test -p mimux-server --test <target>` provides quick feedback. It does not replace `just check` and `just test`.

## Client and browser changes

Follow the [client UI verification boundary](client.md#ui-verification) when choosing tests.
For dev-story reviews, inspect the affected stories at mobile and desktop sizes and complete the root binding gate.
Use `just build-client --release` when only a client artifact is needed.
When changing application behavior covered by the retained happy-path journeys, run the release-building browser gate:

```sh
just test-e2e
```

The default engine is Chromium at a phone viewport. Linux Playwright WebKit does not implement WebTransport, so complete application journeys run in Chromium. Verify iOS separately in the installed PWA. Install matching browsers with `just setup` or `just install-browsers`; installation is separate from test execution. A missing release artifact or browser fails the run.

Use `just test-e2e-evidences` to retain one final screenshot per passing journey in `.artifacts/e2e/<journey>.png`. Failures attempt `<journey>.failed.png` and `<journey>.failed.aria.json`. A selected journey replaces only its own previous evidence. `TEST_EVIDENCES_OUTPUT_PATH` can select another directory and enable passing evidence; `MIMUX_E2E_EVIDENCE_OUTPUT_PATH` overrides the directory without enabling it.

Selection arguments go directly to Nextest:

```sh
just test-e2e -E 'test(files_journey::)'
cargo nextest list -p mimux-e2e --test browser
```

Run `just test-rendering` after changing terminal rendering or phone layout. Its focused browser contracts cover pending xterm writes, stream replacement, terminal width after rotation, and screen/navigation geometry. They use the same release client and Chromium runtime as the journeys. `just test-all` includes these contracts and doctests; `just coverage` collects Nextest and doctest coverage.

Chromium writes evidence to `.artifacts/e2e-chromium`. Playwright exposes service-worker observation only on Chromium, so the worker-controlled reload/cache diagnostic is ignored in ordinary runs:

```sh
just install-browsers chromium
MIMUX_BROWSER=chromium just test-e2e-evidences --run-ignored only -E 'test(pwa_journey::)'
```

Verify offline/reconnect branches at their owning integration boundary, with focused browser contracts only where browser behavior is essential.
A Chromium service-worker result does not establish installed-PWA behavior on WebKit or a physical phone.

## Benchmarks

Save benchmark reports, raw measurements, and baselines under ignored `.artifacts/benchmarks/`, never in committed documentation such as `docs/benchmarks/`.
Capture a fresh baseline from the state immediately before the implementation and compare it with the candidate under the same tooling and machine conditions.
Treat the comparison as evidence for that change, not a historical performance contract across tooling versions, machine states, or OS updates.

`just bench-terminal-stream --update` captures a baseline for visible TUI redraw bursts, typing, and simulated foreground recovery through isolated real tmux sessions.
Run `just bench-terminal-stream` to compare the candidate.
The report retains the served executable hash, browser and workload compatibility, three launches, frame counts, renderer replacements, browser task time, and JS heap samples.
`MIMUX_SERVER_EXE` selects a preserved release server with its embedded client for a comparison.
Simulated visibility and stream failures on desktop loopback do not establish phone suspension or Tailscale performance.
