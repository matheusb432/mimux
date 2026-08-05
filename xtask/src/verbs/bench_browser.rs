use std::path::Path;

use anyhow::{Result, bail};
use clap::Args;
use mimux_benchmarks::{Benchmark, BenchmarkCase};

use crate::{task, task::Step};

const TEST_NAME: &str = "terminal_performance::terminal_xterm_write_benchmark";
const DRIVER_CACHE_DIR: &str = ".cache/playwright-driver";

#[derive(Args, Debug)]
pub(crate) struct BenchBrowserArguments {
    /// Run only one browser-owned benchmark case.
    #[arg(long, value_enum)]
    case: Option<BenchmarkCase>,
    /// Run the bounded xterm fast case.
    #[arg(long, conflicts_with = "case")]
    fast: bool,
}

pub(crate) fn run(arguments: &BenchBrowserArguments, root: &Path) -> Result<()> {
    ensure_release_artifacts(root)?;
    let engine = browser_engine()?;
    let case = selected_case(arguments)?;

    let mut install = Step::new(
        "install browser",
        "cargo",
        [
            "run",
            "--quiet",
            "-p",
            "mimux-e2e",
            "--bin",
            "install-browsers",
            "--",
            engine,
        ],
    );
    install.env_overrides.push((
        "PLAYWRIGHT_DRIVER_CACHE_DIR",
        root.join(DRIVER_CACHE_DIR).display().to_string(),
    ));
    task::run(&install, root)?;

    let mut benchmark = Step::new(
        "browser terminal benchmark",
        "cargo",
        [
            "test",
            "-p",
            "mimux-e2e",
            "--test",
            "browser",
            TEST_NAME,
            "--",
            "--exact",
            "--nocapture",
            "--test-threads",
            "1",
        ],
    );
    benchmark
        .env_overrides
        .push(("MIMUX_BROWSER", engine.to_owned()));
    benchmark.env_overrides.push((
        "PLAYWRIGHT_DRIVER_CACHE_DIR",
        root.join(DRIVER_CACHE_DIR).display().to_string(),
    ));
    if let Some(case) = case {
        benchmark
            .env_overrides
            .push(("MIMUX_BENCH_CASE", case.to_string()));
    }
    task::run(&benchmark, root)
}

fn ensure_release_artifacts(root: &Path) -> Result<()> {
    if !root.join("target/release/mimux-server").is_file()
        || !root
            .join("crates/frontend/mimux-client/dist/index.html")
            .is_file()
    {
        bail!("browser benchmarks require `just build --release`");
    }
    Ok(())
}

fn browser_engine() -> Result<&'static str> {
    match std::env::var("MIMUX_BROWSER").as_deref() {
        Ok("chromium") | Err(_) => Ok("chromium"),
        Ok("webkit") => Ok("webkit"),
        Ok(other) => bail!("MIMUX_BROWSER={other} is not chromium or webkit"),
    }
}

fn selected_case(arguments: &BenchBrowserArguments) -> Result<Option<BenchmarkCase>> {
    if let Some(case) = arguments.case {
        if case.benchmark() != Benchmark::Xterm {
            bail!("benchmark case {case} is not browser-owned");
        }
        return Ok(Some(case));
    }
    if arguments.fast {
        return Ok(Benchmark::Xterm.fast_cases().first().copied());
    }
    Ok(None)
}
