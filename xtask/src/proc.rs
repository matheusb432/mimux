//! Shared process + output-contract helpers — never spawn children ad hoc per verb.
//!
//! Verbs that expose a machine-parsed result emit it via `result` (the byte-stable
//! `RESULT scope=… status=…` line); most verbs emit human-readable output instead, faithful
//! to the shell scripts they replace. If this repo grows a captured-output `gate` binary
//! (runs a command, tees combined output to `.artifacts/logs/<scope>.log`, tails failures,
//! emits RESULT), add a `gate(scope, …)` helper here that shells it rather than reimplementing
//! capture.

use std::process::Command;

use anyhow::{Result, bail};

/// Run `program args…`, returning an error tagged with `label` if it exits non-zero.
pub fn run(label: &str, program: &str, args: &[&str]) -> Result<()> {
    let status = Command::new(program).args(args).status()?;
    if !status.success() {
        bail!("{label} failed (exit {})", status.code().unwrap_or(-1));
    }
    Ok(())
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
