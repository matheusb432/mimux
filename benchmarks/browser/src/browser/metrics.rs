//! Renderer CPU, memory, and DOM snapshots from Chromium and procfs.

use std::fs;

use anyhow::{Context as _, Result};
use playwright_rs::protocol::{CDPSession, Page};
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize)]
pub struct Snapshot {
    pub timestamp_seconds: f64,
    pub renderer_pss_bytes: u64,
    pub renderer_private_bytes: u64,
    pub renderer_cpu_seconds: f64,
    pub script_seconds: f64,
    pub layout_seconds: f64,
    pub style_seconds: f64,
    pub js_heap_bytes: u64,
    pub backing_storage_bytes: u64,
    /// Allocated linear memory; freeing Rust values does not shrink it.
    pub wasm_linear_bytes: u64,
    pub dom_nodes: u64,
    pub event_listeners: u64,
}

pub async fn install_memory_probe(page: &Page) -> Result<()> {
    // Playwright has no binding for WebAssembly memory. Trunk exposes the existing
    // instance at startup; retain only its memory, without changing the application.
    page.add_init_script(
        "addEventListener('TrunkApplicationStarted', event => { window.__mimuxBenchmarkMemory = event.detail.wasm.memory; }, { once: true });",
    )
    .await?;
    Ok(())
}

pub async fn renderer_cpu_seconds(browser: &CDPSession) -> Result<f64> {
    let response = browser.send("SystemInfo.getProcessInfo", None).await?;
    response["result"]["processInfo"]
        .as_array()
        .context("missing process info")?
        .iter()
        .filter(|process| process["type"] == "renderer")
        .try_fold(0.0, |total, process| {
            process["cpuTime"]
                .as_f64()
                .context("missing renderer CPU")
                .map(|cpu| total + cpu)
        })
}

/// Requires the memory probe before navigation and CDP Performance metrics enabled.
/// Runs garbage collection, so keep this outside measured CPU intervals.
pub async fn snapshot(browser: &CDPSession, page: &CDPSession) -> Result<Snapshot> {
    page.send("HeapProfiler.collectGarbage", None).await?;
    let heap = page.send("Runtime.getHeapUsage", None).await?;
    let wasm = page
        .send(
            "Runtime.evaluate",
            Some(serde_json::json!({
                "expression": "window.__mimuxBenchmarkMemory.buffer.byteLength",
                "returnByValue": true,
            })),
        )
        .await?;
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
        wasm_linear_bytes: wasm["result"]["result"]["value"]
            .as_u64()
            .context("missing WASM linear memory")?,
        dom_nodes: dom["result"]["nodes"]
            .as_u64()
            .context("missing DOM node count")?,
        event_listeners: dom["result"]["jsEventListeners"]
            .as_u64()
            .context("missing listener count")?,
    })
}
