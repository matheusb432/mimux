//! Browser-only terminal retention and tab-switch CPU measurements.

use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result};
use mimux_benchmarks::{
    comparison::{Comparison, Metric, Polarity},
    custom_report::{self, LaunchReport, ReportEnvelope, ReportIdentity},
    progress::Step,
    report_options::ReportOptions,
    statistics::mebibytes_from_bytes,
};
use mimux_browser_benchmarks::{
    app::{self, ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    browser,
    browser::metrics::{Snapshot, install_memory_probe, renderer_cpu_seconds, snapshot},
    handles, terminal,
};
use playwright_rs::expect;
use serde::{Deserialize, Serialize};

const ARTIFACTS: &str = ".artifacts/benchmarks/terminal-browser";
const SCHEMA_VERSION: u32 = 5;
const WORKLOADS: [(usize, bool); 4] = [(4, false), (10, false), (4, true), (10, true)];
const SWITCHES: u16 = 200;
const METRICS: [Metric<Sample>; 3] = [
    Metric {
        name: "switch CPU (ms)",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: Sample::switch_cpu_ms,
    },
    Metric {
        name: "stationary CPU (ms/s)",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: Sample::stationary_cpu_ms_per_second,
    },
    Metric {
        name: "renderer PSS (MiB)",
        polarity: Polarity::LowerIsBetter,
        budget: None,
        measure: Sample::renderer_pss_mebibytes,
    },
];
const IDS: [&str; 10] = ["AA", "AB", "AC", "AD", "AE", "AF", "AG", "AH", "AI", "AJ"];

#[derive(Deserialize, Serialize)]
struct Sample {
    terminals: usize,
    streaming: bool,
    stationary_cpu_seconds: f64,
    stationary_elapsed_seconds: f64,
    switch_cpu_seconds: f64,
    before: Snapshot,
    after_idle: Snapshot,
    after: Snapshot,
}

impl Sample {
    fn switch_cpu_ms(&self) -> f64 {
        self.switch_cpu_seconds * 1000.0 / f64::from(SWITCHES)
    }

    fn stationary_cpu_ms_per_second(&self) -> f64 {
        self.stationary_cpu_seconds * 1000.0 / self.stationary_elapsed_seconds
    }

    fn renderer_pss_mebibytes(&self) -> f64 {
        mebibytes_from_bytes(self.after.renderer_pss_bytes)
    }
}

/// Measures renderer retention and tab-switch CPU for each terminal workload.
struct TerminalBrowserReport {
    browser_version: String,
}

impl LaunchReport for TerminalBrowserReport {
    type Sample = Sample;
    type Workload = (usize, bool);
    type Details = ();

    fn identity(&self) -> ReportIdentity {
        ReportIdentity {
            name: "terminal-browser".to_owned(),
            directory: ARTIFACTS,
            file_prefix: "",
            schema_version: SCHEMA_VERSION,
            workload: format!(
                "terminal-browser-v5:{}:414x896:4,10-terminals:5000-lines:idle,2-streams-40-lines-50ms:3s-idle:200-tab-clicks:gc-outside-cpu",
                self.browser_version
            ),
        }
    }

    fn workloads(&self) -> &[(usize, bool)] {
        &WORKLOADS
    }

    fn workload_label(&self, &(terminals, streaming): &(usize, bool)) -> String {
        workload_label(terminals, streaming)
    }

    async fn measure(
        &self,
        step: &mut Step<'_>,
        _launch: usize,
        &(terminals, streaming): &(usize, bool),
    ) -> Result<Vec<Sample>> {
        Ok(vec![measure(step, terminals, streaming).await?])
    }

    fn step_summary(&self, samples: &[Sample]) -> String {
        samples
            .iter()
            .map(|sample| {
                format!(
                    "{:.1} MiB renderer PSS; {:.1} ms CPU/switch; {:.1} ms CPU/s while stationary",
                    sample.renderer_pss_mebibytes(),
                    sample.switch_cpu_ms(),
                    sample.stationary_cpu_ms_per_second()
                )
            })
            .collect::<Vec<_>>()
            .join("; ")
    }

    fn details(&self) {}

    fn compare(&self, comparison: &mut Comparison<'_, ReportEnvelope<Sample>>) {
        for (terminals, streaming) in WORKLOADS {
            comparison.metrics(&workload_label(terminals, streaming), &METRICS, |report| {
                report
                    .samples
                    .iter()
                    .filter(|sample| sample.terminals == terminals && sample.streaming == streaming)
                    .collect()
            });
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let options = ReportOptions::parse_for("just bench-terminal-browser");
    let browser_version = browser::chromium_version().await?;
    custom_report::run(&options, &[TerminalBrowserReport { browser_version }]).await
}

fn workload_label(terminals: usize, streaming: bool) -> String {
    format!(
        "{terminals} terminals, {}",
        if streaming { "streaming" } else { "idle" }
    )
}

async fn measure(step: &mut Step<'_>, terminals: usize, streaming: bool) -> Result<Sample> {
    step.phase("starting server");
    let workspace = tempfile::tempdir()?;
    let server = app::start(server_options(workspace.path(), terminals, streaming)?).await?;
    let session = browser::open().await?;
    let page = &session.page;
    install_memory_probe(page).await?;
    server.authorize(page).await?;
    page.goto(&server.url("/terminal?term=browser-00"), None)
        .await?;
    expect(page.locator(handles::TERMINAL_TAB_ITEM))
        .to_have_count(terminals)
        .await?;
    step.phase("opening terminals");
    for index in 0..terminals {
        step.count(index, terminals);
        page.locator(handles::terminal_tab(&format!("browser-{index:02}")))
            .click(None)
            .await?;
        terminal::expect_output_contains(page, "fixture ready").await?;
    }
    let browser_cdp = session.browser_cdp_session().await?;
    let page_cdp = session.context.new_cdp_session(page).await?;
    page_cdp.send("Performance.enable", None).await?;
    step.phase("idling 3s");
    let before = snapshot(&browser_cdp, &page_cdp).await?;
    let idle_cpu_seconds_start = renderer_cpu_seconds(&browser_cdp).await?;
    let idle_started = Instant::now();
    tokio::time::sleep(Duration::from_secs(3)).await;
    let stationary_cpu_seconds = renderer_cpu_seconds(&browser_cdp).await? - idle_cpu_seconds_start;
    let stationary_elapsed_seconds = idle_started.elapsed().as_secs_f64();
    let after_idle = snapshot(&browser_cdp, &page_cdp).await?;
    step.phase("switching tabs");
    let switch_cpu_seconds_start = renderer_cpu_seconds(&browser_cdp).await?;
    for index in 0..SWITCHES {
        step.count(index, SWITCHES);
        page.locator(handles::terminal_tab(&format!(
            "browser-{:02}",
            usize::from(index) % terminals
        )))
        .click(None)
        .await?;
    }
    let switch_cpu_seconds = renderer_cpu_seconds(&browser_cdp).await? - switch_cpu_seconds_start;
    terminal::expect_output_contains(page, "fixture ready").await?;
    let after = snapshot(&browser_cdp, &page_cdp).await?;
    session.close().await?;
    Ok(Sample {
        terminals,
        streaming,
        stationary_cpu_seconds,
        stationary_elapsed_seconds,
        switch_cpu_seconds,
        before,
        after_idle,
        after,
    })
}

fn server_options(workspace: &Path, terminals: usize, streaming: bool) -> Result<ServerOptions> {
    let projects = (0..terminals)
        .map(|index| {
            let name = format!("browser-{index:02}");
            let path = workspace.join(&name);
            fs::create_dir(&path)?;
            Ok(TrackedProjectSeed::new(path, IDS[index], &name, &name))
        })
        .collect::<Result<Vec<_>>>()?;
    let options = ServerOptions::tracked_profile(
        "Browser",
        projects,
        ProfileFileFilterSeed::ProfileProjects,
    )?;
    let fixture = options
        .multiplexer
        .as_ref()
        .context("missing terminal fixture")?;
    let root = fixture.directory.path();
    fs::write(
        root.join("output.py"),
        r"import os, select, sys, time
os.write(1, b'fixture terminal output 0123456789 abcdefghijklmnop\r\n' * 5000 + b'fixture ready\r\n')
busy = len(sys.argv) > 1
deadline = time.monotonic() + 120
while time.monotonic() < deadline:
    ready, _, _ = select.select([0], [], [], 0.05 if busy else 1)
    if ready:
        data = os.read(0, 65536)
        if not data: break
        os.write(1, data)
    if busy: os.write(1, b'fixture ready 0123456789 abcdefghijklmnop\r\n' * 40)
",
    )?;
    let executable = root.join("tmux");
    let script = fs::read_to_string(&executable)?;
    let producer = if streaming {
        "  case \"$target\" in browser-00|browser-01) exec python3 -u \"$root/output.py\" busy ;; esac\n  exec python3 -u \"$root/output.py\""
    } else {
        "  exec python3 -u \"$root/output.py\""
    };
    fs::write(executable, script.replace("  exec cat", producer))?;
    Ok(options)
}
