use std::{
    ffi::OsString,
    path::Path,
    process::{Command, Output},
};

use anyhow::{Context as _, Result, bail};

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

pub fn output_path(label: &str, program: &Path, args: &[OsString]) -> Result<Output> {
    output_command(label, Command::new(program).args(args))
}

fn output_command(label: &str, command: &mut Command) -> Result<Output> {
    command
        .output()
        .with_context(|| format!("{label} could not start"))
}
