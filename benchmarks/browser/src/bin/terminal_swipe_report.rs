//! Release-browser swipe latency, frame pacing, and process resource measurements.

#[path = "terminal_swipe_report/workspace.rs"]
mod workspace;

use std::{fs, path::Path, time::Duration};

use anyhow::{Context as _, Result};
use mimux_benchmarks::{
    budget::Budget,
    comparison::{Comparison, Metric, Polarity},
    custom_report::{self, LaunchReport, ReportEnvelope, ReportIdentity},
    linux_process::ProcessTree,
    progress::Step,
    report_options::ReportOptions,
    statistics::{mean, mebibytes_from_bytes, milliseconds_from_nanoseconds, percentile_95},
};
use mimux_browser_benchmarks::{
    app::{self, ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    browser, handles,
};
use playwright_rs::{expect, protocol::Locator};
use serde::{Deserialize, Serialize};
use workspace::WorkspaceSection;

const ARTIFACTS: &str = ".artifacts/benchmarks/terminal-drag";
const SCHEMA_VERSION: u32 = 2;
const WORKLOAD: &str =
    "terminal-drag-v2:chromium-phone:3,12-projects:idle,output:24-gestures:1000ms:40-lines";
const WORKLOADS: [(usize, bool); 4] = [(3, false), (12, false), (3, true), (12, true)];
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

/// The surface one swipe report measures, each with its own baseline.
#[derive(Clone, Copy)]
enum SwipeSurface {
    Terminal,
    Workspace(WorkspaceSection),
}

/// Measures swipes between two contexts of one surface.
struct SwipeReport {
    surface: SwipeSurface,
    browser_version: String,
}

impl LaunchReport for SwipeReport {
    type Sample = Sample;
    type Workload = (usize, bool);
    type Details = ();

    fn identity(&self) -> ReportIdentity {
        match self.surface {
            SwipeSurface::Terminal => ReportIdentity {
                name: "terminal swipes".to_owned(),
                directory: ARTIFACTS,
                file_prefix: "",
                schema_version: SCHEMA_VERSION,
                workload: format!("{WORKLOAD}:{}", self.browser_version),
            },
            SwipeSurface::Workspace(section) => ReportIdentity {
                name: format!("{} swipes", section.name()),
                directory: ARTIFACTS,
                file_prefix: section.file_prefix(),
                schema_version: SCHEMA_VERSION,
                workload: format!(
                    "workspace-swipe-v1:{}:chromium-phone:3,12-projects:24-gestures:1000ms:warm:40-files:{}",
                    section.name(),
                    self.browser_version
                ),
            },
        }
    }

    fn workloads(&self) -> &[(usize, bool)] {
        match self.surface {
            SwipeSurface::Terminal => &WORKLOADS,
            SwipeSurface::Workspace(_) => &workspace::WORKLOADS,
        }
    }

    fn workload_label(&self, &(projects, output): &(usize, bool)) -> String {
        workload_label(projects, output)
    }

    async fn measure(
        &self,
        step: &mut Step<'_>,
        _launch: usize,
        &(projects, output): &(usize, bool),
    ) -> Result<Vec<Sample>> {
        let sample = match self.surface {
            SwipeSurface::Terminal => measure(step, projects, output).await?,
            SwipeSurface::Workspace(section) => workspace::measure(step, projects, section).await?,
        };
        Ok(vec![sample])
    }

    fn step_summary(&self, samples: &[Sample]) -> String {
        samples
            .iter()
            .map(|sample| {
                format!(
                    "{} swipes, {:.1} MiB peak RSS, {:.1} ms CPU",
                    sample.swipes.len(),
                    mebibytes_from_bytes(sample.process_rss_bytes_max),
                    milliseconds_from_nanoseconds(sample.process_cpu_ns)
                )
            })
            .collect::<Vec<_>>()
            .join("; ")
    }

    fn details(&self) {}

    fn compare(&self, comparison: &mut Comparison<'_, ReportEnvelope<Sample>>) {
        for &(projects, output) in self.workloads() {
            comparison.metrics(
                &workload_label(projects, output),
                &LAUNCH_METRICS,
                |report| {
                    report
                        .samples
                        .iter()
                        .filter(|sample| sample.projects == projects && sample.output == output)
                        .collect()
                },
            );
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let options = ReportOptions::parse_for("just bench-swipes");
    let browser_version = browser::chromium_version().await?;
    let reports = [
        SwipeSurface::Terminal,
        SwipeSurface::Workspace(WorkspaceSection::Files),
        SwipeSurface::Workspace(WorkspaceSection::Settings),
    ]
    .map(|surface| SwipeReport {
        surface,
        browser_version: browser_version.clone(),
    });
    custom_report::run(&options, &reports).await
}

async fn measure(step: &mut Step<'_>, projects: usize, output: bool) -> Result<Sample> {
    step.phase("starting server");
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
    step.phase("filling terminals");
    for index in 0..projects {
        step.count(index, projects);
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
    step.phase("swiping");
    for index in 0..SWIPES {
        step.count(index, SWIPES);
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

fn workload_label(projects: usize, output: bool) -> String {
    format!(
        "{projects} projects, {}",
        if output { "output" } else { "idle" }
    )
}

/// Each sample is one launch of one workload, the independent sample of a comparison row.
const LAUNCH_METRICS: [Metric<Sample>; 7] = [
    Metric {
        name: "move handler p95 (ms)",
        polarity: Polarity::LowerIsBetter,
        budget: Some(Budget::increase(1.0)),
        measure: |sample| handler_p95_ms(sample, "pointermove"),
    },
    Metric {
        name: "release handler p95 (ms)",
        polarity: Polarity::LowerIsBetter,
        budget: Some(Budget::increase(1.0)),
        measure: |sample| handler_p95_ms(sample, "pointerup"),
    },
    Metric {
        name: "frame interval p95 (ms)",
        polarity: Polarity::LowerIsBetter,
        budget: Some(Budget::increase(2.0)),
        measure: |sample| percentile_95(&frame_intervals_ms(sample)).unwrap_or(f64::NAN),
    },
    Metric {
        name: "frames over 25 ms (%)",
        polarity: Polarity::LowerIsBetter,
        budget: Some(Budget::increase(1.0)),
        measure: |sample| {
            mean(
                frame_intervals_ms(sample)
                    .into_iter()
                    .map(|interval| if interval > 25.0 { 100.0 } else { 0.0 }),
            )
            .unwrap_or(f64::NAN)
        },
    },
    Metric {
        name: "CPU per gesture (ms)",
        polarity: Polarity::LowerIsBetter,
        budget: Some(Budget::Growth {
            factor: 1.2,
            increase: 10.0,
        }),
        measure: |sample| milliseconds_from_nanoseconds(sample.process_cpu_ns) / f64::from(SWIPES),
    },
    Metric {
        name: "CPU per second (ms)",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| {
            milliseconds_from_nanoseconds(sample.process_cpu_ns) * 1_000.0
                / sample
                    .swipes
                    .iter()
                    .map(|swipe| swipe.elapsed_ms)
                    .sum::<f64>()
        },
    },
    Metric {
        name: "peak RSS (MiB)",
        polarity: Polarity::LowerIsBetter,
        budget: Some(Budget::increase(32.0)),
        measure: |sample| mebibytes_from_bytes(sample.process_rss_bytes_max),
    },
];

fn handler_p95_ms(sample: &Sample, kind: &str) -> f64 {
    let durations = sample
        .swipes
        .iter()
        .flat_map(|swipe| &swipe.handlers)
        .filter(|handler| handler.kind == kind)
        .map(|handler| handler.duration_ms)
        .collect::<Vec<_>>();
    percentile_95(&durations).unwrap_or(f64::NAN)
}

fn frame_intervals_ms(sample: &Sample) -> Vec<f64> {
    sample
        .swipes
        .iter()
        .flat_map(|swipe| &swipe.frame_intervals_ms)
        .copied()
        .collect()
}
