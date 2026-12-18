# Terminal benchmarks

`mimux-benchmarks` uses Criterion to measure quick-read ingestion, the client transport state machine and the terminal wire protocol with repeatable inputs. The default workspace build skips the benchmarks. Check all targets explicitly.

```bash
cargo check -p mimux-benchmarks --all-targets
```

Create or replace the machine-local Criterion baseline, then compare against it:

```bash
just bench terminal-quick-read --update
just bench terminal-quick-read
just bench terminal-quick-read ansi-path/single-chunk --quick
```

The optional target defaults to `all`. The optional case is forwarded as an exact Criterion filter,
and `--quick` asks Criterion to stop once it reaches statistical significance. Every generated
Criterion artifact lives under `.artifacts/benchmarks/criterion`.

| Target | Cases | Boundary |
| -- | -- | -- |
| `terminal-quick-read` | `path-free/4k`, `ansi-path/single-chunk` | `TerminalQuickReadIngestor::ingest(&[u8])` over prebuilt terminal bytes |
| `terminal-transport` | `reconnect-cycle` | `mimux-transport::ConnCore` connection lifecycle |
| `terminal-wire` | raw and Protobuf data at 1 B, 64 B, 8 KiB, and 64 KiB; lifecycle controls | terminal frame serialization and decoding without stream framing, PTY, or renderer work |

## Terminal stream report

The stream runner in `mimux-browser-benchmarks` runs the release client in Chromium against the release server. Each WebTransport stream connects to an isolated tmux session.

```bash
just bench-terminal-stream --update
just bench-terminal-stream
```

Use `--launches N` for 2 to 10 launches. The default is 3. Without `--update`, the runner checks the local baseline before measuring and lists any incompatible fields.
Each launch tests typing, a burst of redraws and returning to the foreground with 1 and 10 terminals open. The recovery cases cover connected, closed, unresponsive and abandoned streams. The runner's compatibility string records the parameters.

Each sample records elapsed and first-output time, output frames and bytes, stream openings,
renderer replacements, the largest frame gap, browser task, script, style, and layout time, and the
JS heap. Output frames and bytes count every open terminal's output as received, still compressed,
without each stream's opening hello; a rare compressed control frame counts too. A sample without
any output frame fails the run. Reports live at
`.artifacts/benchmarks/terminal-stream/current.json` and `baseline.json` together with the served
executable hash; both are machine-specific and ignored by Git. Set `MIMUX_SERVER_EXE` to compare a
preserved release server with its embedded client.

## Browser measurement

The recipe builds the release server and client, then measures parsing and rendering with the same xterm.js bundle the browser uses.

```bash
MIMUX_BROWSER=chromium just bench-browser --fast
MIMUX_BROWSER=chromium just bench-browser write/64k
MIMUX_BROWSER=chromium just bench-browser
```

After building the app and installing the browser, you can also run the benchmark directly with Cargo.

```bash
MIMUX_BROWSER=chromium cargo bench -p mimux-browser-benchmarks --bench terminal_xterm
```

The browser cases use fresh xterm instances, deterministic ANSI payloads, bounded batches, and three independent runs. They require xterm's DOM row container and report write-callback latency, animation-frame delay, total latency, throughput, renderer, and repeatability statistics. The browser engine is part of the runner identity. `MIMUX_BROWSER=webkit` measures the WebKit series separately.

## Baselines

The `local` Criterion baseline under `.artifacts/benchmarks/criterion` stores accepted native
measurements for one compatible hardware, operating-system, and power-policy series. Normal native
runs compare against it without replacing it. Browser and terminal stream baselines retain their
separate typed report formats.

Update a baseline only after measuring the exact recorded commit at least three times with the same toolchain, runner, power profile, and competing-load conditions. Review means, medians, confidence intervals, and outliers. A noisy or conflicting series is inconclusive and must not become a regression threshold.

Each native measurement reports the Criterion slope point estimate and its 95% confidence interval,
sample counts, and outliers. Measurement reports must also record workload bytes or timed event
count, runner hardware, operating system, power policy, and the measured commit. Browser baselines
record each browser timing directly and must state when repeatability is inconclusive. Wall-clock
values are comparable only within the same runner series.
