//! Browser-only terminal retention and tab-switch CPU measurements.

use std::{fs, path::Path, time::Duration};

use anyhow::{Context as _, Result, ensure};
use mimux_benchmarks::custom_report::{self, ReportCompatibility, SourceIdentity};
use mimux_e2e::{
    app::{self, ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    browser, handles, terminal,
};
use playwright_rs::{expect, protocol::CDPSession};
use serde::{Deserialize, Serialize};

const ARTIFACTS: &str = ".artifacts/benchmarks/terminal-browser";
const SWITCHES: u16 = 200;
const IDS: [&str; 10] = ["AA", "AB", "AC", "AD", "AE", "AF", "AG", "AH", "AI", "AJ"];

#[derive(Deserialize, Serialize)]
struct Snapshot {
    timestamp_seconds: f64,
    renderer_pss_bytes: u64,
    renderer_private_bytes: u64,
    renderer_cpu_seconds: f64,
    script_seconds: f64,
    layout_seconds: f64,
    style_seconds: f64,
    js_heap_bytes: u64,
    backing_storage_bytes: u64,
    dom_nodes: u64,
    event_listeners: u64,
}

#[derive(Deserialize, Serialize)]
struct Sample {
    terminals: usize,
    streaming: bool,
    before: Snapshot,
    after_idle: Snapshot,
    after: Snapshot,
}

impl Sample {
    fn switch_cpu_ms(&self) -> f64 {
        (self.after.renderer_cpu_seconds - self.after_idle.renderer_cpu_seconds) * 1000.0
            / f64::from(SWITCHES)
    }

    fn stationary_cpu_ms_per_second(&self) -> f64 {
        (self.after_idle.renderer_cpu_seconds - self.before.renderer_cpu_seconds) * 1000.0
            / (self.after_idle.timestamp_seconds - self.before.timestamp_seconds)
    }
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
    let update = custom_report::parse_update_flag("just bench-terminal-browser [--update]")?;
    ensure!(
        browser::Engine::from_env()? == browser::Engine::Chromium,
        "requires Chromium"
    );
    let root = custom_report::workspace_root()?;
    let directory = root.join(ARTIFACTS);
    let probe = browser::open().await?;
    let version = probe
        .browser_cdp_session()
        .await?
        .send("Browser.getVersion", None)
        .await?;
    probe.close().await?;
    let compatibility = ReportCompatibility::release(format!(
        "terminal-browser-v3:{version}:414x896:4,10-terminals:5000-lines:idle,2-streams-40-lines-50ms:3s-idle:200-tab-clicks:gc"
    ))?;
    let baseline_path = directory.join("baseline.json");
    let baseline: Option<Report> = if update && !baseline_path.exists() {
        None
    } else {
        let report: Report = custom_report::read_json(
            &baseline_path,
            "browser baseline (initialize with --update)",
        )?;
        ensure!(
            report.schema_version == 3 && report.compatibility == compatibility,
            "browser baseline is incompatible"
        );
        Some(report)
    };
    fs::create_dir_all(&directory)?;
    let mut samples = Vec::new();
    for launch in 1..=3 {
        for (terminals, streaming) in [(4, false), (10, false), (4, true), (10, true)] {
            let sample =
                tokio::time::timeout(Duration::from_secs(180), measure(terminals, streaming))
                    .await??;
            println!(
                "launch {launch}, {terminals} terminals, streaming={streaming}: {} KiB renderer PSS; {:.1} ms CPU/switch; {:.1} ms CPU/s while stationary",
                sample.after.renderer_pss_bytes / 1024,
                sample.switch_cpu_ms(),
                sample.stationary_cpu_ms_per_second()
            );
            samples.push(sample);
        }
    }
    let report = Report {
        schema_version: 3,
        compatibility,
        source: custom_report::source_identity(&root)?,
        generated_unix_seconds: custom_report::generated_unix_seconds()?,
        samples,
    };
    custom_report::write_json_atomic(&directory.join("current.json"), &report, "browser report")?;
    if let Some(baseline) = baseline.as_ref() {
        summarize(&report, baseline);
    }
    if update {
        custom_report::write_json_atomic(&baseline_path, &report, "browser baseline")?;
    }
    Ok(())
}

fn summarize(report: &Report, baseline: &Report) {
    for (terminals, streaming) in [(4, false), (10, false), (4, true), (10, true)] {
        let matching =
            |sample: &&Sample| sample.terminals == terminals && sample.streaming == streaming;
        let switch_cpu = |report: &Report| {
            report
                .samples
                .iter()
                .filter(matching)
                .map(Sample::switch_cpu_ms)
                .collect::<Vec<_>>()
        };
        let stationary_cpu = |report: &Report| {
            report
                .samples
                .iter()
                .filter(matching)
                .map(Sample::stationary_cpu_ms_per_second)
                .collect::<Vec<_>>()
        };
        let memory = |report: &Report| {
            report
                .samples
                .iter()
                .filter(matching)
                .map(|sample| sample.after.renderer_pss_bytes / 1024)
                .collect::<Vec<_>>()
        };
        println!("{terminals} terminals, streaming={streaming}, by launch:");
        println!(
            "  switch CPU ms: {:.1?} -> {:.1?}",
            switch_cpu(baseline),
            switch_cpu(report)
        );
        println!(
            "  stationary CPU ms/s: {:.1?} -> {:.1?}",
            stationary_cpu(baseline),
            stationary_cpu(report)
        );
        println!(
            "  renderer PSS KiB: {:?} -> {:?}",
            memory(baseline),
            memory(report)
        );
    }
}

async fn measure(terminals: usize, streaming: bool) -> Result<Sample> {
    let workspace = tempfile::tempdir()?;
    let server = app::start(server_options(workspace.path(), terminals, streaming)?).await?;
    let session = browser::open().await?;
    let page = &session.page;
    server.authorize(page).await?;
    page.goto(&server.url("/terminal?term=browser-00"), None)
        .await?;
    expect(page.locator(handles::TERMINAL_TAB_ITEM))
        .to_have_count(terminals)
        .await?;
    for index in 0..terminals {
        page.locator(handles::terminal_tab(&format!("browser-{index:02}")))
            .click(None)
            .await?;
        terminal::expect_output_contains(page, "fixture ready").await?;
    }
    let browser_cdp = session.browser_cdp_session().await?;
    let page_cdp = session.context.new_cdp_session(page).await?;
    page_cdp.send("Performance.enable", None).await?;
    let before = snapshot(&browser_cdp, &page_cdp).await?;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let after_idle = snapshot(&browser_cdp, &page_cdp).await?;
    for index in 0..SWITCHES {
        page.locator(handles::terminal_tab(&format!(
            "browser-{:02}",
            usize::from(index) % terminals
        )))
        .click(None)
        .await?;
    }
    terminal::expect_output_contains(page, "fixture ready").await?;
    let after = snapshot(&browser_cdp, &page_cdp).await?;
    session.close().await?;
    Ok(Sample {
        terminals,
        streaming,
        before,
        after_idle,
        after,
    })
}

async fn snapshot(browser: &CDPSession, page: &CDPSession) -> Result<Snapshot> {
    page.send("HeapProfiler.collectGarbage", None).await?;
    let heap = page.send("Runtime.getHeapUsage", None).await?;
    let dom = page.send("Memory.getDOMCounters", None).await?;
    let performance = page.send("Performance.getMetrics", None).await?;
    let metrics = performance["result"]["metrics"]
        .as_array()
        .context("missing performance metrics")?;
    let metric = |name: &str| -> Result<f64> {
        metrics
            .iter()
            .find(|metric| metric["name"] == name)
            .and_then(|metric| metric["value"].as_f64())
            .with_context(|| format!("missing {name} metric"))
    };
    let processes = browser.send("SystemInfo.getProcessInfo", None).await?;
    let mut pss = 0;
    let mut private = 0;
    let mut cpu = 0.0;
    for process in processes["result"]["processInfo"]
        .as_array()
        .context("missing process info")?
    {
        if process["type"] != "renderer" {
            continue;
        }
        let pid = process["id"].as_u64().context("missing renderer PID")?;
        let smaps = fs::read_to_string(format!("/proc/{pid}/smaps_rollup"))?;
        for line in smaps.lines() {
            let mut fields = line.split_whitespace();
            let key = fields.next().unwrap_or_default();
            if !matches!(key, "Pss:" | "Private_Clean:" | "Private_Dirty:") {
                continue;
            }
            let bytes = fields
                .next()
                .context("missing memory count")?
                .parse::<u64>()?
                * 1024;
            if key == "Pss:" {
                pss += bytes;
            } else {
                private += bytes;
            }
        }
        cpu += process["cpuTime"]
            .as_f64()
            .context("missing renderer CPU")?;
    }
    Ok(Snapshot {
        timestamp_seconds: metric("Timestamp")?,
        renderer_pss_bytes: pss,
        renderer_private_bytes: private,
        renderer_cpu_seconds: cpu,
        script_seconds: metric("ScriptDuration")?,
        layout_seconds: metric("LayoutDuration")?,
        style_seconds: metric("RecalcStyleDuration")?,
        js_heap_bytes: heap["result"]["usedSize"]
            .as_u64()
            .context("missing JS heap usage")?,
        backing_storage_bytes: heap["result"]["backingStorageSize"]
            .as_u64()
            .context("missing backing storage")?,
        dom_nodes: dom["result"]["nodes"]
            .as_u64()
            .context("missing DOM node count")?,
        event_listeners: dom["result"]["jsEventListeners"]
            .as_u64()
            .context("missing listener count")?,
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
