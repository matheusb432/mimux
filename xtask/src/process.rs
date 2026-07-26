//! Shared process + output-contract helpers — never spawn children ad hoc per verb.
//!
//! Verbs that expose a machine-parsed result emit it via `result` (the byte-stable
//! `RESULT scope=… status=…` line); most verbs emit human-readable output instead, faithful
//! to the shell scripts they replace. If this repo grows a captured-output `gate` binary
//! (runs a command, tees combined output to `.artifacts/logs/<scope>.log`, tails failures,
//! emits RESULT), add a `gate(scope, …)` helper here that shells it rather than reimplementing
//! capture.

use std::{
    ffi::OsString,
    path::Path,
    process::{Command, Output},
};

use anyhow::{Context as _, Result, bail};

/// Run `program args…`, returning an error tagged with `label` if it exits non-zero.
pub fn run(label: &str, program: &str, args: &[&str]) -> Result<()> {
    run_command(label, Command::new(program).args(args))
}

/// Run a program path with native arguments, preserving platform path encoding.
pub fn run_path(label: &str, program: &Path, args: &[OsString]) -> Result<()> {
    run_command(label, Command::new(program).args(args))
}

fn run_command(label: &str, command: &mut Command) -> Result<()> {
    let status = command
        .status()
        .with_context(|| format!("{label} could not start"))?;
    if !status.success() {
        bail!("{label} failed (exit {})", status.code().unwrap_or(-1));
    }
    Ok(())
}

/// Capture a program path with native arguments, preserving platform path encoding.
pub fn output_path(label: &str, program: &Path, args: &[OsString]) -> Result<Output> {
    output_command(label, Command::new(program).args(args))
}

fn output_command(label: &str, command: &mut Command) -> Result<Output> {
    command
        .output()
        .with_context(|| format!("{label} could not start"))
}

/// Emit the parsed contract line on stdout (keep this byte-stable — consumers grep it).
pub fn result(scope: &str, status: &str) {
    println!("RESULT scope={scope} status={status}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_ok_on_true() {
        assert!(run("noop", "true", &[]).is_ok());
    }

    #[test]
    fn run_err_on_false() {
        let err = run("boom", "false", &[]).unwrap_err();
        assert!(err.to_string().contains("boom failed"));
    }
}
