//! Renderer benchmarks of terminal windows on a private display, run back to back.
//!
//! Every measurement launches its windows through a [`TerminalLauncher`] on a [`BenchDisplay`],
//! the oracle's Xvfb display or a private headless GNOME Shell, so Ghostty and Mimux take the same
//! measurements in one session: throughput is the time a program's output takes to
//! pass through the terminal, startup the time until the window maps and shows the program's
//! output, idle CPU the terminal's CPU time while nothing changes, input latency the time from a
//! synthetic key press to the next presented frame, and frame time the terminal's CPU time per
//! presented frame while a line redraws continuously. Each measurement runs every terminal before
//! the next measurement starts, alternating their order between runs and launches, so drift in the
//! host's load reaches every terminal alike. A measurement needing a feature a terminal lacks is
//! reported as unsupported for it.

use std::{
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context as _, Result, bail, ensure};
use mimux_terminal_engine::{GridSize, SurfaceLayout};
use serde::Serialize;

use crate::{
    appearance::Appearance,
    display_events::{OutputMarker, StartupTimes},
    fixture::Manifest,
    ghostty::write_script,
    stream::{StreamKind, throughput_stream},
};

/// The benchmark grid, Ghostty's default window size.
const GRID: (u16, u16) = (80, 24);
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(30);
const THROUGHPUT_TIMEOUT: Duration = Duration::from_secs(300);
/// A window is left this long after mapping before measurements begin.
const SETTLE: Duration = Duration::from_secs(2);
const FRAME_TIMEOUT: Duration = Duration::from_secs(1);
/// The pause between latency samples, so each press starts from an idle terminal.
const LATENCY_SAMPLE_GAP: Duration = Duration::from_millis(80);
/// How often the frame-time workload rewrites its line.
const REDRAW_INTERVAL: &str = "0.004";
/// The background the startup program erases the screen to.
const STARTUP_MARKER: OutputMarker = OutputMarker {
    red: 18,
    green: 52,
    blue: 86,
};

/// How each measurement is taken on a display that sees frames and keys as `observation` says,
/// recorded in the report beside its numbers.
fn methods(observation: &Observation) -> Methods {
    let Observation {
        startup,
        frames,
        key_press,
        next_frame,
    } = observation;
    Methods {
        order: "each measurement runs every terminal before the next measurement starts; \
                throughput runs and startup launches alternate which terminal goes first"
            .to_owned(),
        throughput: format!(
            "a fresh window per run waits {SETTLE:?} after mapping, then a bash script runs cat \
             on the generated stream and reads the answer to a cursor position report sent \
             after it; the time between the script's $EPOCHREALTIME stamps covers parsing \
             every byte"
        ),
        startup: (*startup).to_owned(),
        idle: format!(
            "a focused window showing a prompt waits {SETTLE:?}, then the scheduler's CPU time \
             of all the terminal's threads and its {frames} are counted over the window"
        ),
        input_latency: format!(
            "{key_press} into cat, which the line discipline echoes, timed to {next_frame}; \
             samples are {LATENCY_SAMPLE_GAP:?} apart, and a background redraw landing inside a \
             sample shortens it"
        ),
        frame_time: format!(
            "a bash loop rewrites one line every {REDRAW_INTERVAL} s; the terminal's CPU time \
             over the window divided by its {frames}, without and with an invented animated \
             custom shader"
        ),
    }
}
/// Shadertoy-style custom shader that animates scanlines and a vignette over the terminal.
const ANIMATED_SHADER: &str = "\
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    vec4 terminal = texture(iChannel0, uv);
    float scanline = 0.92 + 0.08 * sin(fragCoord.y * 3.14159 + iTime * 4.0);
    float vignette = smoothstep(1.2, 0.4, length(uv - 0.5) * 1.4);
    fragColor = vec4(terminal.rgb * scanline * vignette, terminal.a);
}
";

/// How much of each measurement to take.
#[derive(Clone, Copy, Debug)]
pub struct BenchOptions {
    pub stream_bytes: usize,
    pub throughput_runs: usize,
    pub startup_launches: usize,
    pub idle_window: Duration,
    pub latency_samples: usize,
    pub frame_window: Duration,
}

/// One session's measurements of every terminal, taken under the same conditions.
#[derive(Debug, Serialize)]
pub struct BenchReport {
    pub environment: String,
    pub host_cpu: String,
    pub host_logical_cpus: usize,
    pub measured_at_unix_seconds: u64,
    pub columns: u16,
    pub rows: u16,
    pub methods: Methods,
    pub terminals: Vec<TerminalReport>,
}

#[derive(Debug, Serialize)]
pub struct TerminalReport {
    pub terminal: String,
    pub throughput: Vec<ThroughputResult>,
    pub startup: StartupResult,
    pub idle: Vec<IdleResult>,
    /// Absent when the terminal lacks keyboard input.
    pub input_latency: Option<LatencyResult>,
    /// Only the shaders the terminal draws.
    pub frame_time: Vec<FrameTimeResult>,
    /// Measurements the terminal cannot take, and why.
    pub unsupported: Vec<Unsupported>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Methods {
    pub order: String,
    pub throughput: String,
    pub startup: String,
    pub idle: String,
    pub input_latency: String,
    pub frame_time: String,
}

#[derive(Debug, Serialize)]
pub struct ThroughputResult {
    pub stream: &'static str,
    pub bytes: usize,
    pub seconds: Vec<f64>,
    pub mebibytes_per_second_median: f64,
}

#[derive(Debug, Default, Serialize)]
pub struct StartupResult {
    pub window_mapped_milliseconds: Vec<f64>,
    pub output_shown_milliseconds: Vec<f64>,
    pub window_mapped_milliseconds_median: f64,
    pub output_shown_milliseconds_median: f64,
}

#[derive(Debug, Serialize)]
pub struct IdleResult {
    pub cursor: &'static str,
    pub window_seconds: f64,
    pub cpu_percent: f64,
    pub frames: u64,
}

#[derive(Debug, Serialize)]
pub struct LatencyResult {
    pub milliseconds: Vec<f64>,
    pub median: f64,
    pub p95: f64,
    pub max: f64,
}

#[derive(Debug, Serialize)]
pub struct FrameTimeResult {
    pub shader: &'static str,
    pub window_seconds: f64,
    pub frames: u64,
    pub frames_per_second: f64,
    pub cpu_milliseconds_per_frame: f64,
}

#[derive(Debug, Serialize)]
pub struct Unsupported {
    pub measurement: &'static str,
    pub reason: &'static str,
}

/// A capability some measurements need from the terminal under test.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TerminalFeature {
    /// Typed keys reach the program; key-to-frame latency needs it.
    KeyboardInput,
    /// `custom-shader` draws; the shader frame time needs it.
    CustomShaders,
}

/// How a display sees what the measurements time, in the words of the report's methods.
#[derive(Clone, Copy, Debug)]
pub struct Observation {
    /// From what startup is timed to what, for the methods' `startup`.
    pub startup: &'static str,
    /// What the display counts as presented frames, such as `Damage notifications`.
    pub frames: &'static str,
    /// How a key reaches the terminal, such as `an XTEST key press`.
    pub key_press: &'static str,
    /// What ends a key's latency, such as `the window's next Damage notification`.
    pub next_frame: &'static str,
}

/// A launched terminal whose window a [`BenchDisplay`] shows; dropping it stops the terminal.
pub trait BenchWindow {
    fn pid(&self) -> u32;

    /// Fails when the terminal has exited.
    fn ensure_running(&mut self) -> Result<()>;
}

/// Where the benchmarks open terminal windows, and how they see their frames and type into them.
pub trait BenchDisplay {
    type Window: BenchWindow;
    /// Reports one window's frames from its creation on.
    type FrameWatch;

    /// Where windows open and draw, for the report.
    fn environment(&self) -> String;

    fn observation(&self) -> Observation;

    /// Starts `command` with its output in `log` and waits until its window shows.
    fn launch(&mut self, command: &mut Command, log: &Path) -> Result<Self::Window>;

    /// Starts `command`, whose program fills the terminal with `marker`, and times its window's
    /// appearance and the first frame showing the marker, within `timeout`.
    fn launch_timed(
        &mut self,
        command: &mut Command,
        log: &Path,
        marker: OutputMarker,
        timeout: Duration,
    ) -> Result<(Self::Window, StartupTimes)>;

    /// Gives the terminal surface that fills `window`, laid out as `layout`, keyboard focus.
    fn focus(&mut self, window: &Self::Window, layout: SurfaceLayout) -> Result<()>;

    fn watch_frames(&mut self, window: &Self::Window) -> Result<Self::FrameWatch>;

    /// Counts the watched window's frames during `duration`, which starts now.
    fn count_frames(&mut self, watch: &Self::FrameWatch, duration: Duration) -> Result<u64>;

    /// Presses and releases `a` in the focused window, returning the time from the press to
    /// the watched window's next frame, or `None` when none came within `timeout`.
    fn key_to_frame(
        &mut self,
        watch: &Self::FrameWatch,
        timeout: Duration,
    ) -> Result<Option<Duration>>;

    /// Lets `duration` pass, handling what the display reports meanwhile.
    fn pause(&mut self, duration: Duration) -> Result<()>;
}

/// Opens a terminal under test; Ghostty and Mimux implement it.
pub trait TerminalLauncher {
    /// The terminal's name in reports, such as `Ghostty 1.4.0`.
    fn name(&self) -> String;

    /// The command that opens one `grid` window reading the configuration file `appearance`
    /// and running the executable `script`; `directory` takes any other files it needs.
    fn command(
        &self,
        directory: &Path,
        grid: GridSize,
        appearance: &Path,
        script: &Path,
    ) -> Result<Command>;

    /// Why the terminal cannot take measurements that need `feature`; `None` when it can.
    fn unsupported(&self, _feature: TerminalFeature) -> Option<&'static str> {
        None
    }
}

/// The custom shader a frame-time window draws with, named in the report.
#[derive(Clone, Copy)]
struct FrameShader {
    name: &'static str,
    /// `None` draws without a custom shader.
    source: Option<&'static str>,
}

/// A terminal launch the benchmarks prepared: its configuration, command, and log.
struct Prepared {
    appearance: Appearance,
    command: Command,
    log: PathBuf,
}

/// The benchmarks for some terminals, configured like the oracle fixtures on a [`GRID`] window.
pub struct Bench<'a> {
    /// Measured in this order, which alternates between runs where the method says so.
    pub terminals: &'a [&'a dyn TerminalLauncher],
    pub manifest: &'a Manifest,
    /// Receives configurations, scripts, streams, and logs.
    pub work: &'a Path,
}

impl Bench<'_> {
    pub fn run<D: BenchDisplay>(
        &self,
        display: &mut D,
        options: BenchOptions,
    ) -> Result<BenchReport> {
        let mut reports: Vec<TerminalReport> = self
            .terminals
            .iter()
            .map(|terminal| TerminalReport {
                terminal: terminal.name(),
                throughput: Vec::new(),
                startup: StartupResult::default(),
                idle: Vec::new(),
                input_latency: None,
                frame_time: Vec::new(),
                unsupported: Vec::new(),
            })
            .collect();
        for kind in StreamKind::ALL {
            println!("throughput: {}", kind.name());
            for (report, result) in reports
                .iter_mut()
                .zip(self.throughput(display, kind, options)?)
            {
                report.throughput.push(result);
            }
        }
        println!("startup: {} launches", options.startup_launches);
        for (report, result) in reports
            .iter_mut()
            .zip(self.startup(display, options.startup_launches)?)
        {
            report.startup = result;
        }
        for (cursor, blink) in [("steady", false), ("blinking", true)] {
            for (index, terminal) in self.terminals.iter().enumerate() {
                println!(
                    "idle: {cursor} cursor in {} for {:?}",
                    terminal.name(),
                    options.idle_window
                );
                let result = self.idle(display, index, cursor, blink, options.idle_window)?;
                reports[index].idle.push(result);
            }
        }
        for (index, terminal) in self.terminals.iter().enumerate() {
            let report = &mut reports[index];
            if let Some(reason) = terminal.unsupported(TerminalFeature::KeyboardInput) {
                report.unsupported.push(Unsupported {
                    measurement: "key-to-frame latency",
                    reason,
                });
                continue;
            }
            println!(
                "input latency: {} samples in {}",
                options.latency_samples,
                terminal.name()
            );
            report.input_latency =
                Some(self.input_latency(display, index, options.latency_samples)?);
        }
        for (shader, source) in [("none", None), ("animated", Some(ANIMATED_SHADER))] {
            for (index, report) in reports.iter_mut().enumerate() {
                let shader = FrameShader {
                    name: shader,
                    source,
                };
                self.record_frame_time(display, report, index, shader, options.frame_window)?;
            }
        }
        Ok(BenchReport {
            environment: display.environment(),
            host_cpu: host_cpu(),
            host_logical_cpus: thread::available_parallelism().map_or(0, usize::from),
            measured_at_unix_seconds: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_secs()),
            columns: GRID.0,
            rows: GRID.1,
            methods: methods(&display.observation()),
            terminals: reports,
        })
    }

    /// The terminals' indexes in run `run`'s order: each run starts one terminal later.
    fn order(&self, run: usize) -> impl Iterator<Item = usize> {
        let count = self.terminals.len();
        (0..count).map(move |offset| (run + offset) % count)
    }

    /// Writes the shared appearance with `lines` added and the executable `script` for terminal
    /// `index`, and prepares its command that runs them.
    fn prepare(
        &self,
        index: usize,
        name: &str,
        lines: &[String],
        script: &str,
    ) -> Result<Prepared> {
        let directory = self.work.join(format!("terminal-{index}")).join(name);
        fs::create_dir_all(&directory)?;
        let grid = GridSize::new(
            GRID.0.try_into().context("the grid has columns")?,
            GRID.1.try_into().context("the grid has rows")?,
        );
        let appearance = Appearance::new(self.manifest, grid, lines)?;
        let appearance_path = directory.join("appearance.conf");
        let script_path = directory.join("run");
        fs::write(&appearance_path, &appearance.text)?;
        write_script(&script_path, script)?;
        let command =
            self.terminals[index].command(&directory, grid, &appearance_path, &script_path)?;
        Ok(Prepared {
            appearance,
            command,
            log: directory.join("terminal.log"),
        })
    }

    fn launch<D: BenchDisplay>(display: &mut D, prepared: &mut Prepared) -> Result<D::Window> {
        display.launch(&mut prepared.command, &prepared.log)
    }

    /// Times each terminal's runs of `cat` writing the stream; see [`Self::throughput_run`].
    fn throughput<D: BenchDisplay>(
        &self,
        display: &mut D,
        kind: StreamKind,
        options: BenchOptions,
    ) -> Result<Vec<ThroughputResult>> {
        let stream = throughput_stream(kind, options.stream_bytes);
        let directory = self.work.join(format!("throughput-{}", kind.name()));
        fs::create_dir_all(&directory)?;
        let stream_path = directory.join("stream.vt");
        fs::write(&stream_path, &stream)?;
        let mut seconds = vec![Vec::with_capacity(options.throughput_runs); self.terminals.len()];
        for run in 0..options.throughput_runs {
            for index in self.order(run) {
                seconds[index].push(self.throughput_run(
                    display,
                    index,
                    kind,
                    &stream_path,
                    run,
                )?);
            }
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "stream sizes stay far below 2^52 bytes"
        )]
        let mebibytes = stream.len() as f64 / f64::from(1 << 20);
        Ok(seconds
            .into_iter()
            .map(|seconds| ThroughputResult {
                stream: kind.name(),
                bytes: stream.len(),
                mebibytes_per_second_median: mebibytes / median(&seconds),
                seconds,
            })
            .collect())
    }

    /// Times terminal `index`'s `cat` of `stream` until it answers a cursor report queued after
    /// it, so the time covers parsing every byte; it starts once the window has settled.
    fn throughput_run<D: BenchDisplay>(
        &self,
        display: &mut D,
        index: usize,
        kind: StreamKind,
        stream: &Path,
        run: usize,
    ) -> Result<f64> {
        let name = format!("throughput-{}-{run}", kind.name());
        let directory = self.work.join(format!("terminal-{index}")).join(&name);
        fs::create_dir_all(&directory)?;
        let go = directory.join("go");
        let result = directory.join("result");
        let script = format!(
            "#!/bin/bash\n\
             stty -opost -icanon -echo min 1 time 0\n\
             until [[ -e '{go}' ]]; do sleep 0.01; done\n\
             start=$EPOCHREALTIME\n\
             cat '{stream}'\n\
             printf '\\033[6n'\n\
             IFS= read -r -s -d R _\n\
             end=$EPOCHREALTIME\n\
             printf '%s %s\\n' \"$start\" \"$end\" >'{result}.partial'\n\
             mv '{result}.partial' '{result}'\n\
             exec sleep 600\n",
            go = go.display(),
            stream = stream.display(),
            result = result.display(),
        );
        let mut prepared = self.prepare(index, &name, &[], &script)?;
        let mut window = Self::launch(display, &mut prepared)?;
        thread::sleep(SETTLE);
        fs::write(&go, b"")?;
        let deadline = Instant::now() + THROUGHPUT_TIMEOUT;
        while !result.exists() {
            window.ensure_running()?;
            ensure!(
                Instant::now() < deadline,
                "{} did not consume the {} stream within {THROUGHPUT_TIMEOUT:?}",
                self.terminals[index].name(),
                kind.name()
            );
            thread::sleep(Duration::from_millis(20));
        }
        elapsed_seconds(&fs::read_to_string(&result)?)
    }

    /// Times each launch until the window maps and until a frame shows the program's output,
    /// a screen the program erases to [`STARTUP_MARKER`].
    fn startup<D: BenchDisplay>(
        &self,
        display: &mut D,
        launches: usize,
    ) -> Result<Vec<StartupResult>> {
        let OutputMarker { red, green, blue } = STARTUP_MARKER;
        let script = format!(
            "#!/bin/sh\nprintf '\\033[48;2;{red};{green};{blue}m\\033[2J'\nexec sleep 600\n"
        );
        let mut prepared = (0..self.terminals.len())
            .map(|index| self.prepare(index, "startup", &[], &script))
            .collect::<Result<Vec<_>>>()?;
        let mut samples: Vec<Vec<StartupTimes>> =
            vec![Vec::with_capacity(launches); self.terminals.len()];
        for launch in 0..launches {
            for index in self.order(launch) {
                let Prepared { command, log, .. } = &mut prepared[index];
                let (window, times) =
                    display.launch_timed(command, log, STARTUP_MARKER, LAUNCH_TIMEOUT)?;
                samples[index].push(times);
                drop(window);
            }
        }
        Ok(samples
            .iter()
            .map(|samples| {
                let milliseconds = |pick: fn(&StartupTimes) -> Duration| -> Vec<f64> {
                    samples
                        .iter()
                        .map(|times| pick(times).as_secs_f64() * 1000.0)
                        .collect()
                };
                let window_mapped = milliseconds(|times| times.window_mapped);
                let output_shown = milliseconds(|times| times.output_shown);
                StartupResult {
                    window_mapped_milliseconds_median: median(&window_mapped),
                    output_shown_milliseconds_median: median(&output_shown),
                    window_mapped_milliseconds: window_mapped,
                    output_shown_milliseconds: output_shown,
                }
            })
            .collect())
    }

    fn idle<D: BenchDisplay>(
        &self,
        display: &mut D,
        index: usize,
        cursor: &'static str,
        blink: bool,
        window_duration: Duration,
    ) -> Result<IdleResult> {
        let lines = [format!("cursor-style-blink = {blink}")];
        let script = "#!/bin/sh\nprintf 'idle terminal\\r\\n$ '\nexec sleep 600\n";
        let mut prepared = self.prepare(index, &format!("idle-{cursor}"), &lines, script)?;
        let window = Self::launch(display, &mut prepared)?;
        display.focus(&window, prepared.appearance.layout)?;
        thread::sleep(SETTLE);
        let load = measure_load(display, &window, window_duration)?;
        Ok(IdleResult {
            cursor,
            window_seconds: load.elapsed.as_secs_f64(),
            cpu_percent: load.cpu.as_secs_f64() / load.elapsed.as_secs_f64() * 100.0,
            frames: load.frames,
        })
    }

    /// Types into `cat`, so the line discipline echoes each key, and times the next frame.
    fn input_latency<D: BenchDisplay>(
        &self,
        display: &mut D,
        index: usize,
        samples: usize,
    ) -> Result<LatencyResult> {
        let mut prepared = self.prepare(index, "latency", &[], "#!/bin/sh\nexec cat\n")?;
        let window = Self::launch(display, &mut prepared)?;
        display.focus(&window, prepared.appearance.layout)?;
        thread::sleep(SETTLE);
        let milliseconds = measure_input_latency(display, &window, samples)?;
        Ok(LatencyResult {
            median: median(&milliseconds),
            p95: percentile(&milliseconds, 0.95),
            max: milliseconds.iter().copied().fold(0.0, f64::max),
            milliseconds,
        })
    }

    /// Measures terminal `index`'s frame time with `shader` into `report`, or records why it
    /// cannot draw the shader.
    fn record_frame_time<D: BenchDisplay>(
        &self,
        display: &mut D,
        report: &mut TerminalReport,
        index: usize,
        shader: FrameShader,
        window_duration: Duration,
    ) -> Result<()> {
        let terminal = self.terminals[index];
        if shader.source.is_some()
            && let Some(reason) = terminal.unsupported(TerminalFeature::CustomShaders)
        {
            report.unsupported.push(Unsupported {
                measurement: "frame time with the animated custom shader",
                reason,
            });
            return Ok(());
        }
        println!(
            "frame time: {} shader in {} for {window_duration:?}",
            shader.name,
            terminal.name()
        );
        let result = self.frame_time(display, index, shader, window_duration)?;
        report.frame_time.push(result);
        Ok(())
    }

    /// Rewrites one line every [`REDRAW_INTERVAL`] seconds, faster than frames present, and
    /// divides the terminal's CPU time by the frames it presented.
    fn frame_time<D: BenchDisplay>(
        &self,
        display: &mut D,
        index: usize,
        shader: FrameShader,
        window_duration: Duration,
    ) -> Result<FrameTimeResult> {
        let name = format!("frame-time-{}", shader.name);
        let directory = self.work.join(format!("terminal-{index}")).join(&name);
        fs::create_dir_all(&directory)?;
        let mut lines = Vec::new();
        if let Some(source) = shader.source {
            let path = directory.join("shader.glsl");
            fs::write(&path, source)?;
            lines.push(format!("custom-shader = {}", path.display()));
            lines.push("custom-shader-animation = always".to_owned());
        }
        // `read -t` on a FIFO nobody writes waits without starting a process per line.
        let script = format!(
            "#!/bin/bash\n\
             stty -opost\n\
             fifo='{fifo}'\n\
             mkfifo \"$fifo\"\n\
             exec 3<>\"$fifo\"\n\
             line=0\n\
             while :; do\n\
             printf '\\r\\033[2Kframe %08d ░▒▓█ redraw' \"$line\"\n\
             line=$((line + 1))\n\
             read -r -t {REDRAW_INTERVAL} -u 3 _\n\
             done\n",
            fifo = directory.join("wait").display(),
        );
        let mut prepared = self.prepare(index, &name, &lines, &script)?;
        let window = Self::launch(display, &mut prepared)?;
        thread::sleep(SETTLE);
        let load = measure_load(display, &window, window_duration)?;
        ensure!(
            load.frames > 0,
            "{} presented no frames while redrawing",
            self.terminals[index].name()
        );
        #[expect(
            clippy::cast_precision_loss,
            reason = "frame counts stay far below 2^52"
        )]
        let frame_count = load.frames as f64;
        Ok(FrameTimeResult {
            shader: shader.name,
            window_seconds: load.elapsed.as_secs_f64(),
            frames: load.frames,
            frames_per_second: frame_count / load.elapsed.as_secs_f64(),
            cpu_milliseconds_per_frame: load.cpu.as_secs_f64() * 1000.0 / frame_count,
        })
    }
}

/// What a window cost over a measured stretch of time.
#[derive(Clone, Copy, Debug)]
pub struct WindowLoad {
    pub elapsed: Duration,
    /// CPU time of the window's process, every thread included.
    pub cpu: Duration,
    pub frames: u64,
}

/// Counts `window`'s presented frames and its process's CPU time over `duration`.
pub fn measure_load<D: BenchDisplay>(
    display: &mut D,
    window: &D::Window,
    duration: Duration,
) -> Result<WindowLoad> {
    let watch = display.watch_frames(window)?;
    let cpu_before = process_cpu_time(window.pid())?;
    let started = Instant::now();
    let frames = display.count_frames(&watch, duration)?;
    let elapsed = started.elapsed();
    let cpu = process_cpu_time(window.pid())?.saturating_sub(cpu_before);
    Ok(WindowLoad {
        elapsed,
        cpu,
        frames,
    })
}

/// Presses `a` `samples` times into `window`, which must have keyboard focus and show typed
/// keys, and returns the milliseconds from each press to the next presented frame.
pub fn measure_input_latency<D: BenchDisplay>(
    display: &mut D,
    window: &D::Window,
    samples: usize,
) -> Result<Vec<f64>> {
    let watch = display.watch_frames(window)?;
    let mut milliseconds = Vec::with_capacity(samples);
    for _ in 0..samples {
        let Some(latency) = display.key_to_frame(&watch, FRAME_TIMEOUT)? else {
            bail!("no frame followed a key press within {FRAME_TIMEOUT:?}");
        };
        milliseconds.push(latency.as_secs_f64() * 1000.0);
        display.pause(LATENCY_SAMPLE_GAP)?;
    }
    Ok(milliseconds)
}

impl BenchReport {
    /// A plain-text table with one column per terminal, then what each could not measure.
    #[must_use]
    pub fn summary(&self) -> String {
        let mut rows: Vec<(String, Vec<String>)> = Vec::new();
        let mut row = |label: String, cell: &dyn Fn(&TerminalReport) -> String| {
            rows.push((label, self.terminals.iter().map(cell).collect()));
        };
        row("terminal".to_owned(), &|report| report.terminal.clone());
        for kind in StreamKind::ALL {
            let stream = kind.name();
            row(format!("throughput {stream} (MiB/s, median)"), &|report| {
                report.throughput_cell(stream)
            });
        }
        row(
            "startup to window mapped (ms, median)".to_owned(),
            &|report| format!("{:.1}", report.startup.window_mapped_milliseconds_median),
        );
        row(
            "startup to output shown (ms, median)".to_owned(),
            &|report| format!("{:.1}", report.startup.output_shown_milliseconds_median),
        );
        for cursor in ["steady", "blinking"] {
            row(
                format!("idle, {cursor} cursor (CPU %, frames)"),
                &|report| report.idle_cell(cursor),
            );
        }
        row(
            "key to frame (ms, median / p95)".to_owned(),
            &TerminalReport::latency_cell,
        );
        for shader in ["none", "animated"] {
            row(
                format!("frame, {shader} shader (CPU ms/frame, fps)"),
                &|report| report.frame_cell(shader),
            );
        }
        let label_width = rows.iter().map(|(label, _)| label.len()).max().unwrap_or(0);
        let cell_width = rows
            .iter()
            .flat_map(|(_, cells)| cells.iter().map(|cell| cell.chars().count()))
            .max()
            .unwrap_or(0);
        let mut text = format!(
            "{}x{} cells on {} ({} logical CPUs)\n",
            self.columns, self.rows, self.host_cpu, self.host_logical_cpus
        );
        // Writing to a String cannot fail.
        for (label, cells) in &rows {
            let _ = write!(text, "{label:<label_width$}");
            for cell in cells {
                let _ = write!(text, "  {cell:>cell_width$}");
            }
            text.push('\n');
        }
        for report in &self.terminals {
            for unsupported in &report.unsupported {
                let _ = writeln!(
                    text,
                    "{} cannot measure {}: {}",
                    report.terminal, unsupported.measurement, unsupported.reason
                );
            }
        }
        text
    }
}

/// The summary's cells; an absent result reads as unsupported or empty.
impl TerminalReport {
    fn throughput_cell(&self, stream: &str) -> String {
        self.throughput
            .iter()
            .find(|result| result.stream == stream)
            .map_or_else(String::new, |result| {
                format!("{:.1}", result.mebibytes_per_second_median)
            })
    }

    fn idle_cell(&self, cursor: &str) -> String {
        self.idle
            .iter()
            .find(|result| result.cursor == cursor)
            .map_or_else(String::new, |result| {
                format!("{:.2}%, {}", result.cpu_percent, result.frames)
            })
    }

    fn latency_cell(&self) -> String {
        self.input_latency.as_ref().map_or_else(
            || "unsupported".to_owned(),
            |latency| format!("{:.2} / {:.2}", latency.median, latency.p95),
        )
    }

    fn frame_cell(&self, shader: &str) -> String {
        self.frame_time
            .iter()
            .find(|result| result.shader == shader)
            .map_or_else(
                || "unsupported".to_owned(),
                |result| {
                    format!(
                        "{:.2}, {:.1}",
                        result.cpu_milliseconds_per_frame, result.frames_per_second
                    )
                },
            )
    }
}

/// Parses the script's `$EPOCHREALTIME` start and end into elapsed seconds.
fn elapsed_seconds(text: &str) -> Result<f64> {
    let mut fields = text.split_whitespace().map(str::parse::<f64>);
    let (Some(Ok(start)), Some(Ok(end))) = (fields.next(), fields.next()) else {
        bail!("the throughput script wrote `{}`", text.trim());
    };
    ensure!(end > start, "the throughput script's clock went backwards");
    Ok(end - start)
}

/// CPU time of every thread of `pid`, from the scheduler's nanosecond accounting.
fn process_cpu_time(pid: u32) -> Result<Duration> {
    let mut total = 0_u64;
    for task in fs::read_dir(format!("/proc/{pid}/task"))
        .with_context(|| format!("reading the threads of process {pid}"))?
    {
        let schedstat = match fs::read_to_string(task?.path().join("schedstat")) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error).context("reading a thread's CPU time"),
        };
        let runtime: u64 = schedstat
            .split_whitespace()
            .next()
            .context("schedstat has no runtime")?
            .parse()
            .context("parsing a thread's CPU time")?;
        total = total.saturating_add(runtime);
    }
    Ok(Duration::from_nanos(total))
}

fn host_cpu() -> String {
    fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|text| {
            text.lines()
                .find_map(|line| line.strip_prefix("model name"))
                .and_then(|rest| rest.split_once(':'))
                .map(|(_, name)| name.trim().to_owned())
        })
        .unwrap_or_else(|| "an unknown CPU".to_owned())
}

fn median(values: &[f64]) -> f64 {
    percentile(values, 0.5)
}

/// The nearest-rank percentile, `fraction` from 0 to 1, of `values`; 0 when empty.
fn percentile(values: &[f64], fraction: f64) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "the rank lies between 1 and the sample count"
    )]
    let rank = (fraction * sorted.len() as f64).ceil().max(1.0) as usize;
    sorted.get(rank - 1).copied().unwrap_or(0.0)
}

/// Writes the report as JSON, replacing `path` only once the file is complete.
pub fn write_report(path: &Path, report: &BenchReport) -> Result<()> {
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory)
            .with_context(|| format!("creating {}", directory.display()))?;
    }
    let partial = path.with_extension("json.partial");
    fs::write(&partial, serde_json::to_string_pretty(report)? + "\n")
        .with_context(|| format!("writing {}", partial.display()))?;
    fs::rename(&partial, path).with_context(|| format!("writing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_use_the_nearest_rank() {
        let values = [4.0, 1.0, 3.0, 2.0];
        assert!((median(&values) - 2.0).abs() < f64::EPSILON);
        assert!((percentile(&values, 0.95) - 4.0).abs() < f64::EPSILON);
        assert!((percentile(&values, 0.0) - 1.0).abs() < f64::EPSILON);
        assert!(percentile(&[], 0.5).abs() < f64::EPSILON);
    }

    #[test]
    fn throughput_results_parse_epoch_realtime_pairs() {
        let seconds = elapsed_seconds("100.250000 101.750000\n").unwrap();
        assert!((seconds - 1.5).abs() < 1e-9);
        assert!(elapsed_seconds("101.0 100.0").is_err());
        assert!(elapsed_seconds("garbage").is_err());
    }
}
