use anyhow::{Context as _, Result, bail, ensure};
use mimux_benchmarks::{Benchmark, BenchmarkCase};
use mimux_e2e::{app, browser};
use playwright_rs::protocol::Page;
use serde::{Deserialize, Serialize};

const RUN_COUNT: usize = 3;
const XTERM_WRITE_SCRIPT: &str = r#"
async ({ payload_bytes, repetitions }) => {
    const host = document.createElement("div");
    host.style.cssText = "position: fixed; left: -10000px; top: 0; width: 960px; height: 480px;";
    document.body.append(host);

    const terminal = new window.Terminal({ cols: 120, rows: 40, scrollback: 5000 });
    let renderer = "dom";
    try {
        terminal.open(host);
        const WebglAddon = window.WebglAddon?.WebglAddon;
        if (typeof WebglAddon === "function") {
            terminal.loadAddon(new WebglAddon());
            renderer = "webgl";
        }

        const line = "\x1b[38;5;45mterminal output benchmark 0123456789\x1b[0m\r\n";
        const text = line.repeat(Math.ceil(payload_bytes / line.length)).slice(0, payload_bytes);
        const payload = new TextEncoder().encode(text);
        if (payload.byteLength !== payload_bytes) {
            throw new Error(`payload size drifted: ${payload.byteLength} != ${payload_bytes}`);
        }

        const writeBatch = () => new Promise(resolve => {
            for (let index = 0; index < repetitions - 1; index += 1) {
                terminal.write(payload);
            }
            terminal.write(payload, () => resolve(performance.now()));
        });
        const nextFrame = () => new Promise(resolve => {
            requestAnimationFrame(() => resolve(performance.now()));
        });

        await writeBatch();
        await nextFrame();
        const startedAt = performance.now();
        const writeCompletedAt = await writeBatch();
        const framePresentedAt = await nextFrame();
        const probe = terminal.buffer.active.getLine(0)?.translateToString(true).slice(0, 12) ?? "";
        const canvasCount = host.querySelectorAll(".xterm-screen canvas").length;
        const webglCanvas = [...host.querySelectorAll(".xterm-screen canvas")].some(
            canvas => canvas instanceof HTMLCanvasElement && canvas.getContext("webgl2") !== null,
        );
        if (renderer === "webgl" && !webglCanvas) {
            throw new Error("the WebGL addon loaded without an active WebGL2 canvas");
        }
        if (renderer === "dom" && host.querySelector(".xterm-rows") === null) {
            throw new Error("the DOM renderer did not expose its row container");
        }

        return {
            renderer,
            webgl_canvas: webglCanvas,
            canvas_count: canvasCount,
            write_latency_ms: writeCompletedAt - startedAt,
            frame_delay_ms: framePresentedAt - writeCompletedAt,
            elapsed_ms: framePresentedAt - startedAt,
            output_bytes: payload.byteLength * repetitions,
            probe,
        };
    } finally {
        terminal.dispose();
        host.remove();
    }
}
"#;

const BROWSER_METADATA_SCRIPT: &str = r"() => ({
    user_agent: navigator.userAgent,
    platform: navigator.platform,
    hardware_concurrency: navigator.hardwareConcurrency,
    device_pixel_ratio: window.devicePixelRatio,
})";

#[derive(Serialize)]
struct Workload {
    payload_bytes: usize,
    repetitions: usize,
}

#[derive(Deserialize)]
struct Measurement {
    renderer: String,
    webgl_canvas: bool,
    canvas_count: usize,
    write_latency_ms: f64,
    frame_delay_ms: f64,
    elapsed_ms: f64,
    output_bytes: u32,
    probe: String,
}

impl Measurement {
    fn throughput_mebibytes_per_second(&self) -> f64 {
        f64::from(self.output_bytes) / (1024.0 * 1024.0) / (self.elapsed_ms / 1000.0)
    }
}

#[derive(Deserialize)]
struct BrowserMetadata {
    user_agent: String,
    platform: String,
    hardware_concurrency: usize,
    device_pixel_ratio: f64,
}

fn main() -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("building the xterm benchmark runtime")?;
    runtime.block_on(run())
}

async fn run() -> Result<()> {
    if let Some(reason) = app::built_app_missing_reason() {
        bail!("browser benchmark requires the release application: {reason}");
    }

    let session = browser::open().await?;
    let outcome = run_in_session(&session.page).await;
    let close = session.context.close().await;
    outcome?;
    close.context("closing the xterm benchmark browser context")?;
    Ok(())
}

async fn run_in_session(page: &Page) -> Result<()> {
    let server = app::start(app::ServerOptions::default()).await?;
    page.goto(&server.url("/"), None).await?;
    let terminal_type: String = page
        .evaluate("() => typeof window.Terminal", None::<&()>)
        .await?;
    ensure!(
        terminal_type == "function",
        "production xterm bundle did not expose window.Terminal"
    );

    let metadata: BrowserMetadata = page.evaluate(BROWSER_METADATA_SCRIPT, None::<&()>).await?;
    println!(
        "benchmark_environment={} engine={} user_agent={:?} platform={:?} hardware_concurrency={} device_pixel_ratio={:.3}",
        Benchmark::Xterm,
        browser::Engine::from_env().name(),
        metadata.user_agent,
        metadata.platform,
        metadata.hardware_concurrency,
        metadata.device_pixel_ratio,
    );

    for case in selected_cases()? {
        let (payload_bytes, repetitions) = workload(case)?;
        let mut measurements = Vec::with_capacity(RUN_COUNT);
        for run_number in 1..=RUN_COUNT {
            let measurement = measure(page, payload_bytes, repetitions).await?;
            validate_measurement(case, &measurement, payload_bytes, repetitions)?;
            println!(
                "benchmark={} case={} engine={} renderer={} run={} payload_bytes={} repetitions={} output_bytes={} write_latency_ms={:.3} frame_delay_ms={:.3} elapsed_ms={:.3} throughput_mib_s={:.3} canvas_count={} webgl_canvas={} probe={:?}",
                Benchmark::Xterm,
                case,
                browser::Engine::from_env().name(),
                measurement.renderer,
                run_number,
                payload_bytes,
                repetitions,
                measurement.output_bytes,
                measurement.write_latency_ms,
                measurement.frame_delay_ms,
                measurement.elapsed_ms,
                measurement.throughput_mebibytes_per_second(),
                measurement.canvas_count,
                measurement.webgl_canvas,
                measurement.probe,
            );
            measurements.push(measurement);
        }
        print_summary(case, &measurements)?;
    }
    Ok(())
}

fn selected_cases() -> Result<Vec<BenchmarkCase>> {
    let all = BenchmarkCase::all()
        .iter()
        .copied()
        .filter(|case| case.benchmark() == Benchmark::Xterm)
        .collect::<Vec<_>>();
    match std::env::var("MIMUX_BENCH_CASE") {
        Ok(value) => all
            .into_iter()
            .find(|case| case.to_string() == value)
            .map(|case| vec![case])
            .ok_or_else(|| anyhow::anyhow!("unknown xterm benchmark case {value}")),
        Err(_) => Ok(all),
    }
}

fn workload(case: BenchmarkCase) -> Result<(usize, usize)> {
    match case {
        BenchmarkCase::XtermWrite4k => Ok((4 * 1024, 16)),
        BenchmarkCase::XtermWrite64k => Ok((64 * 1024, 16)),
        _ => bail!("{case} is not an xterm benchmark case"),
    }
}

async fn measure(page: &Page, payload_bytes: usize, repetitions: usize) -> Result<Measurement> {
    Ok(page
        .evaluate(
            XTERM_WRITE_SCRIPT,
            Some(&Workload {
                payload_bytes,
                repetitions,
            }),
        )
        .await?)
}

fn validate_measurement(
    case: BenchmarkCase,
    measurement: &Measurement,
    payload_bytes: usize,
    repetitions: usize,
) -> Result<()> {
    ensure!(
        measurement.output_bytes == u32::try_from(payload_bytes * repetitions)?,
        "{case} returned {} bytes, expected {}",
        measurement.output_bytes,
        payload_bytes * repetitions
    );
    ensure!(
        !measurement.probe.is_empty(),
        "{case} rendered an empty first buffer line"
    );
    ensure!(
        measurement.write_latency_ms >= 0.0
            && measurement.frame_delay_ms >= 0.0
            && measurement.elapsed_ms > 0.0,
        "{case} returned invalid timing values"
    );
    Ok(())
}

fn print_summary(case: BenchmarkCase, measurements: &[Measurement]) -> Result<()> {
    ensure!(
        measurements.len() == RUN_COUNT,
        "{case} returned {} runs, expected {RUN_COUNT}",
        measurements.len()
    );
    let renderer = measurements
        .first()
        .context("xterm benchmark returned no measurements")?
        .renderer
        .as_str();
    ensure!(
        measurements
            .iter()
            .all(|measurement| measurement.renderer == renderer),
        "{case} changed renderer during its runs"
    );

    let elapsed = metric_summary(measurements.iter().map(|value| value.elapsed_ms));
    let write_latency = metric_summary(measurements.iter().map(|value| value.write_latency_ms));
    let frame_delay = metric_summary(measurements.iter().map(|value| value.frame_delay_ms));
    let throughput = metric_summary(
        measurements
            .iter()
            .map(Measurement::throughput_mebibytes_per_second),
    );
    println!(
        "benchmark_summary={} case={} engine={} renderer={} runs={} elapsed_ms_mean={:.3} elapsed_ms_median={:.3} elapsed_ms_min={:.3} elapsed_ms_max={:.3} elapsed_cv_percent={:.3} write_latency_ms_mean={:.3} frame_delay_ms_mean={:.3} throughput_mib_s_mean={:.3} throughput_mib_s_median={:.3}",
        Benchmark::Xterm,
        case,
        browser::Engine::from_env().name(),
        renderer,
        RUN_COUNT,
        elapsed.mean,
        elapsed.median,
        elapsed.min,
        elapsed.max,
        elapsed.coefficient_of_variation_percent,
        write_latency.mean,
        frame_delay.mean,
        throughput.mean,
        throughput.median,
    );
    Ok(())
}

struct MetricSummary {
    mean: f64,
    median: f64,
    min: f64,
    max: f64,
    coefficient_of_variation_percent: f64,
}

fn metric_summary(values: impl Iterator<Item = f64>) -> MetricSummary {
    let mut values = values.collect::<Vec<_>>();
    values.sort_by(f64::total_cmp);
    let count = values.iter().fold(0.0, |count, _| count + 1.0);
    let mean = values.iter().sum::<f64>() / count;
    let variance = values
        .iter()
        .map(|value| (value - mean).powi(2))
        .sum::<f64>()
        / count;
    MetricSummary {
        mean,
        median: values[values.len() / 2],
        min: values[0],
        max: values[values.len() - 1],
        coefficient_of_variation_percent: variance.sqrt() / mean * 100.0,
    }
}
