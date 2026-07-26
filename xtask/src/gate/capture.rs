//! Captured step execution: merged stdout and stderr, wall time, optional
//! live echo.

use std::{
    io::{BufRead, BufReader, Read},
    path::Path,
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};

use crate::task::Step;

/// Outcome of one captured step: pass/fail, the merged output, and elapsed
/// wall-clock time.
pub(super) struct Execution {
    pub(super) passed: bool,
    pub(super) output: String,
    pub(super) elapsed: Duration,
}

/// Runs a step rooted at `root` with both streams piped, merging them into one
/// buffer in arrival order. When `verbose`, each line is also echoed live to
/// stderr so stdout stays reserved for the summary and `RESULT` contract.
pub(super) fn run_step(step: &Step, verbose: bool, root: &Path) -> Result<Execution> {
    let start = Instant::now();
    let mut command = Command::new(&step.program);
    command
        .args(&step.args)
        .current_dir(root)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in &step.env_overrides {
        command.env(key, value);
    }
    let mut child = command
        .spawn()
        .with_context(|| format!("spawning {}", step.label))?;

    let stdout = child.stdout.take().expect("stdout is piped");
    let stderr = child.stderr.take().expect("stderr is piped");
    let output = Mutex::new(String::new());
    let read = std::thread::scope(|scope| {
        let stderr_reader = scope.spawn(|| collect(stderr, &output, verbose));
        let stdout_read = collect(stdout, &output, verbose);
        let stderr_read = stderr_reader.join().expect("stderr reader panicked");
        stdout_read.and(stderr_read)
    });
    read.with_context(|| format!("reading {} output", step.label))?;

    let status = child
        .wait()
        .with_context(|| format!("waiting for {}", step.label))?;
    Ok(Execution {
        passed: status.success(),
        output: output.into_inner().expect("output lock poisoned"),
        elapsed: start.elapsed(),
    })
}

fn collect(stream: impl Read, output: &Mutex<String>, verbose: bool) -> std::io::Result<()> {
    for line in BufReader::new(stream).lines() {
        let line = line?;
        if verbose {
            eprintln!("{line}");
        }
        let mut output = output.lock().expect("output lock poisoned");
        output.push_str(&line);
        output.push('\n');
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(label: &str, program: &str, args: &[&str]) -> Step {
        Step {
            label: label.into(),
            program: program.into(),
            args: args.iter().map(ToString::to_string).collect(),
            env_overrides: vec![],
        }
    }

    #[test]
    fn captures_stdout_of_a_passing_command() {
        let execution = run_step(
            &step("version", "cargo", &["--version"]),
            false,
            Path::new("."),
        )
        .unwrap();
        assert!(execution.passed);
        assert!(execution.output.contains("cargo"));
    }

    #[test]
    fn captures_stderr_of_a_failing_command() {
        let execution = run_step(
            &step("bogus", "cargo", &["definitely-not-a-subcommand"]),
            false,
            Path::new("."),
        )
        .unwrap();
        assert!(!execution.passed);
        assert!(execution.output.contains("error"));
    }
}
