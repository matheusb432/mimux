//! Measures terminal bytes and visible input response over an isolated, impaired QUIC link.

use std::{cell::Cell, fs, time::Duration};

use anyhow::{Context as _, Result, ensure};
use mimux_benchmarks::{
    budget::Budget,
    comparison::{Comparison, Metric, Polarity},
    custom_report::{self, LaunchReport, ReportEnvelope, ReportIdentity},
    progress::Step,
    report_options::ReportOptions,
    statistics::measurement_f64,
};
use mimux_browser_benchmarks::{
    app, browser, console, handles,
    stream_network::{StreamLink, StreamTraffic},
    terminal,
};
use serde::{Deserialize, Serialize};

#[path = "terminal_stream_report/fixture.rs"]
mod fixture;

const DIRECTORY: &str = ".artifacts/benchmarks/terminal-network";
const ITERATIONS: usize = 4;
const WORKLOADS: [Workload; 7] = [
    Workload::Loopback,
    Workload::Bandwidth,
    Workload::Latency,
    Workload::Loss,
    Workload::HiddenTab,
    Workload::HiddenPage,
    Workload::PageResume,
];
/// Longer than the client's tab and page grace periods, so a current client has detached.
const HIDDEN_TAB_SETTLE: Duration = Duration::from_secs(35);
const HIDDEN_PAGE_SETTLE: Duration = Duration::from_secs(25);
const HIDDEN_WINDOW: Duration = Duration::from_secs(10);
/// Shorter than the page grace period, so the stream survives and only its probe is measured.
const PAGE_RESUME_HIDDEN: Duration = Duration::from_secs(3);
/// The fixture session that redraws continuously; the first one stays idle.
const BUSY_SESSION: &str = "stream-01";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
enum Workload {
    Loopback,
    Bandwidth,
    Latency,
    Loss,
    /// A busy session hidden behind another tab, measured after its grace period.
    HiddenTab,
    /// A busy session on a hidden page, measured after the page grace period.
    HiddenPage,
    /// A short app switch over a cellular round trip, which a resume probe should survive.
    PageResume,
}

impl Workload {
    const fn settings(self) -> StreamLink {
        StreamLink {
            bytes_per_second: match self {
                Self::Bandwidth | Self::Loss => 32 * 1024,
                _ => 0,
            },
            delay_ms: match self {
                Self::Latency | Self::Loss => 60,
                Self::PageResume => 150,
                _ => 0,
            },
            loss_per_thousand: if matches!(self, Self::Loss) { 10 } else { 0 },
        }
    }

    const fn is_link(self) -> bool {
        matches!(
            self,
            Self::Loopback | Self::Bandwidth | Self::Latency | Self::Loss
        )
    }

    const fn terminals(self) -> usize {
        if matches!(self, Self::HiddenTab | Self::HiddenPage) {
            2
        } else {
            1
        }
    }

    /// Samples per launch and mode; a hidden workload waits out its grace period once.
    const fn samples(self) -> usize {
        if matches!(self, Self::HiddenTab | Self::HiddenPage) {
            1
        } else {
            ITERATIONS
        }
    }

    /// The (low bandwidth, TUI burst) cases: link workloads type and burst in each mode the
    /// build offers; the others measure one case.
    fn cases(self, low_offered: bool) -> Vec<(bool, bool)> {
        if !self.is_link() {
            return vec![(false, false)];
        }
        let modes: &[bool] = if low_offered {
            &[false, true]
        } else {
            &[false]
        };
        modes
            .iter()
            .flat_map(|&low| [(low, false), (low, true)])
            .collect()
    }
}

#[derive(Deserialize, Serialize)]
struct Sample {
    launch: usize,
    workload: Workload,
    low_bandwidth: bool,
    burst: bool,
    elapsed_ms: f64,
    traffic: StreamTraffic,
    frames: Vec<Vec<u8>>,
}

#[derive(Clone, Deserialize, Serialize)]
struct Executable {
    server_sha256: String,
    browser_version: String,
    tmux_version: String,
}
type Report = ReportEnvelope<Sample, Executable>;

const METRICS: [Metric<Sample>; 3] = [
    Metric {
        name: "network bytes",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| {
            measurement_f64(sample.traffic.upload_bytes + sample.traffic.download_bytes)
        },
    },
    Metric {
        name: "input response (ms)",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| sample.elapsed_ms,
    },
    Metric {
        name: "datagrams",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| measurement_f64(sample.traffic.datagrams),
    },
];

struct NetworkReport {
    executable: Executable,
    low_measured: Cell<bool>,
}

impl LaunchReport for NetworkReport {
    type Sample = Sample;
    type Workload = Workload;
    type Details = Executable;

    fn identity(&self) -> ReportIdentity {
        ReportIdentity {
            name: "terminal-network".to_owned(),
            directory: DIRECTORY,
            file_prefix: "",
            schema_version: 3,
            workload: format!(
                "network-v3:{}:{}:real-tmux:1-terminal:input-during-128-redraws-25ms:32KiBps:120ms-rtt:1pct-loss:256KiB-queue:IPv4-UDP:{ITERATIONS}-samples:1-warmup:hidden-tab-35s:hidden-page-25s:10s-window:resume-3s-300ms-rtt",
                self.executable.browser_version, self.executable.tmux_version
            ),
        }
    }
    fn workloads(&self) -> &[Workload] {
        &WORKLOADS
    }
    fn workload_label(&self, workload: &Workload) -> String {
        format!("{workload:?}")
    }
    fn details(&self) -> Executable {
        self.executable.clone()
    }
    async fn measure(
        &self,
        step: &mut Step<'_>,
        launch: usize,
        workload: &Workload,
    ) -> Result<Vec<Sample>> {
        let samples = measure(step, launch, *workload).await?;
        self.low_measured
            .set(self.low_measured.get() || samples.iter().any(|sample| sample.low_bandwidth));
        Ok(samples)
    }
    fn compare(&self, comparison: &mut Comparison<'_, Report>) {
        // Builds without a Low bandwidth setting always compress, so their single mode also
        // answers for an older baseline's low mode.
        let cases = WORKLOADS.into_iter().flat_map(|workload| {
            workload
                .cases(true)
                .into_iter()
                .map(move |case| (workload, case))
        });
        for (workload, (low, burst)) in cases {
            let metrics = workload_metrics(workload, low, burst);
            comparison.metrics_by_launch(
                &format!(
                    "{workload:?}, {}, {}",
                    if low { "low" } else { "default" },
                    if burst { "TUI burst" } else { "typing" }
                ),
                &metrics,
                |sample| sample.launch,
                |report| select_samples(report, workload, low, burst),
            );
        }
    }
    fn check_baseline(&self, report: &Report) -> Result<()> {
        let launches = report
            .samples
            .iter()
            .map(|sample| sample.launch)
            .max()
            .unwrap_or_default();
        let low_present = report.samples.iter().any(|sample| sample.low_bandwidth);
        let expected = WORKLOADS
            .iter()
            .map(|workload| workload.cases(low_present).len() * workload.samples())
            .sum::<usize>();
        ensure!(
            (2..=10).contains(&launches) && report.samples.len() == launches * expected,
            "incomplete network baseline"
        );
        ensure!(
            report.samples.iter().all(|sample| sample.launch > 0
                && sample.elapsed_ms.is_finite()
                && sample.elapsed_ms >= 0.0
                && (!sample.workload.is_link() || !sample.frames.is_empty())
                && sample.traffic.queue_bytes_max <= 256 * 1024),
            "invalid network samples"
        );
        for workload in WORKLOADS {
            check_workload_samples(report, workload, launches, low_present)?;
        }
        Ok(())
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let options = ReportOptions::parse_for("just bench-terminal-network");
    let executable = app::server_exe().context("missing release server")?;
    let output = std::process::Command::new("sha256sum")
        .arg(executable)
        .output()?;
    ensure!(output.status.success(), "server hash failed");
    let tmux = std::process::Command::new("tmux").arg("-V").output()?;
    ensure!(tmux.status.success(), "tmux version failed");
    let report = NetworkReport {
        low_measured: Cell::new(false),
        executable: Executable {
            server_sha256: String::from_utf8(output.stdout)?
                .split_whitespace()
                .next()
                .context("missing server hash")?
                .to_owned(),
            browser_version: browser::chromium_version().await?,
            tmux_version: String::from_utf8(tmux.stdout)?.trim().to_owned(),
        },
    };
    custom_report::run(&options, &[report]).await
}

async fn measure(step: &mut Step<'_>, launch: usize, workload: Workload) -> Result<Vec<Sample>> {
    let workspace = tempfile::tempdir()?;
    let (mut options, _tmux) = fixture::create(workspace.path(), workload.terminals())?;
    options.log_path = Some(workspace.path().join("server.log"));
    let server = app::start(options).await?;
    let session = browser::open().await?;
    let errors = console::capture_errors(&session.page).await?;
    let outcome = measure_session(step, &session, &server, launch, workload).await;
    let directory = custom_report::workspace_root()?.join(DIRECTORY);
    fs::create_dir_all(&directory)?;
    if let Err(error) = &outcome {
        let _ = fs::write(directory.join("failure.txt"), format!("{error:#}"));
        let _ = session
            .page
            .screenshot_to_file(&directory.join("failure.png"), None)
            .await;
    }
    let close = session.close().await;
    drop(server);
    fs::copy(
        workspace.path().join("server.log"),
        directory.join(format!("server-{launch}-{workload:?}.log")),
    )?;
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
    workload: Workload,
) -> Result<Vec<Sample>> {
    let page = &session.page;
    page.add_init_script(include_str!("terminal_network_report/observe.js"))
        .await?;
    server.authorize(page).await?;
    page.goto(&server.url("/terminal?term=stream-00"), None)
        .await?;
    terminal::expect_output_contains(page, "fixture ready").await?;
    let mut sequence = 0;
    match workload {
        Workload::HiddenTab => measure_hidden_tab(step, page, server, launch, &mut sequence)
            .await
            .map(|sample| vec![sample]),
        Workload::HiddenPage => measure_hidden_page(step, page, server, launch, &mut sequence)
            .await
            .map(|sample| vec![sample]),
        Workload::PageResume => {
            server.configure_stream_link(workload.settings())?;
            measure_page_resume(step, page, server, launch, &mut sequence).await
        }
        _ => measure_link(step, page, server, launch, workload, &mut sequence).await,
    }
}

async fn measure_link(
    step: &mut Step<'_>,
    page: &playwright_rs::Page,
    server: &app::ServerProcess,
    launch: usize,
    workload: Workload,
    sequence: &mut usize,
) -> Result<Vec<Sample>> {
    let host = page.locator(handles::TERM_HOST);
    let mut samples = Vec::new();
    for low in [false, true] {
        // Builds before stream compression offered a Low bandwidth setting, on by default;
        // current builds always compress, so they measure one mode.
        let toggle = terminal::low_bandwidth_toggle(page);
        terminal::open_system_settings(page).await?;
        let offered = toggle.count().await? > 0;
        if offered && toggle.is_checked().await? != low {
            toggle.click(None).await?;
            if low {
                playwright_rs::expect(page.get_by_text(
                    "Low bandwidth is active for connected sessions on this device.",
                    true,
                ))
                .to_be_visible()
                .await?;
            }
        }
        terminal::close_system_settings(page).await?;
        if low && !offered {
            break;
        }
        server.configure_stream_link(workload.settings())?;
        for burst in [false, true] {
            step.phase(format!(
                "{} {}",
                if low { "low" } else { "default" },
                if burst { "TUI burst" } else { "typing" }
            ));
            samples.extend(
                measure_typing(
                    step,
                    page,
                    server,
                    &host,
                    NetworkWorkload {
                        launch,
                        workload,
                        low_bandwidth: low,
                        burst,
                    },
                    sequence,
                )
                .await?,
            );
        }
    }
    Ok(samples)
}

fn workload_metrics(workload: Workload, low: bool, burst: bool) -> [Metric<Sample>; 3] {
    let mut metrics = METRICS;
    metrics[0].budget = Some(if workload.is_link() && low && burst {
        Budget::Ceiling(32768.0)
    } else {
        Budget::Growth {
            factor: 1.2,
            increase: 200.0,
        }
    });
    metrics[1].budget = Some(
        if matches!(workload, Workload::HiddenTab | Workload::HiddenPage) {
            // A detached session reattaches before it responds, which costs a stream opening.
            Budget::Ceiling(1000.0)
        } else {
            Budget::Growth {
                factor: 1.3,
                increase: 20.0,
            }
        },
    );
    metrics
}

struct NetworkWorkload {
    launch: usize,
    workload: Workload,
    low_bandwidth: bool,
    burst: bool,
}

async fn take_frames(page: &playwright_rs::Page) -> Result<Vec<Vec<u8>>> {
    Ok(page
        .evaluate(
            "() => window.mimuxNetworkBenchmark.takeFrames()",
            None::<&serde_json::Value>,
        )
        .await?)
}

/// Sends a command and returns the time until its response is visible.
async fn respond(host: &playwright_rs::Locator, sequence: &mut usize, burst: bool) -> Result<f64> {
    *sequence += 1;
    let command = format!("C{:05}\n", *sequence);
    Ok(host
        .evaluate(
            "(host, args) => window.mimuxNetworkBenchmark.measure(host, args.command, args.burst)",
            Some(serde_json::json!({"command": command, "burst": burst})),
        )
        .await?)
}

async fn set_page_hidden(page: &playwright_rs::Page, hidden: bool) -> Result<()> {
    page.evaluate::<_, ()>(
        "(hidden) => window.mimuxNetworkBenchmark.setHidden(hidden)",
        Some(&hidden),
    )
    .await?;
    Ok(())
}

async fn measure_typing(
    step: &mut Step<'_>,
    page: &playwright_rs::Page,
    server: &app::ServerProcess,
    host: &playwright_rs::Locator,
    workload: NetworkWorkload,
    sequence: &mut usize,
) -> Result<Vec<Sample>> {
    let mut samples = Vec::new();
    for iteration in 0..=ITERATIONS {
        step.count(iteration, ITERATIONS + 1);
        let _ = take_frames(page).await?;
        server.reset_stream_traffic()?;
        let elapsed_ms = respond(host, sequence, workload.burst).await?;
        tokio::time::sleep(Duration::from_millis(150)).await;
        let traffic = server.stream_traffic()?;
        let frames = take_frames(page).await?;
        if iteration > 0 {
            samples.push(Sample {
                launch: workload.launch,
                workload: workload.workload,
                low_bandwidth: workload.low_bandwidth,
                burst: workload.burst,
                elapsed_ms,
                traffic,
                frames,
            });
        }
    }
    Ok(samples)
}

/// Shows the busy session, hides it behind the idle one past its grace period, measures the
/// hidden traffic, and then times a command after switching back.
async fn measure_hidden_tab(
    step: &mut Step<'_>,
    page: &playwright_rs::Page,
    server: &app::ServerProcess,
    launch: usize,
    sequence: &mut usize,
) -> Result<Sample> {
    step.phase("hidden tab");
    page.locator(handles::terminal_tab(BUSY_SESSION))
        .click(None)
        .await?;
    terminal::expect_output_contains(page, "fixture ready").await?;
    page.locator(handles::terminal_tab("stream-00"))
        .click(None)
        .await?;
    let host = page.locator(handles::TERM_HOST);
    playwright_rs::expect(host.clone()).to_be_visible().await?;
    tokio::time::sleep(HIDDEN_TAB_SETTLE).await;
    let (traffic, frames) = hidden_window(page, server).await?;
    page.locator(handles::terminal_tab(BUSY_SESSION))
        .click(None)
        .await?;
    let elapsed_ms = respond(&host, sequence, false).await?;
    Ok(Sample {
        launch,
        workload: Workload::HiddenTab,
        low_bandwidth: false,
        burst: false,
        elapsed_ms,
        traffic,
        frames,
    })
}

/// Shows the busy session, hides the page past its grace period, measures the hidden traffic,
/// and then times a command after the page returns.
async fn measure_hidden_page(
    step: &mut Step<'_>,
    page: &playwright_rs::Page,
    server: &app::ServerProcess,
    launch: usize,
    sequence: &mut usize,
) -> Result<Sample> {
    step.phase("hidden page");
    page.locator(handles::terminal_tab(BUSY_SESSION))
        .click(None)
        .await?;
    terminal::expect_output_contains(page, "fixture ready").await?;
    set_page_hidden(page, true).await?;
    tokio::time::sleep(HIDDEN_PAGE_SETTLE).await;
    let (traffic, frames) = hidden_window(page, server).await?;
    set_page_hidden(page, false).await?;
    let host = page.locator(handles::TERM_HOST);
    let elapsed_ms = respond(&host, sequence, false).await?;
    Ok(Sample {
        launch,
        workload: Workload::HiddenPage,
        low_bandwidth: false,
        burst: false,
        elapsed_ms,
        traffic,
        frames,
    })
}

async fn hidden_window(
    page: &playwright_rs::Page,
    server: &app::ServerProcess,
) -> Result<(StreamTraffic, Vec<Vec<u8>>)> {
    let _ = take_frames(page).await?;
    server.reset_stream_traffic()?;
    tokio::time::sleep(HIDDEN_WINDOW).await;
    Ok((server.stream_traffic()?, take_frames(page).await?))
}

/// Hides and shows the page briefly, then times a command; traffic covers both.
async fn measure_page_resume(
    step: &mut Step<'_>,
    page: &playwright_rs::Page,
    server: &app::ServerProcess,
    launch: usize,
    sequence: &mut usize,
) -> Result<Vec<Sample>> {
    step.phase("page resume");
    let host = page.locator(handles::TERM_HOST);
    let mut samples = Vec::new();
    for iteration in 0..=ITERATIONS {
        step.count(iteration, ITERATIONS + 1);
        let _ = take_frames(page).await?;
        server.reset_stream_traffic()?;
        set_page_hidden(page, true).await?;
        tokio::time::sleep(PAGE_RESUME_HIDDEN).await;
        set_page_hidden(page, false).await?;
        let elapsed_ms = respond(&host, sequence, false).await?;
        // Covers a replacement stream's redraw, which lands after the probe deadline.
        tokio::time::sleep(Duration::from_millis(1_500)).await;
        let traffic = server.stream_traffic()?;
        let frames = take_frames(page).await?;
        if iteration > 0 {
            samples.push(Sample {
                launch,
                workload: Workload::PageResume,
                low_bandwidth: false,
                burst: false,
                elapsed_ms,
                traffic,
                frames,
            });
        }
    }
    Ok(samples)
}

fn select_samples(report: &Report, workload: Workload, low: bool, burst: bool) -> Vec<&Sample> {
    let mode = low && report.samples.iter().any(|sample| sample.low_bandwidth);
    report
        .samples
        .iter()
        .filter(|sample| {
            sample.workload == workload && sample.low_bandwidth == mode && sample.burst == burst
        })
        .collect()
}

fn check_workload_samples(
    report: &Report,
    workload: Workload,
    launches: usize,
    low_present: bool,
) -> Result<()> {
    for launch in 1..=launches {
        for (low, burst) in workload.cases(low_present) {
            ensure!(
                report
                    .samples
                    .iter()
                    .filter(|sample| sample.launch == launch
                        && sample.workload == workload
                        && sample.low_bandwidth == low
                        && sample.burst == burst)
                    .count()
                    == workload.samples(),
                "incomplete network samples for launch {launch}, {workload:?}, low={low}, burst={burst}"
            );
        }
    }
    Ok(())
}
