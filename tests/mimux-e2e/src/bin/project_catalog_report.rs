//! Deterministic Files navigation and repeated catalog RPC measurements.

use std::{
    fs,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, ensure};
use mimux_benchmarks::{
    custom_report::{self, ReportCompatibility, SourceIdentity},
    linux_process::ProcessTree,
    statistics::{median_u64, percentile_u64},
};
use mimux_client::{MimuxClient, request};
use mimux_e2e::{
    app::{self, ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    browser, handles,
};
use mimux_wire::pb::ListProjectsRequest;
use parking_lot::Mutex;
use playwright_rs::{
    expect,
    protocol::{Page, Request},
};
use serde::{Deserialize, Serialize};

const ARTIFACTS: &str = ".artifacts/benchmarks/project-catalog";
const RUNS: u8 = 3;
const PROJECT_IDS: [&str; 32] = [
    "AA", "AB", "AC", "AD", "AE", "AF", "AG", "AH", "AI", "AJ", "AK", "AL", "AM", "AN", "AO", "AP",
    "AQ", "AR", "AS", "AT", "AU", "AV", "AW", "AX", "AY", "AZ", "BA", "BB", "BC", "BD", "BE", "BF",
];
const RPC_REPEATS: usize = 12;
const WORKLOAD: &str =
    "files-project-catalog-v1:chromium-phone:32-projects:24-moves:31s-pause:12-rpcs:sqlx-json";

#[derive(Deserialize, Serialize)]
struct Sample {
    browser_rpc_latency_ms: Vec<f64>,
    browser_sqlite_reads: usize,
    repeated_rpc_latency_ns: Vec<u64>,
    repeated_sqlite_reads: usize,
    process_tree_rss_bytes_max: u64,
    server_rss_bytes_max: u64,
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
    let update = custom_report::parse_update_flag("just bench-projects [--update]")?;
    let root = custom_report::workspace_root()?;
    let directory = root.join(ARTIFACTS);
    let compatibility = ReportCompatibility::release(WORKLOAD.to_owned())?;
    let baseline_path = directory.join("baseline.json");
    let baseline = read_baseline(&baseline_path, &compatibility, update)?;
    fs::create_dir_all(&directory)?;
    let mut samples = Vec::new();
    for launch in 0..RUNS {
        let log = directory.join(format!("server-{launch}.jsonl"));
        let sample = tokio::time::timeout(Duration::from_secs(90), measure(&log)).await??;
        println!(
            "launch {}: browser RPCs={}, SQLite reads={}; repeated RPCs={}, SQLite reads={}",
            launch + 1,
            sample.browser_rpc_latency_ms.len(),
            sample.browser_sqlite_reads,
            sample.repeated_rpc_latency_ns.len(),
            sample.repeated_sqlite_reads
        );
        samples.push(sample);
    }
    let report = Report {
        schema_version: 1,
        compatibility,
        source: custom_report::source_identity(&root)?,
        generated_unix_seconds: custom_report::generated_unix_seconds()?,
        samples,
    };
    custom_report::write_json_atomic(&directory.join("current.json"), &report, "catalog report")?;
    summarize(&report, baseline.as_ref())?;
    if !update {
        ensure!(
            report
                .samples
                .iter()
                .all(|sample| sample.browser_rpc_latency_ms.len() == 1
                    && sample.browser_sqlite_reads == 1
                    && sample.repeated_sqlite_reads == 0),
            "catalog request/read counts exceeded one cold load and zero repeated reads"
        );
    }
    if update {
        custom_report::write_json_atomic(&baseline_path, &report, "catalog baseline")?;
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
        custom_report::read_json(path, "catalog baseline (initialize with --update)")?;
    ensure!(
        report.schema_version == 1 && &report.compatibility == compatibility,
        "catalog baseline is incompatible with this runner or workload"
    );
    Ok(Some(report))
}

async fn measure(log: &Path) -> Result<Sample> {
    let home = tempfile::tempdir()?;
    let projects = fixture(home.path())?;
    let mut options = ServerOptions::tracked_profile(
        "Catalog",
        projects,
        ProfileFileFilterSeed::ProfileProjects,
    )?;
    options.log_path = Some(log.to_owned());
    let server = app::start(options).await?;
    let session = browser::open().await?;
    let requests = capture_catalog_requests(&session.page).await?;
    let process_tree = ProcessTree::new(std::process::id())?;
    let server_tree = ProcessTree::new(server.pid().context("server PID missing")?)?;
    let mut rss_max = process_tree.rss_bytes()?;
    server.authorize(&session.page).await?;
    session.page.goto(&server.origin(), None).await?;
    session
        .page
        .locator(handles::FILES_TAB_BUTTON)
        .click(None)
        .await?;
    expect(session.page.locator(handles::file_row("docs")))
        .to_be_visible()
        .await?;
    for batch in 0..2 {
        if batch == 1 {
            tokio::time::sleep(Duration::from_secs(31)).await;
        }
        navigate(&session.page, &process_tree, &mut rss_max).await?;
    }
    let recorded = requests.lock().clone();
    let mut browser_rpc_latency_ms = Vec::new();
    for request in recorded {
        let timing = request.timing().await?;
        let latency = timing.response_end - timing.request_start;
        ensure!(
            latency.is_finite() && latency >= 0.0,
            "catalog request timing unavailable"
        );
        browser_rpc_latency_ms.push(latency);
    }
    ensure!(
        !browser_rpc_latency_ms.is_empty(),
        "catalog RPC observer recorded no requests"
    );
    let browser_sqlite_reads = catalog_reads(log)?;
    ensure!(
        browser_sqlite_reads > 0,
        "SQLx observer recorded no cold catalog read"
    );
    let client = server.client().await?;
    let repeated_rpc_latency_ns = repeated_requests(&client).await?;
    let repeated_sqlite_reads = catalog_reads(log)? - browser_sqlite_reads;
    rss_max = rss_max.max(process_tree.rss_bytes()?);
    let sample = Sample {
        browser_rpc_latency_ms,
        browser_sqlite_reads,
        repeated_rpc_latency_ns,
        repeated_sqlite_reads,
        process_tree_rss_bytes_max: rss_max,
        server_rss_bytes_max: server_tree.high_water_rss_bytes()?,
    };
    session.context.close().await?;
    Ok(sample)
}

fn fixture(home: &Path) -> Result<Vec<TrackedProjectSeed>> {
    let mut projects = Vec::new();
    for (index, id) in PROJECT_IDS.into_iter().enumerate() {
        let name = if index == 0 {
            "docs".to_owned()
        } else {
            format!("project-{index:02}")
        };
        let path = home.join(&name);
        fs::create_dir_all(path.join("src"))?;
        fs::write(path.join("src/leaf.md"), "catalog journey\n")?;
        projects.push(TrackedProjectSeed::new(
            path,
            id,
            name,
            format!("catalog-{index:02}"),
        ));
    }
    Ok(projects)
}

async fn capture_catalog_requests(page: &Page) -> Result<Arc<Mutex<Vec<Request>>>> {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&requests);
    page.on_request_finished(move |request| {
        if request
            .url()
            .ends_with("/mimux.v1.ProjectService/ListProjects")
        {
            sink.lock().push(request);
        }
        std::future::ready(Ok(()))
    })
    .await?;
    Ok(requests)
}

async fn navigate(page: &Page, tree: &ProcessTree, rss_max: &mut u64) -> Result<()> {
    for _ in 0..3 {
        for (target, visible) in [
            ("docs", "src"),
            ("src", "leaf.md"),
            ("..", "src"),
            ("..", "docs"),
        ] {
            page.locator(handles::file_row(target)).click(None).await?;
            expect(page.locator(handles::file_row(visible)))
                .to_be_visible()
                .await?;
            *rss_max = (*rss_max).max(tree.rss_bytes()?);
        }
    }
    Ok(())
}

async fn repeated_requests(client: &MimuxClient) -> Result<Vec<u64>> {
    let mut timings = Vec::new();
    for _ in 0..RPC_REPEATS {
        let started = Instant::now();
        let response = client
            .projects()
            .list_projects(request(ListProjectsRequest {}))
            .await?;
        timings.push(custom_report::duration_ns(started.elapsed()));
        let projects = response.into_inner().projects;
        ensure!(projects.len() == PROJECT_IDS.len(), "catalog lost projects");
        let ids = projects
            .iter()
            .map(|project| project.id.as_str())
            .collect::<Vec<_>>();
        ensure!(ids == PROJECT_IDS, "catalog changed identity or ordering");
    }
    Ok(timings)
}

fn catalog_reads(log: &Path) -> Result<usize> {
    let mut reads = 0;
    for line in fs::read_to_string(log)?.lines() {
        let Ok(event) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if let Some(sql) = event["fields"]["db.statement"].as_str() {
            let sql = sql.split_whitespace().collect::<Vec<_>>().join(" ");
            if sql.contains("FROM project ORDER BY project_id") {
                reads += 1;
            }
        }
    }
    Ok(reads)
}

fn summarize(report: &Report, baseline: Option<&Report>) -> Result<()> {
    let latencies = report
        .samples
        .iter()
        .flat_map(|sample| sample.repeated_rpc_latency_ns.iter().copied())
        .collect::<Vec<_>>();
    let memory = report
        .samples
        .iter()
        .map(|sample| sample.process_tree_rss_bytes_max)
        .collect::<Vec<_>>();
    println!(
        "repeated RPC latency ns: p50={}, p95={}; median peak process-tree RSS bytes={}",
        median_u64(latencies.iter().copied())?,
        percentile_u64(&latencies, 95)?,
        median_u64(memory.iter().copied())?
    );
    if let Some(baseline) = baseline {
        let before = baseline
            .samples
            .iter()
            .map(|sample| sample.process_tree_rss_bytes_max)
            .collect::<Vec<_>>();
        let limit = median_u64(before.iter().copied())?.saturating_add(32 * 1_024 * 1_024);
        ensure!(
            median_u64(memory.iter().copied())? <= limit,
            "catalog cache exceeded the 32 MiB process-tree RSS increase budget"
        );
        let before = baseline
            .samples
            .iter()
            .flat_map(|sample| sample.repeated_rpc_latency_ns.iter().copied())
            .collect::<Vec<_>>();
        ensure!(
            percentile_u64(&latencies, 95)?
                <= percentile_u64(&before, 95)?.saturating_add(1_000_000),
            "catalog cache exceeded the 1 ms repeated-RPC p95 increase budget"
        );
    }
    Ok(())
}
