//! Deterministic Files navigation and repeated catalog RPC measurements.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, ensure};
use mimux_benchmarks::{
    budget::Budget,
    comparison::{Comparison, Metric, Polarity},
    custom_report::{self, LaunchReport, ReportEnvelope, ReportIdentity},
    linux_process::ProcessTree,
    progress::Step,
    report_options::ReportOptions,
    statistics::{
        duration_ns, mean, mebibytes_from_bytes, microseconds_from_nanoseconds, percentile_95,
    },
};
use mimux_browser_benchmarks::{
    app::{self, ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    browser, handles,
};
use mimux_client::{MimuxClient, request};
use mimux_wire::pb::ListProjectsRequest;
use parking_lot::Mutex;
use playwright_rs::{
    expect,
    protocol::{Page, Request},
};
use serde::{Deserialize, Serialize};

const ARTIFACTS: &str = ".artifacts/benchmarks/project-catalog";
const SCHEMA_VERSION: u32 = 1;
const PROJECT_IDS: [&str; 32] = [
    "AA", "AB", "AC", "AD", "AE", "AF", "AG", "AH", "AI", "AJ", "AK", "AL", "AM", "AN", "AO", "AP",
    "AQ", "AR", "AS", "AT", "AU", "AV", "AW", "AX", "AY", "AZ", "BA", "BB", "BC", "BD", "BE", "BF",
];
const RPC_REPEATS: usize = 12;
const WORKLOAD: &str =
    "files-project-catalog-v1:chromium-phone:32-projects:24-moves:31s-pause:12-rpcs:sqlx-json";
const METRICS: [Metric<Sample>; 3] = [
    Metric {
        name: "repeated catalog RPC (µs)",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: |sample| mean(sample.repeated_rpc_latencies_microseconds()).unwrap_or(f64::NAN),
    },
    Metric {
        name: "repeated catalog RPC p95 (µs)",
        polarity: Polarity::LowerIsBetter,
        budget: Some(Budget::increase(1_000.0)),
        measure: |sample| {
            percentile_95(
                &sample
                    .repeated_rpc_latencies_microseconds()
                    .collect::<Vec<_>>(),
            )
            .unwrap_or(f64::NAN)
        },
    },
    Metric {
        name: "peak process-tree RSS (MiB)",
        polarity: Polarity::LowerIsBetter,
        budget: Some(Budget::increase(32.0)),
        measure: |sample| mebibytes_from_bytes(sample.process_tree_rss_bytes_max),
    },
];

#[derive(Deserialize, Serialize)]
struct Sample {
    browser_rpc_latency_ms: Vec<f64>,
    browser_sqlite_reads: usize,
    repeated_rpc_latency_ns: Vec<u64>,
    repeated_sqlite_reads: usize,
    process_tree_rss_bytes_max: u64,
    server_rss_bytes_max: u64,
}

impl Sample {
    fn repeated_rpc_latencies_microseconds(&self) -> impl Iterator<Item = f64> {
        self.repeated_rpc_latency_ns
            .iter()
            .copied()
            .map(microseconds_from_nanoseconds)
    }
}

/// Measures Files navigation and repeated catalog requests against one tracked catalog.
struct ProjectCatalogReport {
    browser_version: String,
    /// Receives each launch's server statement log.
    directory: PathBuf,
}

impl LaunchReport for ProjectCatalogReport {
    type Sample = Sample;
    type Workload = ();
    type Details = ();

    fn identity(&self) -> ReportIdentity {
        ReportIdentity {
            name: "project-catalog".to_owned(),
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
        let log = self.directory.join(format!("server-{}.jsonl", launch - 1));
        Ok(vec![measure(step, &log).await?])
    }

    fn step_summary(&self, samples: &[Sample]) -> String {
        samples
            .iter()
            .map(|sample| {
                format!(
                    "browser RPCs={}, SQLite reads={}; repeated RPCs={}, SQLite reads={}",
                    sample.browser_rpc_latency_ms.len(),
                    sample.browser_sqlite_reads,
                    sample.repeated_rpc_latency_ns.len(),
                    sample.repeated_sqlite_reads
                )
            })
            .collect::<Vec<_>>()
            .join("; ")
    }

    fn details(&self) {}

    fn compare(&self, comparison: &mut Comparison<'_, ReportEnvelope<Sample>>) {
        comparison.metrics(
            &format!("{} projects", PROJECT_IDS.len()),
            &METRICS,
            |report| report.samples.iter().collect(),
        );
    }

    fn check_acceptance(&self, current: &ReportEnvelope<Sample>) -> Result<()> {
        ensure!(
            current
                .samples
                .iter()
                .all(|sample| sample.browser_rpc_latency_ms.len() == 1
                    && sample.browser_sqlite_reads == 1
                    && sample.repeated_sqlite_reads == 0),
            "catalog request/read counts exceeded one cold load and zero repeated reads"
        );
        Ok(())
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let options = ReportOptions::parse_for("just bench-projects");
    let report = ProjectCatalogReport {
        browser_version: browser::chromium_version().await?,
        directory: custom_report::workspace_root()?.join(ARTIFACTS),
    };
    custom_report::run(&options, &[report]).await
}

async fn measure(step: &mut Step<'_>, log: &Path) -> Result<Sample> {
    step.phase("starting server");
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
            step.phase("waiting 31s for the catalog cache to go stale");
            tokio::time::sleep(Duration::from_secs(31)).await;
        }
        step.phase(format!("navigating Files, batch {}/2", batch + 1));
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
    step.phase("repeating catalog RPCs");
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
    session.close().await?;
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
        timings.push(duration_ns(started.elapsed()));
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
