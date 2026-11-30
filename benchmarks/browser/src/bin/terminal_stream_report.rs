//! Measures visible TUI catch-up and simulated foreground recovery through real isolated tmux.

use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context as _, Result, ensure};
use mimux_benchmarks::{
    comparison::{Comparison, Metric, Polarity},
    custom_report::{self, LaunchReport, ReportEnvelope, ReportIdentity},
    progress::Step,
    report_options::ReportOptions,
    statistics::measurement_f64,
};
use mimux_browser_benchmarks::{app, browser, console, handles, terminal};
use playwright_rs::{expect, protocol::CDPSession};
use serde::{Deserialize, Serialize};

#[path = "terminal_stream_report/fixture.rs"]
mod fixture;

const DIRECTORY: &str = ".artifacts/benchmarks/terminal-stream";
const SCHEMA_VERSION: u32 = 4;
const TERMINAL_COUNTS: [usize; 2] = [1, 10];
const ITERATIONS: usize = 12;
const METRICS: [Metric<Sample>; 3] = [
    Metric {
        name: "elapsed (ms)",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| sample.observation.elapsed_ms,
    },
    Metric {
        name: "output frames",
        polarity: Polarity::Neutral,
        budget: None,
        measure: |sample| measurement_f64(sample.observation.output_frames),
    },
    Metric {
        name: "renderer replacements",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| measurement_f64(sample.observation.renderer_replacements),
    },
];
const WARMUPS: usize = 2;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Workload {
    Typing,
    RedrawBurst,
    ForegroundConnected,
    ForegroundDisconnected,
    ForegroundUnresponsive,
    /// The connection open before the hide never answers again, while a new one does.
    ForegroundAbandoned,
}

impl Workload {
    const ALL: [Self; 6] = [
        Self::Typing,
        Self::RedrawBurst,
        Self::ForegroundConnected,
        Self::ForegroundDisconnected,
        Self::ForegroundUnresponsive,
        Self::ForegroundAbandoned,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::Typing => "typing",
            Self::RedrawBurst => "redraw burst",
            Self::ForegroundConnected => "foreground, connected",
            Self::ForegroundDisconnected => "foreground, disconnected",
            Self::ForegroundUnresponsive => "foreground, unresponsive",
            Self::ForegroundAbandoned => "foreground, abandoned",
        }
    }
}

#[derive(Deserialize, Serialize)]
struct Observation {
    elapsed_ms: f64,
    first_output_ms: Option<f64>,
    last_output_ms: Option<f64>,
    output_frames: u64,
    output_bytes: u64,
    socket_openings: u64,
    renderer_replacements: u64,
    frame_gap_ms_max: f64,
}

#[derive(Deserialize, Serialize)]
struct Sample {
    launch: usize,
    terminals: usize,
    workload: Workload,
    observation: Observation,
    browser_task_ms: f64,
    browser_script_ms: f64,
    browser_style_ms: f64,
    browser_layout_ms: f64,
    browser_heap_bytes: f64,
}

/// The release server a stream report measured, which may differ from the runner's revision.
#[derive(Clone, Deserialize, Serialize)]
struct ServedExecutable {
    server_executable: String,
    server_sha256: String,
}

impl ServedExecutable {
    fn inspect() -> Result<Self> {
        let path = app::server_exe().context("missing release server")?;
        let hash = std::process::Command::new("sha256sum")
            .arg(&path)
            .output()?;
        ensure!(hash.status.success(), "server executable hash failed");
        let server_sha256 = String::from_utf8(hash.stdout)?
            .split_whitespace()
            .next()
            .context("missing server executable hash")?
            .to_owned();
        Ok(Self {
            server_executable: path.display().to_string(),
            server_sha256,
        })
    }
}

type Report = ReportEnvelope<Sample, ServedExecutable>;

/// Measures typing, redraw, and foreground recovery for each terminal count.
struct TerminalStreamReport {
    browser_version: String,
    tmux_version: String,
    served_executable: ServedExecutable,
    /// Receives failure artifacts.
    directory: PathBuf,
}

impl LaunchReport for TerminalStreamReport {
    type Sample = Sample;
    type Workload = usize;
    type Details = ServedExecutable;

    fn identity(&self) -> ReportIdentity {
        ReportIdentity {
            name: "terminal-stream".to_owned(),
            directory: DIRECTORY,
            file_prefix: "",
            schema_version: SCHEMA_VERSION,
            workload: format!(
                "terminal-stream-v4:webtransport:udp-pause-850ms:output-frames:{}:{}:414x896:loopback:real-tmux:1,10-terminals:2-background-redraws-50ms:typing:128-screen-burst:foreground-250ms:closed-unresponsive-and-abandoned:probe-10ms:{ITERATIONS}-samples:{WARMUPS}-warmup",
                self.browser_version, self.tmux_version
            ),
        }
    }

    fn workloads(&self) -> &[usize] {
        &TERMINAL_COUNTS
    }

    fn workload_label(&self, terminals: &usize) -> String {
        format!("{terminals} terminals")
    }

    async fn measure(
        &self,
        step: &mut Step<'_>,
        launch: usize,
        terminals: &usize,
    ) -> Result<Vec<Sample>> {
        measure(step, &self.directory, launch, *terminals).await
    }

    fn details(&self) -> ServedExecutable {
        self.served_executable.clone()
    }

    fn compare(&self, comparison: &mut Comparison<'_, Report>) {
        for terminals in TERMINAL_COUNTS {
            for workload in Workload::ALL {
                comparison.metrics_by_launch(
                    &format!("{terminals} terminals, {}", workload.label()),
                    &METRICS,
                    |sample| sample.launch,
                    |report| workload_samples(report, terminals, workload),
                );
            }
        }
    }

    fn check_baseline(&self, baseline: &Report) -> Result<()> {
        check_baseline_samples(baseline)
    }
}

fn check_baseline_samples(report: &Report) -> Result<()> {
    let launches = report
        .samples
        .iter()
        .map(|sample| sample.launch)
        .max()
        .unwrap_or_default();
    ensure!(
        report.samples.len() == launches * TERMINAL_COUNTS.len() * Workload::ALL.len() * ITERATIONS,
        "terminal stream baseline has an incomplete sample set"
    );
    for launch in 1..=launches {
        for terminals in TERMINAL_COUNTS {
            for workload in Workload::ALL {
                ensure!(
                    report
                        .samples
                        .iter()
                        .filter(|sample| sample.launch == launch
                            && sample.terminals == terminals
                            && sample.workload == workload
                            && sample.observation.elapsed_ms >= 0.0
                            && sample.observation.output_frames > 0)
                        .count()
                        == ITERATIONS,
                    "terminal stream baseline has invalid samples"
                );
            }
        }
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let options = ReportOptions::parse_for("just bench-terminal-stream");
    let browser_version = browser::chromium_version().await?;
    let tmux = std::process::Command::new("tmux").arg("-V").output()?;
    ensure!(tmux.status.success(), "tmux version failed");
    let report = TerminalStreamReport {
        browser_version,
        tmux_version: String::from_utf8(tmux.stdout)?.trim().to_owned(),
        served_executable: ServedExecutable::inspect()?,
        directory: custom_report::workspace_root()?.join(DIRECTORY),
    };
    custom_report::run(&options, &[report]).await
}

fn workload_samples(report: &Report, terminals: usize, workload: Workload) -> Vec<&Sample> {
    report
        .samples
        .iter()
        .filter(|sample| sample.terminals == terminals && sample.workload == workload)
        .collect()
}

async fn measure(
    step: &mut Step<'_>,
    directory: &Path,
    launch: usize,
    terminals: usize,
) -> Result<Vec<Sample>> {
    step.phase("starting server");
    let workspace = tempfile::tempdir()?;
    let (mut options, _tmux) = fixture::create(workspace.path(), terminals)?;
    let log = workspace.path().join("server.log");
    options.log_path = Some(log.clone());
    let server = app::start(options).await?;
    let session = browser::open().await?;
    let errors = console::capture_errors(&session.page).await?;
    let outcome = measure_session(step, &session, &server, launch, terminals).await;
    if let Err(error) = &outcome {
        let failure = directory.join(format!("failure-{launch}-{terminals}"));
        fs::create_dir_all(&failure)?;
        fs::copy(log, failure.join("server.log"))?;
        fs::write(
            failure.join("error.txt"),
            format!(
                "{error:#}\nURL: {}\nConsole: {:#?}\n",
                session.page.url(),
                errors.messages()
            ),
        )?;
        fs::write(failure.join("page.html"), session.page.content().await?)?;
        session
            .page
            .screenshot_to_file(&failure.join("page.png"), None)
            .await?;
        step.eprintln(format!("failure artifacts: {}", failure.display()));
    }
    let close = session.close().await;
    let samples = outcome?;
    close?;
    errors.assert_silent()?;
    Ok(samples)
}

async fn measure_session(
    step: &mut Step<'_>,
    session: &browser::Session,
    server: &app::ServerProcess,
    launch: usize,
    terminals: usize,
) -> Result<Vec<Sample>> {
    let page = &session.page;
    page.add_init_script(include_str!("terminal_stream_report/observe.js"))
        .await?;
    server.authorize(page).await?;
    page.goto(&server.url("/terminal?term=stream-00"), None)
        .await?;
    step.phase("opening terminals");
    for index in (0..terminals).rev() {
        step.count(terminals - 1 - index, terminals);
        let name = format!("stream-{index:02}");
        page.locator(handles::terminal_tab(&name))
            .click(None)
            .await?;
        // The terminal in view before the click shows the same output and takes no more input.
        expect(page.locator(handles::active_terminal_host(&name)))
            .to_be_visible()
            .await?;
        terminal::expect_output_contains(page, "fixture ready").await?;
    }
    let host = page.locator(handles::TERM_HOST);
    expect(host.clone()).to_be_visible().await?;
    let cdp = session.context.new_cdp_session(page).await?;
    cdp.send("Performance.enable", None).await?;
    let mut samples = Vec::new();
    let mut sequence = 0;
    for workload in Workload::ALL {
        step.phase(workload.label());
        for iteration in 0..(WARMUPS + ITERATIONS) {
            step.count(iteration, WARMUPS + ITERATIONS);
            sequence += 1;
            let resume = prepare_background(page, server, workload).await?;
            let before = metrics(&cdp).await?;
            let command = format!(
                "{}{sequence:05}\n",
                if workload == Workload::RedrawBurst {
                    'B'
                } else {
                    'C'
                }
            );
            // Playwright has no xterm input, page lifecycle, or in-page timing bindings.
            let observation: Observation = host.evaluate("(host, args) => window.mimuxStreamBenchmark.measure(host, args.command, args.resume)", Some(serde_json::json!({ "command": command, "resume": resume }))).await?;
            let after = metrics(&cdp).await?;
            terminal::expect_output_contains(page, &format!("ready {sequence:05}")).await?;
            ensure!(
                observation.output_frames > 0,
                "the page observed no output frame of {}'s response {sequence:05}",
                workload.label()
            );
            if iteration >= WARMUPS {
                samples.push(Sample {
                    launch,
                    terminals,
                    workload,
                    observation,
                    browser_task_ms: (after[0] - before[0]) * 1000.0,
                    browser_script_ms: (after[1] - before[1]) * 1000.0,
                    browser_style_ms: (after[2] - before[2]) * 1000.0,
                    browser_layout_ms: (after[3] - before[3]) * 1000.0,
                    browser_heap_bytes: after[4],
                });
            }
        }
    }
    cdp.detach().await?;
    Ok(samples)
}

async fn prepare_background(
    page: &playwright_rs::Page,
    server: &app::ServerProcess,
    workload: Workload,
) -> Result<bool> {
    let script = match workload {
        Workload::Typing | Workload::RedrawBurst => return Ok(false),
        Workload::ForegroundConnected => "window.mimuxStreamBenchmark.hide()",
        Workload::ForegroundDisconnected => {
            "window.mimuxStreamBenchmark.hide(); window.mimuxStreamBenchmark.disconnect()"
        }
        Workload::ForegroundUnresponsive => {
            server.pause_streams(Duration::from_millis(850))?;
            "window.mimuxStreamBenchmark.hide()"
        }
        Workload::ForegroundAbandoned => {
            server.abandon_stream_connection()?;
            "window.mimuxStreamBenchmark.hide()"
        }
    };
    page.evaluate_expression(script).await?;
    tokio::time::sleep(Duration::from_millis(250)).await;
    Ok(true)
}

async fn metrics(cdp: &CDPSession) -> Result<[f64; 5]> {
    let response = cdp.send("Performance.getMetrics", None).await?;
    let metrics = response["result"]["metrics"]
        .as_array()
        .context("missing performance metrics")?;
    let mut values = [0.0; 5];
    for (index, name) in [
        "TaskDuration",
        "ScriptDuration",
        "RecalcStyleDuration",
        "LayoutDuration",
        "JSHeapUsedSize",
    ]
    .iter()
    .enumerate()
    {
        values[index] = metrics
            .iter()
            .find(|metric| metric["name"] == *name)
            .and_then(|metric| metric["value"].as_f64())
            .with_context(|| format!("missing {name}"))?;
    }
    Ok(values)
}
