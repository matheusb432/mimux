//! Release-browser swipe latency, frame pacing, and process resource measurements.

#[path = "terminal_swipe_report/workspace.rs"]
mod workspace;

use std::{fs, path::Path, time::Duration};

use anyhow::{Context as _, Result, ensure};
use mimux_benchmarks::{
    custom_report::{self, ReportCompatibility, SourceIdentity},
    linux_process::ProcessTree,
};
use mimux_e2e::{
    app::{self, ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    browser, handles,
};
use playwright_rs::{expect, protocol::Locator};
use serde::{Deserialize, Serialize};

const ARTIFACTS: &str = ".artifacts/benchmarks/terminal-drag";
const WORKLOAD: &str =
    "terminal-drag-v2:chromium-phone:3,12-projects:idle,output:24-gestures:1000ms:40-lines";
const SWIPES: u32 = 24;
const PROJECT_IDS: [&str; 12] = [
    "AA", "AB", "AC", "AD", "AE", "AF", "AG", "AH", "AI", "AJ", "AK", "AL",
];

// playwright-rs has no Performance or animation-frame binding; input uses dispatch_event.
const OBSERVE_SWIPE: &str = r"host => {
    host.__swipeMeasurement = new Promise(resolve => {
        const document = host.ownerDocument;
        const handlers = [];
        const record = event => {
            const started = performance.now();
            queueMicrotask(() => handlers.push({ kind: event.type, duration_ms: performance.now() - started }));
        };
        document.addEventListener('pointermove', record, true);
        document.addEventListener('pointerup', record, true);
        document.addEventListener('pointerdown', () => {
            const started = performance.now();
            const frames = [];
            let previous = started;
            function frame(now) {
                frames.push(now - previous);
                previous = now;
                if (now - started < 1000) requestAnimationFrame(frame);
                else {
                    document.removeEventListener('pointermove', record, true);
                    document.removeEventListener('pointerup', record, true);
                    resolve({ handlers, frame_intervals_ms: frames.slice(1), elapsed_ms: now - started });
                }
            }
            requestAnimationFrame(frame);
        }, { once: true, capture: true });
    });
}";

#[derive(Deserialize, Serialize)]
struct Handler {
    kind: String,
    duration_ms: f64,
}

#[derive(Deserialize, Serialize)]
struct Swipe {
    handlers: Vec<Handler>,
    elapsed_ms: f64,
    frame_intervals_ms: Vec<f64>,
}

#[derive(Deserialize, Serialize)]
struct Sample {
    projects: usize,
    output: bool,
    swipes: Vec<Swipe>,
    process_cpu_ns: u64,
    process_rss_bytes_max: u64,
}

#[derive(Deserialize, Serialize)]
struct Report {
    schema_version: u8,
    compatibility: ReportCompatibility<String>,
    source: SourceIdentity,
    generated_unix_seconds: u64,
    samples: Vec<Sample>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let update = custom_report::parse_update_flag("just bench-swipes [--update]")?;
    ensure!(
        browser::Engine::from_env()? == browser::Engine::Chromium,
        "swipe report requires Chromium"
    );
    let root = custom_report::workspace_root()?;
    let directory = root.join(ARTIFACTS);
    let compatibility = ReportCompatibility::release(WORKLOAD.to_owned())?;
    let baseline_path = directory.join("baseline.json");
    let baseline = read_baseline(&baseline_path, &compatibility, update)?;
    let workspace = workspace::Baselines::read(&root, update)?;
    fs::create_dir_all(&directory)?;
    let mut samples = Vec::new();
    for launch in 1..=3 {
        for (projects, output) in [(3, false), (12, false), (3, true), (12, true)] {
            let sample =
                tokio::time::timeout(Duration::from_secs(120), measure(projects, output)).await??;
            println!(
                "launch {launch}, {projects} projects, output={output}: {} swipes, {:.1} MiB peak RSS, {:.1} ms CPU",
                sample.swipes.len(),
                mebibytes(sample.process_rss_bytes_max)?,
                Duration::from_nanos(sample.process_cpu_ns).as_secs_f64() * 1_000.0
            );
            samples.push(sample);
        }
    }
    let report = Report {
        schema_version: 2,
        compatibility,
        source: custom_report::source_identity(&root)?,
        generated_unix_seconds: custom_report::generated_unix_seconds()?,
        samples,
    };
    custom_report::write_json_atomic(&directory.join("current.json"), &report, "swipe report")?;
    summarize(&report, baseline.as_ref())?;
    workspace.measure(update).await?;
    if update {
        custom_report::write_json_atomic(&baseline_path, &report, "swipe baseline")?;
    }
    Ok(())
}

fn read_baseline(
    path: &Path,
    compatibility: &ReportCompatibility<String>,
    update: bool,
) -> Result<Option<Report>> {
    if update && !path.exists() {
        return Ok(None);
    }
    let report: Report =
        custom_report::read_json(path, "swipe baseline (initialize with --update)")?;
    ensure!(
        report.schema_version == 2 && &report.compatibility == compatibility,
        "swipe baseline is incompatible with this runner or workload"
    );
    Ok(Some(report))
}

async fn measure(projects: usize, output: bool) -> Result<Sample> {
    let workspace = tempfile::tempdir()?;
    let server = app::start(swipe_server_options(workspace.path(), projects, output)?).await?;
    let session = browser::open().await?;
    let page = &session.page;
    server.authorize(page).await?;
    page.goto(&server.url("/terminal?term=swipe-00"), None)
        .await?;
    expect(page.locator(handles::TERMINAL_TAB_ITEM))
        .to_have_count(projects)
        .await?;
    for index in 0..projects {
        let name = format!("swipe-{index:02}");
        page.locator(handles::terminal_tab(&name))
            .click(None)
            .await?;
        let input = page.locator(handles::xterm_helper_textarea(&name));
        expect(input.clone()).to_have_count(1).await?;
        input.focus().await?;
        page.keyboard()
            .type_text(
                &format!("{name} terminal output 0123456789 abcdefghijklmnop\n").repeat(40),
                None,
            )
            .await?;
    }
    page.locator(handles::terminal_tab("swipe-00"))
        .click(None)
        .await?;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let tree = ProcessTree::new(std::process::id())?;
    let mut rss = tree.rss_bytes()?;
    let mut cpu_ns = 0;
    let mut swipes = Vec::new();
    let mut first_active = true;
    for index in 0..SWIPES {
        let (from, neighbor, left) = if first_active {
            ("swipe-00", "swipe-01", true)
        } else {
            ("swipe-01", "swipe-00", false)
        };
        let host = page.locator(handles::terminal_host(from));
        let bounds = host
            .bounding_box()
            .await?
            .context("terminal has no layout")?;
        host.evaluate::<(), ()>(OBSERVE_SWIPE, None).await?;
        let cpu_start = tree.cpu_time_ns()?;
        swipe(
            &host,
            bounds.x + bounds.width * if left { 0.8 } else { 0.2 },
            bounds.x + bounds.width * if left { 0.2 } else { 0.8 },
            bounds.y + bounds.height / 2.0,
            index % 4,
        )
        .await?;
        tokio::time::sleep(Duration::from_millis(90)).await;
        rss = rss.max(tree.rss_bytes()?);
        let measurement: Swipe = host.evaluate("async host => { const result = await host.__swipeMeasurement; delete host.__swipeMeasurement; return result; }", None::<()>).await?;
        cpu_ns += tree.cpu_time_ns()?.saturating_sub(cpu_start);
        swipes.push(measurement);
        rss = rss.max(tree.rss_bytes()?);
        let to = if index % 4 < 2 {
            first_active = !first_active;
            neighbor
        } else {
            from
        };
        expect(page.locator(handles::TERM_HOST))
            .to_have_attribute("data-terminal-session", to)
            .await?;
    }
    let sample = Sample {
        projects,
        output,
        swipes,
        process_cpu_ns: cpu_ns,
        process_rss_bytes_max: rss,
    };
    session.close().await?;
    Ok(sample)
}

fn swipe_server_options(workspace: &Path, projects: usize, output: bool) -> Result<ServerOptions> {
    let seeds = (0..projects)
        .map(|index| {
            let name = format!("swipe-{index:02}");
            let path = workspace.join(&name);
            fs::create_dir(&path)?;
            Ok(TrackedProjectSeed::new(
                path,
                PROJECT_IDS[index],
                &name,
                &name,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    let options =
        ServerOptions::tracked_profile("Swipes", seeds, ProfileFileFilterSeed::ProfileProjects)?;
    if output {
        stream_terminal_output(&options)?;
    }
    Ok(options)
}

fn stream_terminal_output(options: &ServerOptions) -> Result<()> {
    let fixture = options
        .multiplexer
        .as_ref()
        .context("missing terminal fixture")?;
    let root = fixture.directory.path();
    // The external PTY producer runs in the server-owned process and dies with its PTY.
    fs::write(
        root.join("output.py"),
        r"import os, select, time
payload = (b'busy terminal 0123456789 abcdefghijklmnopqrstuvwxyz\r\n' * 40)
deadline = time.monotonic() + 110
next_output = time.monotonic()
while time.monotonic() < deadline:
    ready, _, _ = select.select([0], [], [], max(0, next_output - time.monotonic()))
    if ready:
        data = os.read(0, 65536)
        if not data: break
        os.write(1, data)
    if time.monotonic() >= next_output:
        os.write(1, payload)
        next_output = time.monotonic() + 0.05
",
    )?;
    let executable = root.join("tmux");
    let script = fs::read_to_string(&executable)?;
    fs::write(executable, script.replace("  exec cat", "  case \"$target\" in swipe-00|swipe-01) exec python3 -u \"$root/output.py\" ;; esac\n  exec cat"))?;
    Ok(())
}

async fn swipe(host: &Locator, start_x: f64, end_x: f64, y: f64, kind: u32) -> Result<()> {
    let started = tokio::time::Instant::now();
    let distance = end_x - start_x;
    let mut points = vec![(0, "pointerdown", start_x)];
    for step in 1_u32..=12 {
        let progress = if kind == 2 && step > 6 {
            f64::from(12 - step) / 12.0
        } else {
            f64::from(step) / 12.0
        };
        let pause = if kind == 1 && step > 6 { 120 } else { 0 };
        points.push((
            step * 16 + pause,
            "pointermove",
            start_x + distance * progress,
        ));
    }
    let release_ms = if kind == 1 { 380 } else { 260 };
    let release_x = if kind == 2 { start_x } else { end_x };
    points.push((
        release_ms,
        if kind == 3 {
            "pointercancel"
        } else {
            "pointerup"
        },
        release_x,
    ));
    for (milliseconds, event, x) in points {
        tokio::time::sleep_until(started + Duration::from_millis(u64::from(milliseconds))).await;
        host.dispatch_event(
            event,
            Some(serde_json::json!({
                "pointerId": 1, "pointerType": "touch", "isPrimary": true,
                "clientX": x, "clientY": y, "button": 0,
                "buttons": i32::from(event != "pointerup" && event != "pointercancel"),
                "bubbles": true, "cancelable": true
            })),
        )
        .await?;
    }
    Ok(())
}

fn percentile(mut values: Vec<f64>, percent: usize) -> f64 {
    values.sort_by(f64::total_cmp);
    values[(values.len() * percent).div_ceil(100).saturating_sub(1)]
}

struct SwipeMetrics {
    move_p95_ms: f64,
    release_p95_ms: f64,
    frame_p95_ms: f64,
    peak_rss_mib: f64,
    cpu_gesture_ms: f64,
    delayed_frames_percent: f64,
    cpu_second_ms: f64,
}

fn metrics(report: &Report, projects: usize, output: bool) -> Result<SwipeMetrics> {
    let samples = report
        .samples
        .iter()
        .filter(|sample| sample.projects == projects && sample.output == output)
        .collect::<Vec<_>>();
    let handlers = |kind| {
        percentile(
            samples
                .iter()
                .flat_map(|sample| &sample.swipes)
                .flat_map(|swipe| &swipe.handlers)
                .filter(|handler| handler.kind == kind)
                .map(|handler| handler.duration_ms)
                .collect(),
            95,
        )
    };
    let frames = samples
        .iter()
        .flat_map(|sample| &sample.swipes)
        .flat_map(|swipe| &swipe.frame_intervals_ms)
        .copied()
        .collect::<Vec<_>>();
    let delayed_frames_percent = f64::from(u32::try_from(
        frames.iter().filter(|frame| **frame > 25.0).count(),
    )?) * 100.0
        / f64::from(u32::try_from(frames.len())?);
    Ok(SwipeMetrics {
        move_p95_ms: handlers("pointermove"),
        release_p95_ms: handlers("pointerup"),
        frame_p95_ms: percentile(frames, 95),
        peak_rss_mib: percentile(
            samples
                .iter()
                .map(|sample| mebibytes(sample.process_rss_bytes_max))
                .collect::<Result<Vec<_>>>()?,
            50,
        ),
        cpu_gesture_ms: percentile(
            samples
                .iter()
                .map(|sample| {
                    Duration::from_nanos(sample.process_cpu_ns).as_secs_f64() * 1000.0
                        / f64::from(SWIPES)
                })
                .collect(),
            50,
        ),
        delayed_frames_percent,
        cpu_second_ms: percentile(
            samples
                .iter()
                .map(|sample| {
                    Duration::from_nanos(sample.process_cpu_ns).as_secs_f64() * 1_000_000.0
                        / sample
                            .swipes
                            .iter()
                            .map(|swipe| swipe.elapsed_ms)
                            .sum::<f64>()
                })
                .collect(),
            50,
        ),
    })
}

fn mebibytes(bytes: u64) -> Result<f64> {
    Ok(f64::from(u32::try_from(bytes / 1_024)?) / 1_024.0)
}

fn summarize(report: &Report, baseline: Option<&Report>) -> Result<()> {
    let mut within_budget = true;
    for (projects, output) in [(3, false), (12, false), (3, true), (12, true)] {
        let after = metrics(report, projects, output)?;
        println!("{projects} projects, output={output}");
        print_metrics("current", &after);
        let Some(baseline) = baseline else {
            continue;
        };
        let before = metrics(baseline, projects, output)?;
        print_metrics("baseline", &before);
        within_budget &= check_budget(&after, &before).is_ok();
    }
    ensure!(
        within_budget,
        "terminal drag exceeded a declared performance budget"
    );
    Ok(())
}

fn check_budget(after: &SwipeMetrics, before: &SwipeMetrics) -> Result<()> {
    let mut within_budget = true;
    let budgets = [
        ("move p95", after.move_p95_ms, before.move_p95_ms + 1.0),
        (
            "release p95",
            after.release_p95_ms,
            before.release_p95_ms + 1.0,
        ),
        ("frame p95", after.frame_p95_ms, before.frame_p95_ms + 2.0),
        ("peak RSS", after.peak_rss_mib, before.peak_rss_mib + 32.0),
        (
            "CPU/gesture",
            after.cpu_gesture_ms,
            (before.cpu_gesture_ms * 1.2).max(before.cpu_gesture_ms + 10.0),
        ),
        (
            "delayed frames",
            after.delayed_frames_percent,
            before.delayed_frames_percent + 1.0,
        ),
    ];
    for (metric, value, budget) in budgets {
        if value > budget {
            println!("budget exceeded for {metric}: {value:.3} > {budget:.3}");
            within_budget = false;
        }
    }
    ensure!(
        within_budget,
        "swipe exceeded a declared performance budget"
    );
    Ok(())
}

fn print_metrics(label: &str, metrics: &SwipeMetrics) {
    println!(
        "{label}: move p95 {:.3} ms, release p95 {:.3} ms, frame p95 {:.3} ms, peak RSS {:.1} MiB, CPU/gesture {:.2} ms, frames >25ms {:.2}%, CPU/second {:.2} ms",
        metrics.move_p95_ms,
        metrics.release_p95_ms,
        metrics.frame_p95_ms,
        metrics.peak_rss_mib,
        metrics.cpu_gesture_ms,
        metrics.delayed_frames_percent,
        metrics.cpu_second_ms
    );
}
