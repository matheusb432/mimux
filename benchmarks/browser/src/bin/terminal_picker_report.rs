//! Release-browser profile-project list rendering measurements.

use std::time::Instant;

use anyhow::{Context as _, Result};
use mimux_benchmarks::{
    comparison::{Comparison, Metric, Polarity},
    custom_report::{self, LaunchReport, ReportEnvelope, ReportIdentity},
    progress::Step,
    report_options::ReportOptions,
};
use mimux_browser_benchmarks::{app, browser, handles, profile_projects};
use playwright_rs::{
    expect,
    protocol::{AriaRole, CDPSession, GetByRoleOptions, Page},
};
use serde::{Deserialize, Serialize};

const ARTIFACTS: &str = ".artifacts/benchmarks/terminal-picker";
const SCHEMA_VERSION: u32 = 2;
const WORKLOAD: &str =
    "terminal-picker-v1:chromium:414x896:30-profile-projects:4-warmup:24-samples";
const PROJECTS: usize = 30;
const WARMUP_SAMPLES: usize = 4;
const MEASURED_SAMPLES: usize = 24;
const METRICS: [Metric<Sample>; 7] = [
    Metric {
        name: "entry wall (ms)",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| sample.elapsed_ms,
    },
    Metric {
        name: "task (ms)",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| sample.task_ms,
    },
    Metric {
        name: "script (ms)",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| sample.script_ms,
    },
    Metric {
        name: "layout (ms)",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| sample.layout_ms,
    },
    Metric {
        name: "style (ms)",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| sample.style_ms,
    },
    Metric {
        name: "layouts",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| sample.layout_count,
    },
    Metric {
        name: "style recalculations",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| sample.style_count,
    },
];

#[derive(Deserialize, Serialize)]
struct Sample {
    launch: usize,
    elapsed_ms: f64,
    task_ms: f64,
    script_ms: f64,
    layout_ms: f64,
    style_ms: f64,
    layout_count: f64,
    style_count: f64,
}

/// Measures returning from profile settings to the profile-project list.
struct TerminalPickerReport {
    browser_version: String,
}

impl LaunchReport for TerminalPickerReport {
    type Sample = Sample;
    type Workload = ();
    type Details = ();

    fn identity(&self) -> ReportIdentity {
        ReportIdentity {
            name: "terminal-picker".to_owned(),
            directory: ARTIFACTS,
            file_prefix: "",
            schema_version: SCHEMA_VERSION,
            workload: format!("{WORKLOAD}:{}", self.browser_version),
        }
    }

    fn workloads(&self) -> &[()] {
        &[()]
    }

    async fn measure(&self, step: &mut Step<'_>, launch: usize, (): &()) -> Result<Vec<Sample>> {
        measure(step, launch).await
    }

    fn details(&self) {}

    fn compare(&self, comparison: &mut Comparison<'_, ReportEnvelope<Sample>>) {
        comparison.metrics_by_launch(
            &format!("{PROJECTS} projects"),
            &METRICS,
            |sample| sample.launch,
            |report| report.samples.iter().collect(),
        );
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let options = ReportOptions::parse_for("just bench-terminal-picker");
    let browser_version = browser::chromium_version().await?;
    custom_report::run(&options, &[TerminalPickerReport { browser_version }]).await
}

async fn measure(step: &mut Step<'_>, launch: usize) -> Result<Vec<Sample>> {
    step.phase("starting server");
    let workspace = tempfile::tempdir()?;
    let options = profile_projects::server_options(workspace.path(), PROJECTS, PROJECTS)?;
    let server = app::start(options).await?;
    let session = browser::open().await?;
    let outcome = measure_session(step, &session, &server, launch).await;
    let close = session.close().await;
    let samples = outcome?;
    close?;
    Ok(samples)
}

async fn measure_session(
    step: &mut Step<'_>,
    session: &browser::Session,
    server: &app::ServerProcess,
    launch: usize,
) -> Result<Vec<Sample>> {
    let page = &session.page;
    step.phase("opening the project list");
    server.authorize(page).await?;
    page.goto(&server.origin(), None).await?;
    let rows = page.get_by_test_id(handles::SESSION_BUTTON.value());
    expect(rows.clone()).to_have_count(PROJECTS).await?;
    profile_projects::settle(page).await?;
    let cdp = session.context.new_cdp_session(page).await?;
    cdp.send("Performance.enable", None).await?;
    let mut samples = Vec::with_capacity(MEASURED_SAMPLES);
    step.phase("returning from profile settings");
    for iteration in 0..(WARMUP_SAMPLES + MEASURED_SAMPLES) {
        step.count(iteration, WARMUP_SAMPLES + MEASURED_SAMPLES);
        open_profile_settings(page, &rows).await?;
        let before = performance_metrics(&cdp).await?;
        let started = Instant::now();
        button(page, "Back").click(None).await?;
        expect(rows.clone()).to_have_count(PROJECTS).await?;
        profile_projects::settle(page).await?;
        let elapsed_ms = started.elapsed().as_secs_f64() * 1_000.0;
        let after = performance_metrics(&cdp).await?;
        if iteration >= WARMUP_SAMPLES {
            samples.push(Sample::from_metrics(launch, elapsed_ms, before, after));
        }
    }
    cdp.detach().await?;
    Ok(samples)
}

async fn open_profile_settings(page: &Page, rows: &playwright_rs::Locator) -> Result<()> {
    button(page, "Manage profile").click(None).await?;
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
        launch: usize,
        elapsed_ms: f64,
        before: PerformanceMetrics,
        after: PerformanceMetrics,
    ) -> Self {
        Self {
            launch,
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
