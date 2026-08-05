use anyhow::{Result, bail};
use mimux_benchmarks::{Benchmark, BenchmarkCase};
use mimux_e2e::{app, browser::Engine};
use playwright_rs::protocol::Page;
use serde::{Deserialize, Serialize};

use crate::support::Spec;

const RUN_COUNT: usize = 3;
const TEST_NAME: &str = "terminal_xterm_write_benchmark";
const XTERM_WRITE_SCRIPT: &str = r#"
async ({ payload_bytes, repetitions }) => {
    const host = document.createElement("div");
    host.style.cssText = "position: fixed; left: -10000px; top: 0; width: 960px; height: 480px;";
    document.body.append(host);

    const terminal = new window.Terminal({ cols: 120, rows: 40, scrollback: 5000 });
    terminal.open(host);
    const line = "\x1b[38;5;45mterminal output benchmark 0123456789\x1b[0m\r\n";
    const text = line.repeat(Math.ceil(payload_bytes / line.length)).slice(0, payload_bytes);
    const payload = new TextEncoder().encode(text);
    if (payload.byteLength !== payload_bytes) {
        throw new Error(`payload size drifted: ${payload.byteLength} != ${payload_bytes}`);
    }

    const write_batch = () => new Promise(resolve => {
        for (let index = 0; index < repetitions - 1; index += 1) {
            terminal.write(payload);
        }
        terminal.write(payload, resolve);
    });
    const next_frame = () => new Promise(resolve => requestAnimationFrame(() => resolve()));

    await write_batch();
    await next_frame();
    const start = performance.now();
    await write_batch();
    await next_frame();
    const elapsed_ms = performance.now() - start;
    const probe = terminal.buffer.active.getLine(0)?.translateToString(true).slice(0, 12) ?? "";
    const output_bytes = payload.byteLength * repetitions;
    terminal.dispose();
    host.remove();
    return { elapsed_ms, output_bytes, probe };
}
"#;

#[derive(Serialize)]
struct Workload {
    payload_bytes: usize,
    repetitions: usize,
}

#[derive(Deserialize)]
struct Measurement {
    elapsed_ms: f64,
    output_bytes: usize,
    probe: String,
}

#[tokio::test]
async fn terminal_xterm_write_benchmark() -> Result<()> {
    let Some(spec) = Spec::start(TEST_NAME).await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(app::ServerOptions::default()).await?;
        let page = &spec.session.page;
        page.goto(&server.url("/"), None).await?;
        let terminal_type: String = page
            .evaluate("() => typeof window.Terminal", None::<&()>)
            .await?;
        if terminal_type != "function" {
            bail!("production xterm bundle did not expose window.Terminal");
        }

        for case in selected_cases()? {
            let (payload_bytes, repetitions) = workload(case)?;
            for run in 1..=RUN_COUNT {
                let measurement = measure(page, payload_bytes, repetitions).await?;
                if measurement.output_bytes != payload_bytes * repetitions {
                    bail!(
                        "{} returned {} bytes, expected {}",
                        case,
                        measurement.output_bytes,
                        payload_bytes * repetitions
                    );
                }
                if measurement.probe.is_empty() {
                    bail!("{case} rendered an empty first buffer line");
                }
                println!(
                    "benchmark={} case={} engine={} run={} payload_bytes={} repetitions={} output_bytes={} elapsed_ms={:.3} probe={:?}",
                    Benchmark::Xterm,
                    case,
                    Engine::from_env().name(),
                    run,
                    payload_bytes,
                    repetitions,
                    measurement.output_bytes,
                    measurement.elapsed_ms,
                    measurement.probe,
                );
            }
        }
        Ok(())
    }
    .await;

    spec.finish(outcome).await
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
