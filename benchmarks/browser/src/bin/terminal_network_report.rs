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
const LINKS: [Link; 4] = [Link::Loopback, Link::Bandwidth, Link::Latency, Link::Loss];

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
enum Link {
    Loopback,
    Bandwidth,
    Latency,
    Loss,
}

impl Link {
    const fn settings(self) -> StreamLink {
        StreamLink {
            bytes_per_second: match self {
                Self::Loopback | Self::Latency => 0,
                _ => 32 * 1024,
            },
            delay_ms: match self {
                Self::Latency | Self::Loss => 60,
                _ => 0,
            },
            loss_per_thousand: if matches!(self, Self::Loss) { 10 } else { 0 },
        }
    }
}

#[derive(Deserialize, Serialize)]
struct Sample {
    launch: usize,
    link: Link,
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
    type Workload = Link;
    type Details = Executable;

    fn identity(&self) -> ReportIdentity {
        ReportIdentity {
            name: "terminal-network".to_owned(),
            directory: DIRECTORY,
            file_prefix: "",
            schema_version: 2,
            workload: format!(
                "network-v2:{}:{}:real-tmux:1-terminal:input-during-128-redraws-25ms:32KiBps:120ms-rtt:1pct-loss:256KiB-queue:IPv4-UDP:{ITERATIONS}-samples:1-warmup",
                self.executable.browser_version, self.executable.tmux_version
            ),
        }
    }
    fn workloads(&self) -> &[Link] {
        &LINKS
    }
    fn workload_label(&self, link: &Link) -> String {
        format!("{link:?}")
    }
    fn details(&self) -> Executable {
        self.executable.clone()
    }
    async fn measure(
        &self,
        step: &mut Step<'_>,
        launch: usize,
        link: &Link,
    ) -> Result<Vec<Sample>> {
        let samples = measure(step, launch, *link).await?;
        self.low_measured
            .set(self.low_measured.get() || samples.iter().any(|sample| sample.low_bandwidth));
        Ok(samples)
    }
    fn compare(&self, comparison: &mut Comparison<'_, Report>) {
        for link in LINKS {
            let cases = [(false, false), (false, true), (true, false), (true, true)]
                .into_iter()
                .filter(|(low, _)| !low || self.low_measured.get());
            for (low, burst) in cases {
                let metrics = workload_metrics(low, burst);
                comparison.metrics_by_launch(
                    &format!(
                        "{link:?}, {}, {}",
                        if low { "low" } else { "default" },
                        if burst { "TUI burst" } else { "typing" }
                    ),
                    &metrics,
                    |sample| sample.launch,
                    |report| select_samples(report, link, low, burst),
                );
            }
        }
    }
    fn check_baseline(&self, report: &Report) -> Result<()> {
        let launches = report
            .samples
            .iter()
            .map(|sample| sample.launch)
            .max()
            .unwrap_or_default();
        let modes = if report.samples.iter().any(|sample| sample.low_bandwidth) {
            2
        } else {
            1
        };
        ensure!(
            (2..=10).contains(&launches)
                && report.samples.len() == launches * LINKS.len() * modes * 2 * ITERATIONS,
            "incomplete network baseline"
        );
        ensure!(
            report.samples.iter().all(|sample| sample.launch > 0
                && sample.elapsed_ms.is_finite()
                && sample.elapsed_ms >= 0.0
                && !sample.frames.is_empty()
                && sample.traffic.queue_bytes_max <= 256 * 1024),
            "invalid network samples"
        );
        for link in LINKS {
            check_link_samples(report, link, launches, modes == 2)?;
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

async fn measure(step: &mut Step<'_>, launch: usize, link: Link) -> Result<Vec<Sample>> {
    let workspace = tempfile::tempdir()?;
    let (mut options, _tmux) = fixture::create(workspace.path(), 1)?;
    options.log_path = Some(workspace.path().join("server.log"));
    let server = app::start(options).await?;
    let session = browser::open().await?;
    let errors = console::capture_errors(&session.page).await?;
    let outcome = measure_session(step, &session, &server, launch, link).await;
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
        directory.join(format!("server-{launch}-{link:?}.log")),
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
    link: Link,
) -> Result<Vec<Sample>> {
    let page = &session.page;
    page.add_init_script(include_str!("terminal_network_report/observe.js"))
        .await?;
    server.authorize(page).await?;
    page.goto(&server.url("/terminal?term=stream-00"), None)
        .await?;
    terminal::expect_output_contains(page, "fixture ready").await?;
    let host = page.locator(handles::TERM_HOST);
    let mut samples = Vec::new();
    let mut sequence = 0;
    for low in [false, true] {
        if low {
            terminal::open_system_settings(page).await?;
            let toggle = terminal::low_bandwidth_toggle(page);
            // Older served artifacts have no system setting; measure their default mode only.
            if toggle.count().await? == 0 {
                break;
            }
            toggle.click(None).await?;
            playwright_rs::expect(page.get_by_text(
                "Low bandwidth is active for connected sessions on this device.",
                true,
            ))
            .to_be_visible()
            .await?;
            if launch == 1 && link == Link::Loopback {
                let directory = custom_report::workspace_root()?.join(DIRECTORY);
                fs::create_dir_all(&directory)?;
                page.screenshot_to_file(&directory.join("low-bandwidth-mobile.png"), None)
                    .await?;
            }
            terminal::close_system_settings(page).await?;
        }
        server.configure_stream_link(link.settings())?;
        for burst in [false, true] {
            step.phase(format!(
                "{} {}",
                if low { "low" } else { "default" },
                if burst { "TUI burst" } else { "typing" }
            ));
            samples.extend(
                measure_workload(
                    step,
                    page,
                    server,
                    &host,
                    NetworkWorkload {
                        launch,
                        link,
                        low_bandwidth: low,
                        burst,
                    },
                    &mut sequence,
                )
                .await?,
            );
        }
    }
    Ok(samples)
}

fn workload_metrics(low: bool, burst: bool) -> [Metric<Sample>; 3] {
    let mut metrics = METRICS;
    metrics[0].budget = Some(if low && burst {
        Budget::Ceiling(32768.0)
    } else {
        Budget::Growth {
            factor: 1.2,
            increase: 200.0,
        }
    });
    metrics[1].budget = Some(Budget::Growth {
        factor: 1.3,
        increase: 20.0,
    });
    metrics
}

struct NetworkWorkload {
    launch: usize,
    link: Link,
    low_bandwidth: bool,
    burst: bool,
}

async fn measure_workload(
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
        *sequence += 1;
        let command = format!("C{:05}\n", *sequence);
        let _: Vec<Vec<u8>> = page
            .evaluate(
                "() => window.mimuxNetworkBenchmark.takeFrames()",
                None::<&serde_json::Value>,
            )
            .await?;
        server.reset_stream_traffic()?;
        let elapsed_ms = host
            .evaluate(
                "(host, args) => window.mimuxNetworkBenchmark.measure(host, args.command, args.burst)",
                Some(serde_json::json!({"command": command, "burst": workload.burst})),
            )
            .await?;
        tokio::time::sleep(Duration::from_millis(150)).await;
        let traffic = server.stream_traffic()?;
        let frames = page
            .evaluate(
                "() => window.mimuxNetworkBenchmark.takeFrames()",
                None::<&serde_json::Value>,
            )
            .await?;
        if iteration > 0 {
            samples.push(Sample {
                launch: workload.launch,
                link: workload.link,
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

fn select_samples(report: &Report, link: Link, low: bool, burst: bool) -> Vec<&Sample> {
    let mode = low && report.samples.iter().any(|sample| sample.low_bandwidth);
    report
        .samples
        .iter()
        .filter(|sample| {
            sample.link == link && sample.low_bandwidth == mode && sample.burst == burst
        })
        .collect()
}

fn check_link_samples(
    report: &Report,
    link: Link,
    launches: usize,
    low_present: bool,
) -> Result<()> {
    for launch in 1..=launches {
        for (low, burst) in [(false, false), (false, true), (true, false), (true, true)] {
            if low && !low_present {
                continue;
            }
            ensure!(
                report
                    .samples
                    .iter()
                    .filter(|sample| sample.launch == launch
                        && sample.link == link
                        && sample.low_bandwidth == low
                        && sample.burst == burst)
                    .count()
                    == ITERATIONS,
                "incomplete network samples for launch {launch}, {link:?}, low={low}, burst={burst}"
            );
        }
    }
    Ok(())
}
