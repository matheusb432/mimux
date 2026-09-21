//! Measures visible TUI catch-up and simulated foreground recovery through real isolated tmux.

use std::{fs, path::Path, time::Duration};

use anyhow::{Context as _, Result, ensure};
use mimux_benchmarks::custom_report::{self, ReportCompatibility, SourceIdentity};
use mimux_e2e::{app, browser, console, handles, terminal};
use playwright_rs::{expect, protocol::CDPSession};
use serde::{Deserialize, Serialize};

#[path = "terminal_stream_report/fixture.rs"]
mod fixture;

const DIRECTORY: &str = ".artifacts/benchmarks/terminal-stream";
const ITERATIONS: usize = 12;
const WARMUPS: usize = 2;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Workload {
    Typing,
    RedrawBurst,
    ForegroundConnected,
    ForegroundDisconnected,
    ForegroundUnresponsive,
}

impl Workload {
    const ALL: [Self; 5] = [
        Self::Typing,
        Self::RedrawBurst,
        Self::ForegroundConnected,
        Self::ForegroundDisconnected,
        Self::ForegroundUnresponsive,
    ];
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

#[derive(Deserialize, Serialize)]
struct Report {
    schema_version: u8,
    compatibility: ReportCompatibility<String>,
    source: SourceIdentity,
    server_executable: String,
    server_sha256: String,
    generated_unix_seconds: u64,
    samples: Vec<Sample>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let update = custom_report::parse_update_flag("just bench-terminal-stream [--update]")?;
    ensure!(
        browser::Engine::from_env()? == browser::Engine::Chromium,
        "stream report requires Chromium"
    );
    let root = custom_report::workspace_root()?;
    let directory = root.join(DIRECTORY);
    let probe = browser::open().await?;
    let version = probe
        .browser_cdp_session()
        .await?
        .send("Browser.getVersion", None)
        .await?;
    probe.close().await?;
    let tmux = std::process::Command::new("tmux").arg("-V").output()?;
    ensure!(tmux.status.success(), "tmux version failed");
    let compatibility = ReportCompatibility::release(format!(
        "terminal-stream-v3:webtransport:udp-pause-850ms:receive-chunks:{version}:{}:414x896:loopback:real-tmux:1,10-terminals:2-background-redraws-50ms:typing:128-screen-burst:foreground-250ms:closed-and-unresponsive:probe-10ms:3-launches:{ITERATIONS}-samples:{WARMUPS}-warmup",
        String::from_utf8(tmux.stdout)?.trim()
    ))?;
    let baseline_path = directory.join("baseline.json");
    let baseline = baseline(&baseline_path, &compatibility, update)?;
    let server_executable = app::server_exe().context("missing release server")?;
    let hash = std::process::Command::new("sha256sum")
        .arg(&server_executable)
        .output()?;
    ensure!(hash.status.success(), "server executable hash failed");
    let server_sha256 = String::from_utf8(hash.stdout)?
        .split_whitespace()
        .next()
        .context("missing server executable hash")?
        .to_owned();
    fs::create_dir_all(&directory)?;
    let mut samples = Vec::new();
    for launch in 1..=3 {
        for terminals in [1, 10] {
            let measured = tokio::time::timeout(
                Duration::from_secs(180),
                measure(&directory, launch, terminals),
            )
            .await??;
            println!(
                "launch {launch}, {terminals} terminals: {} samples",
                measured.len()
            );
            samples.extend(measured);
        }
    }
    let report = Report {
        schema_version: 3,
        compatibility,
        source: custom_report::source_identity(&root)?,
        server_executable: server_executable.display().to_string(),
        server_sha256,
        generated_unix_seconds: custom_report::generated_unix_seconds()?,
        samples,
    };
    custom_report::write_json_atomic(
        &directory.join("current.json"),
        &report,
        "terminal stream report",
    )?;
    summary("current", &report);
    if let Some(baseline) = &baseline {
        summary("baseline", baseline);
    }
    if update {
        custom_report::write_json_atomic(&baseline_path, &report, "terminal stream baseline")?;
    }
    Ok(())
}

fn baseline(
    path: &Path,
    compatibility: &ReportCompatibility<String>,
    update: bool,
) -> Result<Option<Report>> {
    if update && !path.exists() {
        return Ok(None);
    }
    let report: Report =
        custom_report::read_json(path, "terminal stream baseline (initialize with --update)")?;
    ensure!(
        report.schema_version == 3 && &report.compatibility == compatibility,
        "terminal stream baseline is incompatible"
    );
    ensure!(
        report.samples.len() == 3 * 2 * Workload::ALL.len() * ITERATIONS,
        "terminal stream baseline has an incomplete sample set"
    );
    for launch in 1..=3 {
        for terminals in [1, 10] {
            for workload in Workload::ALL {
                ensure!(
                    report
                        .samples
                        .iter()
                        .filter(|sample| sample.launch == launch
                            && sample.terminals == terminals
                            && sample.workload == workload
                            && sample.observation.elapsed_ms >= 0.0)
                        .count()
                        == ITERATIONS,
                    "terminal stream baseline has invalid samples"
                );
            }
        }
    }
    Ok(Some(report))
}

fn summary(label: &str, report: &Report) {
    for terminals in [1, 10] {
        for workload in Workload::ALL {
            let matching = report
                .samples
                .iter()
                .filter(|sample| sample.terminals == terminals && sample.workload == workload)
                .collect::<Vec<_>>();
            let mut elapsed = matching
                .iter()
                .map(|sample| sample.observation.elapsed_ms)
                .collect::<Vec<_>>();
            elapsed.sort_by(f64::total_cmp);
            let frames: u64 = matching
                .iter()
                .map(|sample| sample.observation.output_frames)
                .sum();
            let replacements: u64 = matching
                .iter()
                .map(|sample| sample.observation.renderer_replacements)
                .sum();
            println!(
                "{label} {terminals} terminals {workload:?}: p50 {:.2} ms, p95 {:.2} ms; {frames} output frames; {replacements} renderer replacements",
                elapsed[elapsed.len() / 2],
                elapsed[(elapsed.len() * 95 / 100).min(elapsed.len() - 1)]
            );
        }
    }
}

async fn measure(directory: &Path, launch: usize, terminals: usize) -> Result<Vec<Sample>> {
    let workspace = tempfile::tempdir()?;
    let (mut options, _tmux) = fixture::create(workspace.path(), terminals)?;
    let log = workspace.path().join("server.log");
    options.log_path = Some(log.clone());
    let server = app::start(options).await?;
    let session = browser::open().await?;
    let errors = console::capture_errors(&session.page).await?;
    let outcome = measure_session(&session, &server, launch, terminals).await;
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
        eprintln!("failure artifacts: {}", failure.display());
    }
    let close = session.close().await;
    let samples = outcome?;
    close?;
    errors.assert_silent()?;
    Ok(samples)
}

async fn measure_session(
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
    for index in (0..terminals).rev() {
        page.locator(handles::terminal_tab(&format!("stream-{index:02}")))
            .click(None)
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
        for iteration in 0..(WARMUPS + ITERATIONS) {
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
            let observation = host.evaluate("(host, args) => window.mimuxStreamBenchmark.measure(host, args.command, args.resume)", Some(serde_json::json!({ "command": command, "resume": resume }))).await?;
            let after = metrics(&cdp).await?;
            terminal::expect_output_contains(page, &format!("ready {sequence:05}")).await?;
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
