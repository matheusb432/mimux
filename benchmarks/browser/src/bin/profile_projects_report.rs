//! Rendering costs of the production profile editor, excluding setup and persistence.

use std::{sync::Arc, time::Duration};

use anyhow::{Context as _, Result};
use mimux_benchmarks::{
    comparison::{Comparison, Metric, Polarity},
    custom_report::{self, LaunchReport, ReportEnvelope, ReportIdentity},
    progress::Step,
    report_options::ReportOptions,
};
use mimux_browser_benchmarks::{app, browser, handles, pointer::PointerPath, profile_projects};
use parking_lot::Mutex;
use playwright_rs::{expect, protocol::CDPSession};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const DIRECTORY: &str = ".artifacts/benchmarks/profile-projects";
const SCHEMA_VERSION: u32 = 2;
const CATALOG_SIZES: [usize; 2] = [6, 30];
const GESTURES: usize = 28;
const ACTIONS: [&str; 4] = ["remove", "add", "drag-down", "drag-up"];
const METRICS: [Metric<Sample>; 6] = [
    Metric {
        name: "render (ms)",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| sample.layout_ms + sample.style_ms + sample.paint_ms,
    },
    Metric {
        name: "style (ms)",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| sample.style_ms,
    },
    Metric {
        name: "layout (ms)",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| sample.layout_ms,
    },
    Metric {
        name: "paint (ms)",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| sample.paint_ms,
    },
    Metric {
        name: "script (ms)",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| sample.script_ms,
    },
    Metric {
        name: "layouts",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| sample.layout_count,
    },
];
const WORKLOAD: &str = "profile-projects-v2:50-percent-animated-completion:chromium:414x896:6,30-catalog:12-steps-16ms:4-warmup:24-samples";

#[derive(Deserialize, Serialize)]
struct Sample {
    launch: usize,
    projects: usize,
    action: String,
    layout_ms: f64,
    style_ms: f64,
    paint_ms: f64,
    script_ms: f64,
    layout_count: f64,
    style_count: f64,
}

/// Measures profile-editor gestures for each catalog size.
struct ProfileProjectsReport {
    browser_version: String,
}

impl LaunchReport for ProfileProjectsReport {
    type Sample = Sample;
    type Workload = usize;
    type Details = ();

    fn identity(&self) -> ReportIdentity {
        ReportIdentity {
            name: "profile-projects".to_owned(),
            directory: DIRECTORY,
            file_prefix: "",
            schema_version: SCHEMA_VERSION,
            workload: format!("{WORKLOAD}:{}", self.browser_version),
        }
    }

    fn workloads(&self) -> &[usize] {
        &CATALOG_SIZES
    }

    fn workload_label(&self, projects: &usize) -> String {
        format!("{projects} catalog projects")
    }

    async fn measure(
        &self,
        step: &mut Step<'_>,
        launch: usize,
        projects: &usize,
    ) -> Result<Vec<Sample>> {
        measure(step, launch, *projects).await
    }

    fn details(&self) {}

    fn compare(&self, comparison: &mut Comparison<'_, ReportEnvelope<Sample>>) {
        for projects in CATALOG_SIZES {
            for action in ACTIONS {
                comparison.metrics_by_launch(
                    &format!("{projects} projects, {action}"),
                    &METRICS,
                    |sample| sample.launch,
                    |report| action_samples(report, projects, action),
                );
            }
        }
    }
}

fn action_samples<'report>(
    report: &'report ReportEnvelope<Sample>,
    projects: usize,
    action: &str,
) -> Vec<&'report Sample> {
    report
        .samples
        .iter()
        .filter(|sample| sample.projects == projects && sample.action == action)
        .collect()
}

#[tokio::main]
async fn main() -> Result<()> {
    let options = ReportOptions::parse_for("just bench-profile-projects");
    let browser_version = browser::chromium_version().await?;
    custom_report::run(&options, &[ProfileProjectsReport { browser_version }]).await
}

async fn measure(step: &mut Step<'_>, launch: usize, projects: usize) -> Result<Vec<Sample>> {
    step.phase("starting server");
    let workspace = tempfile::tempdir()?;
    let server = app::start(profile_projects::server_options(
        workspace.path(),
        projects,
        projects - 1,
    )?)
    .await?;
    let session = browser::open().await?;
    let outcome = measure_session(step, &session, &server, launch, projects).await;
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
    projects: usize,
) -> Result<Vec<Sample>> {
    let page = &session.page;
    step.phase("opening profile editor");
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
    step.phase("gestures");
    for iteration in 0..GESTURES {
        step.count(iteration, GESTURES);
        let action = ACTIONS[iteration % ACTIONS.len()];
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
                launch,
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
