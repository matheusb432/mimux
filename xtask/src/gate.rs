//! Captured gate runs: full output to a log file, a summary table on stdout,
//! and the extended `RESULT scope=... status=... <label>=... ... log=...`
//! contract line.

mod capture;
mod counts;
mod progress;
mod render;

use std::{
    fmt::Write as _,
    io::{IsTerminal, Write as _},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
pub(crate) use counts::Kind;

use crate::task::Step;

/// Lines of a failing step's output echoed to stderr in non-verbose mode.
const FAILURE_TAIL_LINES: usize = 80;

/// A step paired with the count parser for its output.
pub(crate) struct Job {
    step: Step,
    kind: Kind,
}

impl Job {
    pub(crate) fn new(step: Step, kind: Kind) -> Self {
        Self { step, kind }
    }
}

/// Runs jobs rooted at `root` with captured output: the full log lands in
/// `<root>/target/xtask/logs/<scope>.log`, stdout gets the summary table and
/// the `RESULT` line, and a failing job's tail is surfaced on stderr.
pub(crate) fn run(scope: &str, jobs: &[Job], verbose: bool, root: &Path) -> Result<()> {
    let log = log_path(scope, root);
    if let Some(parent) = log.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }

    let mut log_content = String::new();
    let mut outcomes = Vec::with_capacity(jobs.len());
    let mut failures = Vec::new();
    let progress = progress::RunProgress::start(scope, jobs.len(), verbose, root);
    for job in jobs {
        let _job_progress = progress.job();
        let execution = capture::run_step(&job.step, verbose, root)?;
        let _ = writeln!(log_content, "=== step: {} ===", job.step.label);
        log_content.push_str(&execution.output);
        if !execution.passed {
            failures.push((job.step.label.clone(), execution.output.clone()));
        }
        outcomes.push(render::Outcome {
            label: job.step.label.clone(),
            passed: execution.passed,
            summary: counts::summarize(job.kind, &execution.output),
            elapsed: execution.elapsed,
        });
    }

    std::fs::write(&log, &log_content).with_context(|| format!("writing {}", log.display()))?;

    let passed = failures.is_empty();
    progress.finish(passed);
    let color = std::io::stdout().is_terminal();
    print!("{}", render::summary_table(scope, &outcomes, color));
    if !verbose {
        surface_failures(&failures);
    }
    println!(
        "{}",
        render::result_line(scope, &outcomes, &log.display().to_string())
    );

    if passed {
        Ok(())
    } else {
        bail!("{scope} failed (full output: {})", log.display());
    }
}

/// Echoes the tail of each failing job to stderr; verbose mode already
/// streamed everything live.
fn surface_failures(failures: &[(String, String)]) {
    let mut stderr = std::io::stderr().lock();
    for (label, output) in failures {
        writeln!(stderr, "--- {label} failed (tail) ---").ok();
        let lines: Vec<&str> = output.lines().collect();
        let start = lines.len().saturating_sub(FAILURE_TAIL_LINES);
        for line in &lines[start..] {
            writeln!(stderr, "{line}").ok();
        }
    }
}

fn log_path(scope: &str, root: &Path) -> PathBuf {
    let target =
        std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| root.join("target"), PathBuf::from);
    target
        .join("xtask")
        .join("logs")
        .join(format!("{scope}.log"))
}
