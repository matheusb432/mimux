//! Source preview opening, retained memory, and cached reopening in a release browser.

use std::{fs, path::Path, time::Duration};

use anyhow::{Context as _, Result};
use mimux_benchmarks::{
    comparison::{Comparison, Metric, Polarity},
    custom_report::{self, LaunchReport, ReportEnvelope, ReportIdentity},
    progress::Step,
    report_options::ReportOptions,
    statistics::mebibytes_from_bytes,
};
use mimux_browser_benchmarks::{
    app::{self, ServerOptions},
    browser::{
        self,
        metrics::{Snapshot, install_memory_probe, snapshot},
    },
    console, fixtures, handles, profile_projects,
};
use playwright_rs::{
    expect,
    protocol::{AriaRole, CDPSession, GetByRoleOptions, WaitForOptions, WaitForState},
};
use serde::{Deserialize, Serialize};

struct SourceFixture {
    file: &'static str,
    bytes: usize,
    line: &'static str,
    first_row_prefix: &'static str,
}

const SOURCE_LINE: &str = "pub fn sample() -> &'static str { \"source preview fixture\" }\n";
const WORKLOADS: [SourceFixture; 4] = [
    SourceFixture {
        file: "highlight.rs",
        bytes: 256 * 1024,
        line: SOURCE_LINE,
        first_row_prefix: "pub fn sample",
    },
    SourceFixture {
        file: "medium.txt",
        bytes: 8 * 1024 * 1024,
        line: SOURCE_LINE,
        first_row_prefix: "pub fn sample",
    },
    SourceFixture {
        file: "short-lines.txt",
        bytes: 8 * 1024 * 1024,
        line: "x\n",
        first_row_prefix: "x",
    },
    SourceFixture {
        file: "long-line.txt",
        bytes: 8 * 1024 * 1024,
        line: "x",
        first_row_prefix: "xxxx",
    },
];
const REOPENS: usize = 8;
const METRICS: [Metric<Sample>; 4] = [
    Metric {
        name: "open CPU (ms)",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| sample.open_cpu_ms,
    },
    Metric {
        name: "cached reopen CPU (ms)",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| sample.reopen_cpu_ms,
    },
    Metric {
        name: "renderer PSS (MiB)",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| mebibytes_from_bytes(sample.open.renderer_pss_bytes),
    },
    Metric {
        name: "WASM linear (MiB)",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| mebibytes_from_bytes(sample.open.wasm_linear_bytes),
    },
];

#[derive(Deserialize, Serialize)]
struct Sample {
    file: String,
    wasm_asset: String,
    bytes: usize,
    open_cpu_ms: f64,
    reopen_cpu_ms: f64,
    before: Snapshot,
    open: Snapshot,
    reopened: Snapshot,
}

struct FilePreviewReport {
    browser_version: String,
}

impl LaunchReport for FilePreviewReport {
    type Sample = Sample;
    type Workload = SourceFixture;
    type Details = ();

    fn identity(&self) -> ReportIdentity {
        ReportIdentity {
            name: "file-preview".to_owned(),
            directory: ".artifacts/benchmarks/file-preview",
            file_prefix: "",
            schema_version: 5,
            workload: format!(
                "file-preview-v5:{}:414x896:256KiB-rust,8MiB-text,8MiB-short-lines,8MiB-long-line:8-reopens:thread-cpu:detached-waits,gc",
                self.browser_version
            ),
        }
    }

    fn workloads(&self) -> &[Self::Workload] {
        &WORKLOADS
    }

    fn workload_label(&self, fixture: &Self::Workload) -> String {
        fixture.file.to_owned()
    }

    async fn measure(
        &self,
        step: &mut Step<'_>,
        _launch: usize,
        fixture: &Self::Workload,
    ) -> Result<Vec<Sample>> {
        Ok(vec![measure(step, fixture).await?])
    }

    fn details(&self) {}

    fn compare(&self, comparison: &mut Comparison<'_, ReportEnvelope<Sample>>) {
        for SourceFixture { file, .. } in WORKLOADS {
            comparison.metrics(file, &METRICS, |report| {
                report
                    .samples
                    .iter()
                    .filter(|sample| sample.file == file)
                    .collect()
            });
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let options = ReportOptions::parse_for("just bench-file-preview");
    let browser_version = browser::chromium_version().await?;
    custom_report::run(&options, &[FilePreviewReport { browser_version }]).await
}

async fn measure(step: &mut Step<'_>, fixture: &SourceFixture) -> Result<Sample> {
    step.phase("preparing source file");
    let file = fixture.file;
    let workspace = tempfile::tempdir()?;
    let source = fixture.line.repeat(fixture.bytes / fixture.line.len());
    let bytes = source.len();
    fs::write(workspace.path().join(file), source)?;
    let directory = custom_report::workspace_root()?.join(".artifacts/benchmarks/file-preview");
    fs::create_dir_all(&directory)?;
    let server = app::start(ServerOptions {
        log_path: Some(directory.join(format!("{file}-server.log"))),
        home: Some(workspace.path().to_owned()),
        multiplexer: Some(fixtures::tmux(&[])?),
        ..ServerOptions::default()
    })
    .await?;
    let session = browser::open().await?;
    let errors = console::capture_errors(&session.page).await?;
    let result = measure_session(step, &session, &server, fixture, bytes).await;
    if result.is_err()
        && let Ok(state) = session.page.locator("body").aria_snapshot(None).await
    {
        let _ = fs::write(directory.join(format!("{file}-failure.txt")), state);
    }
    let _ = session
        .page
        .screenshot_to_file(&directory.join(format!("{file}.png")), None)
        .await;
    let closed = session.close().await;
    let sample = result?;
    closed?;
    errors.assert_silent()?;
    Ok(sample)
}

async fn measure_session(
    step: &mut Step<'_>,
    session: &browser::Session,
    server: &app::ServerProcess,
    fixture: &SourceFixture,
    bytes: usize,
) -> Result<Sample> {
    let page = &session.page;
    let file = fixture.file;
    install_memory_probe(page).await?;
    server.authorize(page).await?;
    page.goto(&server.url("/files"), None).await?;
    let row = page.locator(handles::file_row(file));
    expect(row.clone()).to_be_visible().await?;
    profile_projects::settle(page).await?;
    let wasm_asset = page
        .locator("link[type='application/wasm']")
        .get_attribute("href")
        .await?
        .context("missing served WASM asset")?;
    let browser_cdp = session.browser_cdp_session().await?;
    let cdp = session.context.new_cdp_session(page).await?;
    cdp.send(
        "Performance.enable",
        Some(serde_json::json!({ "timeDomain": "threadTicks" })),
    )
    .await?;
    let before = snapshot(&browser_cdp, &cdp).await?;
    let preview = page.get_by_test_id(handles::FILES_SOURCE_PREVIEW.value());
    step.phase("opening source preview");
    let started = task_seconds(&cdp).await?;
    row.click(None).await?;
    expect(preview.clone())
        .with_timeout(Duration::from_secs(30))
        .to_be_visible()
        .await?;
    profile_projects::settle(page).await?;
    let open_cpu_ms = (task_seconds(&cdp).await? - started) * 1000.0;
    expect(preview.locator(".files-source-row").first())
        .to_contain_text(fixture.first_row_prefix)
        .await?;
    let open = snapshot(&browser_cdp, &cdp).await?;
    if Path::new(file)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("rs"))
    {
        expect(preview.locator(".syntax-keyword").first())
            .to_be_visible()
            .await?;
    }
    let close = page.get_by_role(
        AriaRole::Button,
        Some(
            GetByRoleOptions::default()
                .name(format!("Close: {file}"))
                .exact(true),
        ),
    );
    let mut reopen_cpu_ms = 0.0;
    step.phase("reopening cached source");
    for iteration in 0..REOPENS {
        step.count(iteration, REOPENS);
        close.click(None).await?;
        // The pinned count() implementation retains handles for intermediate matches.
        preview
            .wait_for(
                WaitForOptions::builder()
                    .state(WaitForState::Detached)
                    .timeout(5_000.0)
                    .build(),
            )
            .await?;
        profile_projects::settle(page).await?;
        let started = task_seconds(&cdp).await?;
        row.click(None).await?;
        expect(preview.clone()).to_be_visible().await?;
        profile_projects::settle(page).await?;
        reopen_cpu_ms += (task_seconds(&cdp).await? - started) * 1000.0;
    }
    let reopened = snapshot(&browser_cdp, &cdp).await?;
    expect(preview.locator(".files-source-row").first())
        .to_contain_text(fixture.first_row_prefix)
        .await?;

    Ok(Sample {
        file: file.to_owned(),
        wasm_asset,
        bytes,
        open_cpu_ms,
        reopen_cpu_ms: reopen_cpu_ms / f64::from(u32::try_from(REOPENS)?),
        before,
        open,
        reopened,
    })
}

async fn task_seconds(cdp: &CDPSession) -> Result<f64> {
    let response = cdp.send("Performance.getMetrics", None).await?;
    response["result"]["metrics"]
        .as_array()
        .context("missing performance metrics")?
        .iter()
        .find(|metric| metric["name"] == "TaskDuration")
        .and_then(|metric| metric["value"].as_f64())
        .context("missing TaskDuration")
}
