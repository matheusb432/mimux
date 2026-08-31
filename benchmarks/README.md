# Terminal benchmarks

The `mimux-benchmarks` package owns deterministic Criterion workloads for quick-read ingestion, the terminal bridge, the client transport state machine, and the terminal wire protocol. Benchmark support is kept out of the default workspace build; compile every target with:

```bash
cargo check -p mimux-benchmarks --all-targets
```

Create or replace the machine-local Criterion baseline, then compare against it:

```bash
just bench terminal-quick-read --update
just bench terminal-quick-read
just bench terminal-quick-read tmux-popup/wrapped-path --quick
```

The optional target defaults to `all`. The optional case is forwarded as an exact Criterion filter,
and `--quick` asks Criterion to stop once it reaches statistical significance. Every generated
Criterion artifact lives under `.artifacts/benchmarks/criterion`.

The native cases measure these production boundaries:

| Target | Cases | Boundary |
| -- | -- | -- |
| `terminal-quick-read` | `path-free/4k`, `ansi-path/single-chunk`, `tmux-popup/wrapped-path`, `tmux-popup/32-chunks` | `TerminalQuickReadIngestor::ingest(&[u8])` over prebuilt terminal bytes |
| `terminal-bridge` | `pty-output/4k`, `pty-output/32x4k` | `mimux-server` PTY bytes becoming bounded peer frames |
| `terminal-transport` | `reconnect-cycle`, `heartbeat-cycle` | `mimux-transport::ConnCore` connection lifecycle |
| `terminal-wire` | raw and Protobuf data at 1 B, 64 B, 8 KiB, and 64 KiB; lifecycle controls | terminal envelope serialization and decoding without WebSocket, PTY, or renderer work |

The tmux popup workload is a bounded slice of an attached tmux 3.4 client capture. The client used
`TERM=xterm-256color` at 42 columns by 12 rows; the popup was 36 columns by 8 rows and printed the
same application source path as the main-pane correctness fixture. The slice contains only the
cursor-addressed wrapped path and its first following control boundary. The 32-chunk workload
replays that capture 31 times through evenly partitioned, deliberately unaligned chunks. Fixture
construction and candidate-count checks run before Criterion starts timing.

## Paired transport report

The release-mode transport runner compares the retired raw binary WebSocket with the Protobuf
WebSocket through the same production PTY bridge and an isolated `cat` process:

```bash
just bench-transport --update
just bench-transport
```

The only runner option is `--update`. A normal run requires a compatible local baseline before it
starts measuring. Each case alternates raw and Protobuf order across three independent launches.
The fixed workloads are 1,000 sequential 64-byte echo exchanges and a 32 MiB transfer in 8 KiB
input chunks. Exact-byte probes run outside the timed and allocation-counted intervals.

The runner records raw latency samples, wall time, throughput inputs, process CPU time, Rust
allocation operations and bytes, and sampled peak RSS for the worker plus its PTY child. Its typed,
versioned reports live at `.artifacts/benchmarks/current.json` and
`.artifacts/benchmarks/baseline.json`; both are machine-specific and ignored by Git. The MUX-0169
findings report in the same directory explains the accepted budgets and measured caveats.

The allocation budget concerns payload-owning copies, not every small allocator operation. The
report therefore compares allocated bytes above raw against one payload allocation per directional
data envelope, plus a fixed 64-byte allowance for non-payload envelope bookkeeping. Raw operation
counts remain available in every sample so the proxy can be audited.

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

The browser cases use fresh xterm instances, deterministic ANSI payloads, bounded batches, and three independent runs. They require xterm's DOM row container and report write-callback latency, animation-frame delay, total latency, throughput, renderer, and repeatability statistics. The browser engine is part of the runner identity. `MIMUX_BROWSER=webkit` measures the WebKit series separately.

## Baselines

The `local` Criterion baseline under `.artifacts/benchmarks/criterion` stores accepted native
measurements for one compatible hardware, operating-system, and power-policy series. Normal native
runs compare against it without replacing it. Browser and custom transport baselines retain their
separate typed report formats.

Update a baseline only after measuring the exact recorded commit at least three times with the same toolchain, runner, power profile, and competing-load conditions. Review means, medians, confidence intervals, and outliers. A noisy or conflicting series is inconclusive and must not become a regression threshold.

Each native measurement reports the Criterion slope point estimate and its 95% confidence interval,
sample counts, and outliers. Measurement reports must also record workload bytes or timed event
count, runner hardware, operating system, power policy, and the measured commit. Browser baselines
record each browser timing directly and must state when repeatability is inconclusive. Wall-clock
values are comparable only within the same runner series.
