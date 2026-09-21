//! Rendering costs of the production profile editor, excluding setup and persistence.

use std::{fs, sync::Arc, time::Duration};

use anyhow::{Context as _, Result, ensure};
use mimux_benchmarks::custom_report::{self, ReportCompatibility, SourceIdentity};
use mimux_e2e::{app, browser, handles, pointer::PointerPath, profile_projects};
use parking_lot::Mutex;
use playwright_rs::{expect, protocol::CDPSession};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const DIRECTORY: &str = ".artifacts/benchmarks/profile-projects";
const WORKLOAD: &str = "profile-projects-v2:50-percent-animated-completion:chromium:414x896:6,30-catalog:12-steps-16ms:4-warmup:24-samples:3-launches";

#[derive(Deserialize, Serialize)]
struct Sample {
    projects: usize,
    action: String,
    layout_ms: f64,
    style_ms: f64,
    paint_ms: f64,
    script_ms: f64,
    layout_count: f64,
    style_count: f64,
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
    let update = custom_report::parse_update_flag("just bench-profile-projects [--update]")?;
    ensure!(
        browser::Engine::from_env()? == browser::Engine::Chromium,
        "Chromium required"
    );
    let root = custom_report::workspace_root()?;
    let directory = root.join(DIRECTORY);
    let baseline_path = directory.join("baseline.json");
    let probe = browser::open().await?;
    let version = probe
        .browser_cdp_session()
        .await?
        .send("Browser.getVersion", None)
        .await?;
    probe.close().await?;
    let compatibility = ReportCompatibility::release(format!("{WORKLOAD}:{version}"))?;
    let baseline: Option<Report> = if update && !baseline_path.exists() {
        None
    } else {
        let baseline: Report = custom_report::read_json(
            &baseline_path,
            "profile editor baseline; initialize with --update",
        )?;
        ensure!(
            baseline.schema_version == 1 && baseline.compatibility == compatibility,
            "incompatible profile editor baseline"
        );
        Some(baseline)
    };
    let mut samples = Vec::new();
    for launch in 1..=3 {
        for projects in [6, 30] {
            samples
                .extend(tokio::time::timeout(Duration::from_secs(120), measure(projects)).await??);
            println!("completed launch {launch}, {projects} catalog projects");
        }
    }
    let report = Report {
        schema_version: 1,
        compatibility,
        source: custom_report::source_identity(&root)?,
        generated_unix_seconds: custom_report::generated_unix_seconds()?,
        samples,
    };
    fs::create_dir_all(&directory)?;
    custom_report::write_json_atomic(
        &directory.join("current.json"),
        &report,
        "profile editor report",
    )?;
    for projects in [6, 30] {
        for action in ["remove", "add", "drag-down", "drag-up"] {
            print_metrics("current", &report, projects, action);
            baseline
                .as_ref()
                .inspect(|baseline| print_metrics("baseline", baseline, projects, action));
        }
    }
    if update {
        custom_report::write_json_atomic(&baseline_path, &report, "profile editor baseline")?;
    }
    Ok(())
}

async fn measure(projects: usize) -> Result<Vec<Sample>> {
    let workspace = tempfile::tempdir()?;
    let server = app::start(profile_projects::server_options(
        workspace.path(),
        projects,
        projects - 1,
    )?)
    .await?;
    let session = browser::open().await?;
    let outcome = measure_session(&session, &server, projects).await;
    let close = session.close().await;
    let samples = outcome?;
    close?;
    Ok(samples)
}

async fn measure_session(
    session: &browser::Session,
    server: &app::ServerProcess,
    projects: usize,
) -> Result<Vec<Sample>> {
    let page = &session.page;
    profile_projects::open(page, server, projects).await?;
    let cdp = session.context.new_cdp_session(page).await?;
    cdp.send("Performance.enable", None).await?;
    let trace = Arc::new(Mutex::new(Vec::<Value>::new()));
    let trace_events = Arc::clone(&trace);
    cdp.on("Tracing.dataCollected", move |event| {
        if let Some(events) = event["value"].as_array() {
            trace_events.lock().extend_from_slice(events);
        }
        async { Ok(()) }
    });
    let complete = Arc::new(tokio::sync::Notify::new());
    let notify = Arc::clone(&complete);
    cdp.on("Tracing.tracingComplete", move |_| {
        notify.notify_one();
        async { Ok(()) }
    });
    let mut samples = Vec::new();
    for iteration in 0..28 {
        let action = ["remove", "add", "drag-down", "drag-up"][iteration % 4];
        let drag = iteration % 4 >= 2;
        let project = if drag { "PAB" } else { "PAA" };
        let row = page.get_by_test_id(&handles::profile_project_option(project));
        let path = PointerPath::project(&row, drag, action == "drag-up").await?;
        profile_projects::settle(page).await?;
        trace.lock().clear();
        cdp.send(
            "Tracing.start",
            Some(json!({"categories": "devtools.timeline", "transferMode": "ReportEvents"})),
        )
        .await?;
        let before = metrics(&cdp).await?;
        path.run().await?;
        profile_projects::settle(page).await?;
        let after = metrics(&cdp).await?;
        cdp.send("Tracing.end", None).await?;
        tokio::time::timeout(Duration::from_secs(10), complete.notified()).await?;
        let paint_ms = trace
            .lock()
            .iter()
            .filter(|event| event["name"] == "Paint" && event["ph"] == "X")
            .filter_map(|event| event["dur"].as_f64())
            .sum::<f64>()
            / 1000.0;
        // Outcome checks are deliberately after the measured rendering window.
        if drag {
            expect(row.locator(".profile-project-position"))
                .to_have_text(if action == "drag-down" { "3" } else { "1" })
                .await?;
        } else {
            expect(row.locator(".profile-project-row"))
                .to_have_attribute(
                    "data-membership",
                    if action == "add" {
                        "selected"
                    } else {
                        "available"
                    },
                )
                .await?;
        }
        if iteration >= 4 {
            samples.push(Sample {
                projects,
                action: action.to_owned(),
                layout_ms: (after[0] - before[0]) * 1000.0,
                style_ms: (after[1] - before[1]) * 1000.0,
                script_ms: (after[2] - before[2]) * 1000.0,
                layout_count: after[3] - before[3],
                style_count: after[4] - before[4],
                paint_ms,
            });
        }
    }
    cdp.detach().await?;
    Ok(samples)
}

async fn metrics(cdp: &CDPSession) -> Result<[f64; 5]> {
    let result = cdp.send("Performance.getMetrics", None).await?;
    let metrics = result["result"]["metrics"]
        .as_array()
        .context("missing browser metrics")?;
    let mut values = [0.0; 5];
    for (index, name) in [
        "LayoutDuration",
        "RecalcStyleDuration",
        "ScriptDuration",
        "LayoutCount",
        "RecalcStyleCount",
    ]
    .into_iter()
    .enumerate()
    {
        values[index] = metrics
            .iter()
            .find(|metric| metric["name"] == name)
            .and_then(|metric| metric["value"].as_f64())
            .with_context(|| format!("missing {name}"))?;
    }
    Ok(values)
}

fn print_metrics(label: &str, report: &Report, projects: usize, action: &str) {
    let samples = report
        .samples
        .iter()
        .filter(|sample| sample.projects == projects && sample.action == action)
        .collect::<Vec<_>>();
    let percentile = |metric: fn(&Sample) -> f64, percent: usize| {
        let mut values = samples
            .iter()
            .map(|sample| metric(sample))
            .collect::<Vec<_>>();
        values.sort_by(f64::total_cmp);
        values[(values.len() * percent).div_ceil(100).saturating_sub(1)]
    };
    println!(
        "{label} {projects} {action}: render p50/p95 {:.3}/{:.3} ms; style/layout/paint p50 {:.3}/{:.3}/{:.3} ms; script p50 {:.3} ms; layouts {:.0}",
        percentile(|s| s.layout_ms + s.style_ms + s.paint_ms, 50),
        percentile(|s| s.layout_ms + s.style_ms + s.paint_ms, 95),
        percentile(|s| s.style_ms, 50),
        percentile(|s| s.layout_ms, 50),
        percentile(|s| s.paint_ms, 50),
        percentile(|s| s.script_ms, 50),
        percentile(|s| s.layout_count, 50)
    );
}
