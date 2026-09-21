//! Release-browser profile-project list rendering measurements.

use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, ensure};
use mimux_benchmarks::custom_report::{self, ReportCompatibility, SourceIdentity};
use mimux_e2e::{app, browser, handles, profile_projects};
use playwright_rs::{
    expect,
    protocol::{AriaRole, CDPSession, GetByRoleOptions, Page},
};
use serde::{Deserialize, Serialize};

const ARTIFACTS: &str = ".artifacts/benchmarks/terminal-picker";
const WORKLOAD: &str =
    "terminal-picker-v1:chromium:414x896:30-profile-projects:4-warmup:24-samples:3-launches";
const LAUNCHES: usize = 3;
const PROJECTS: usize = 30;
const WARMUP_SAMPLES: usize = 4;
const MEASURED_SAMPLES: usize = 24;

#[derive(Deserialize, Serialize)]
struct Sample {
    elapsed_ms: f64,
    task_ms: f64,
    script_ms: f64,
    layout_ms: f64,
    style_ms: f64,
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
    let update = custom_report::parse_update_flag("just bench-terminal-picker [--update]")?;
    ensure!(
        browser::Engine::from_env()? == browser::Engine::Chromium,
        "terminal picker report requires Chromium"
    );
    let root = custom_report::workspace_root()?;
    let directory = root.join(ARTIFACTS);
    let compatibility = report_compatibility().await?;
    let baseline_path = directory.join("baseline.json");
    let baseline = read_baseline(&baseline_path, &compatibility, update)?;
    fs::create_dir_all(&directory)?;
    let mut samples = Vec::with_capacity(LAUNCHES * MEASURED_SAMPLES);
    for launch in 1..=LAUNCHES {
        let launch_samples = tokio::time::timeout(Duration::from_secs(120), measure()).await??;
        println!(
            "completed launch {launch}: {} samples",
            launch_samples.len()
        );
        samples.extend(launch_samples);
    }
    let report = Report {
        schema_version: 1,
        compatibility,
        source: custom_report::source_identity(&root)?,
        generated_unix_seconds: custom_report::generated_unix_seconds()?,
        samples,
    };
    custom_report::write_json_atomic(
        &directory.join("current.json"),
        &report,
        "terminal picker report",
    )?;
    print_summary("current", &report);
    if let Some(baseline) = &baseline {
        print_summary("baseline", baseline);
    }
    if update {
        custom_report::write_json_atomic(&baseline_path, &report, "terminal picker baseline")?;
    }
    Ok(())
}

async fn report_compatibility() -> Result<ReportCompatibility<String>> {
    let probe = browser::open().await?;
    let version = probe
        .browser_cdp_session()
        .await?
        .send("Browser.getVersion", None)
        .await?;
    probe.close().await?;
    ReportCompatibility::release(format!("{WORKLOAD}:{version}"))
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
        custom_report::read_json(path, "terminal picker baseline (initialize with --update)")?;
    ensure!(
        report.schema_version == 1 && &report.compatibility == compatibility,
        "terminal picker baseline is incompatible"
    );
    Ok(Some(report))
}

async fn measure() -> Result<Vec<Sample>> {
    let workspace = tempfile::tempdir()?;
    let options = profile_projects::server_options(workspace.path(), PROJECTS, PROJECTS)?;
    let server = app::start(options).await?;
    let session = browser::open().await?;
    let outcome = measure_session(&session, &server).await;
    let close = session.close().await;
    let samples = outcome?;
    close?;
    Ok(samples)
}

async fn measure_session(
    session: &browser::Session,
    server: &app::ServerProcess,
) -> Result<Vec<Sample>> {
    let page = &session.page;
    server.authorize(page).await?;
    page.goto(&server.origin(), None).await?;
    let rows = page.get_by_test_id(handles::SESSION_BUTTON.value());
    expect(rows.clone()).to_have_count(PROJECTS).await?;
    profile_projects::settle(page).await?;
    let cdp = session.context.new_cdp_session(page).await?;
    cdp.send("Performance.enable", None).await?;
    let mut samples = Vec::with_capacity(MEASURED_SAMPLES);
    for iteration in 0..(WARMUP_SAMPLES + MEASURED_SAMPLES) {
        open_profile_settings(page, &rows).await?;
        let before = performance_metrics(&cdp).await?;
        let started = Instant::now();
        button(page, "Back").click(None).await?;
        expect(rows.clone()).to_have_count(PROJECTS).await?;
        profile_projects::settle(page).await?;
        let elapsed_ms = started.elapsed().as_secs_f64() * 1_000.0;
        let after = performance_metrics(&cdp).await?;
        if iteration >= WARMUP_SAMPLES {
            samples.push(Sample::from_metrics(elapsed_ms, before, after));
        }
    }
    cdp.detach().await?;
    Ok(samples)
}

async fn open_profile_settings(page: &Page, rows: &playwright_rs::Locator) -> Result<()> {
    button(page, "Profile settings").click(None).await?;
    expect(rows.clone()).to_have_count(0).await?;
    expect(page.get_by_test_id("profile-terminal-layout"))
        .to_be_visible()
        .await?;
    profile_projects::settle(page).await
}

fn button(page: &Page, name: &str) -> playwright_rs::Locator {
    page.get_by_role(
        AriaRole::Button,
        Some(GetByRoleOptions::default().name(name).exact(true)),
    )
}

#[derive(Clone, Copy)]
struct PerformanceMetrics {
    task_seconds: f64,
    script_seconds: f64,
    layout_seconds: f64,
    style_seconds: f64,
    layout_count: f64,
    style_count: f64,
}

async fn performance_metrics(cdp: &CDPSession) -> Result<PerformanceMetrics> {
    let response = cdp.send("Performance.getMetrics", None).await?;
    let metrics = response["result"]["metrics"]
        .as_array()
        .context("missing browser performance metrics")?;
    let metric = |name: &str| {
        metrics
            .iter()
            .find(|metric| metric["name"] == name)
            .and_then(|metric| metric["value"].as_f64())
            .with_context(|| format!("missing {name}"))
    };
    Ok(PerformanceMetrics {
        task_seconds: metric("TaskDuration")?,
        script_seconds: metric("ScriptDuration")?,
        layout_seconds: metric("LayoutDuration")?,
        style_seconds: metric("RecalcStyleDuration")?,
        layout_count: metric("LayoutCount")?,
        style_count: metric("RecalcStyleCount")?,
    })
}

impl Sample {
    fn from_metrics(
        elapsed_ms: f64,
        before: PerformanceMetrics,
        after: PerformanceMetrics,
    ) -> Self {
        Self {
            elapsed_ms,
            task_ms: (after.task_seconds - before.task_seconds) * 1_000.0,
            script_ms: (after.script_seconds - before.script_seconds) * 1_000.0,
            layout_ms: (after.layout_seconds - before.layout_seconds) * 1_000.0,
            style_ms: (after.style_seconds - before.style_seconds) * 1_000.0,
            layout_count: after.layout_count - before.layout_count,
            style_count: after.style_count - before.style_count,
        }
    }
}

fn percentile(report: &Report, metric: fn(&Sample) -> f64, percent: usize) -> f64 {
    let mut values = report.samples.iter().map(metric).collect::<Vec<_>>();
    values.sort_by(f64::total_cmp);
    values[(values.len() * percent).div_ceil(100).saturating_sub(1)]
}

fn print_summary(label: &str, report: &Report) {
    println!(
        "{label}: entry wall p50/p95 {:.3}/{:.3} ms; task p50/p95 {:.3}/{:.3} ms; script p50/p95 {:.3}/{:.3} ms; layout/style p50 {:.3}/{:.3} ms; layout/style counts p50 {:.0}/{:.0}",
        percentile(report, |sample| sample.elapsed_ms, 50),
        percentile(report, |sample| sample.elapsed_ms, 95),
        percentile(report, |sample| sample.task_ms, 50),
        percentile(report, |sample| sample.task_ms, 95),
        percentile(report, |sample| sample.script_ms, 50),
        percentile(report, |sample| sample.script_ms, 95),
        percentile(report, |sample| sample.layout_ms, 50),
        percentile(report, |sample| sample.style_ms, 50),
        percentile(report, |sample| sample.layout_count, 50),
        percentile(report, |sample| sample.style_count, 50),
    );
}
