# Terminal benchmarks

The `mimux-benchmarks` package owns deterministic Criterion workloads for the terminal bridge, client transport state machine, and terminal wire protocol. Benchmark support is kept out of the default workspace build; compile every target with:

```bash
cargo check -p mimux-benchmarks --all-targets
```

Run a named Rust benchmark through the repository automation:

```bash
just bench --benchmark terminal-bridge --case pty-output/4k
just bench --benchmark terminal-bridge --fast
just bench --benchmark terminal-transport
just bench --benchmark terminal-wire
```

The fast preset uses 100 Criterion samples, five seconds of warm-up, five seconds of measurement, no plots, and no saved baseline. It is a bounded local signal, not a regression verdict.

The native cases measure these production boundaries:

| Target | Cases | Boundary |
| -- | -- | -- |
| `terminal-bridge` | `pty-output/4k`, `pty-output/32x4k` | `mimux-server` PTY bytes becoming bounded peer frames |
| `terminal-transport` | `reconnect-cycle`, `heartbeat-cycle` | `mimux-transport::ConnCore` connection lifecycle |
| `terminal-wire` | `mode`, `cwd/256` | terminal control-frame serialization and decoding |

## Browser measurement

xterm.js owns terminal parsing and rendering in the browser, so it is measured with the production vendored bundle instead of a Rust substitute. Build the release server and client first:

```bash
just build --release
MIMUX_BROWSER=chromium just bench-browser --fast
MIMUX_BROWSER=chromium just bench-browser
```

The browser workload is a harness-free Cargo bench and can also be invoked directly:

```bash
MIMUX_BROWSER=chromium cargo bench -p mimux-e2e --bench terminal_xterm
```

The browser cases use fresh xterm instances, deterministic ANSI payloads, bounded batches, and three independent runs. They report write-callback latency, animation-frame delay, total latency, throughput, active renderer, and repeatability statistics. The release bundle selects DOM when no WebGL addon is present and requires an active WebGL2 canvas when the addon is present, so a silent fallback cannot be recorded as a WebGL result. The browser engine is part of the runner identity. `MIMUX_BROWSER=webkit` measures the WebKit series separately.

## Baselines

`baselines/<benchmark>/<runner>.toml` stores accepted measurements for one compatible hardware, operating-system, power, and browser-runner series. Normal runs do not modify these files.

Update a baseline only after measuring the exact recorded commit at least three times with the same toolchain, runner, power profile, and competing-load conditions. Review means, medians, confidence intervals, and outliers. A noisy or conflicting series is inconclusive and must not become a regression threshold.

Each native baseline records the Criterion slope point estimate and its 95% confidence interval, workload bytes or timed event count, sample counts, outliers, runner hardware, operating system, power policy, and the measurement commit. Browser baselines record each browser timing directly and must state when repeatability is inconclusive. Wall-clock values are comparable only within the same runner series. Criterion output under `target/criterion/` remains generated and ignored.
