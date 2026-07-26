//! `xtask fmt` / `xtask fmt-check` -- every formatter this repo runs: rustfmt
//! on the workspace and the client manifest (pinned nightly for the unstable
//! `rustfmt.toml` keys), leptosfmt on the Leptos `view!` macros, and rumdl on
//! Markdown when `.rumdl.toml` is present.

use std::{ffi::OsString, path::Path};

use anyhow::{Context, Result, bail};

use crate::{process, task, task::Step};

/// The committed pinned-nightly marker `cargo +<pin> fmt` runs under.
const NIGHTLY_FILE: &str = ".rustfmt-nightly";

const RUMDL_FILE: &str = ".rumdl.toml";

#[derive(Clone, Copy)]
enum FormatMode {
    Write,
    Check,
}

impl FormatMode {
    fn check_argument(self) -> Option<&'static str> {
        match self {
            Self::Write => None,
            Self::Check => Some("--check"),
        }
    }
}

pub fn run(root: &Path) -> Result<()> {
    task::run_all(&write_steps(root)?, root)?;
    process::result("fmt", "DONE");
    Ok(())
}

pub fn check(root: &Path) -> Result<()> {
    task::check_all(&check_steps(root)?, root, "run `just fmt`")?;
    process::result("fmt-check", "PASS");
    Ok(())
}

pub(super) fn write_steps(root: &Path) -> Result<Vec<Step>> {
    let markdown_files = markdown_files(root)?;
    Ok(steps(
        &nightly_pin(root)?,
        markdown_files.as_deref(),
        FormatMode::Write,
    ))
}

pub(super) fn check_steps(root: &Path) -> Result<Vec<Step>> {
    let markdown_files = markdown_files(root)?;
    Ok(steps(
        &nightly_pin(root)?,
        markdown_files.as_deref(),
        FormatMode::Check,
    ))
}

/// Build the ordered formatter steps (pure: no I/O). Write mode runs rustfmt
/// twice: `wrap_comments` needs a second pass to converge.
fn steps(toolchain: &str, markdown_files: Option<&[String]>, mode: FormatMode) -> Vec<Step> {
    let rustfmt_passes = match mode {
        FormatMode::Write => 2,
        FormatMode::Check => 1,
    };
    let mut steps = Vec::new();
    for _ in 0..rustfmt_passes {
        steps.push(rustfmt_step("rustfmt", toolchain, ["fmt", "--all"], mode));
        steps.push(rustfmt_step(
            "rustfmt:client",
            toolchain,
            [
                "fmt",
                "--manifest-path",
                "crates/frontend/client/Cargo.toml",
            ],
            mode,
        ));
    }
    let mut leptosfmt_args = Vec::new();
    leptosfmt_args.push("--quiet");
    leptosfmt_args.extend(mode.check_argument());
    leptosfmt_args.push("crates/frontend/client/src");
    steps.push(Step::new("leptosfmt", "leptosfmt", leptosfmt_args));
    if let Some(markdown_files) = markdown_files.filter(|files| !files.is_empty()) {
        let mut rumdl_args = vec!["fmt"];
        rumdl_args.extend(mode.check_argument());
        rumdl_args.extend(markdown_files.iter().map(String::as_str));
        steps.push(Step::new("rumdl", "rumdl", rumdl_args));
    }
    steps
}

fn rustfmt_step(
    label: &str,
    toolchain: &str,
    args: impl IntoIterator<Item = &'static str>,
    mode: FormatMode,
) -> Step {
    let mut all_args = vec![format!("+{toolchain}")];
    all_args.extend(args.into_iter().map(str::to_string));
    all_args.extend(mode.check_argument().map(str::to_string));
    Step::new(label, "cargo", all_args)
}

fn markdown_files(root: &Path) -> Result<Option<Vec<String>>> {
    if !root.join(RUMDL_FILE).is_file() {
        return Ok(None);
    }
    Ok(Some(git_files(root)?))
}

fn git_files(root: &Path) -> Result<Vec<String>> {
    let arguments = [
        OsString::from("-C"),
        root.as_os_str().to_os_string(),
        OsString::from("ls-files"),
        OsString::from("--cached"),
        OsString::from("--others"),
        OsString::from("--exclude-standard"),
        OsString::from("-z"),
        OsString::from("--"),
        OsString::from("*.md"),
    ];
    let output = process::output_path("git ls-files", Path::new("git"), &arguments)?;
    if !output.status.success() {
        bail!(
            "git ls-files failed (exit {})",
            output.status.code().unwrap_or(-1)
        );
    }
    let stdout =
        String::from_utf8(output.stdout).context("git ls-files returned non-UTF-8 paths")?;
    Ok(stdout
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_string)
        .collect())
}

fn nightly_pin(root: &Path) -> Result<String> {
    let contents = std::fs::read_to_string(root.join(NIGHTLY_FILE))
        .with_context(|| format!("reading {NIGHTLY_FILE}"))?;
    parse_nightly_pin(&contents)
}

fn parse_nightly_pin(contents: &str) -> Result<String> {
    let toolchain = contents.trim();
    if toolchain.is_empty() {
        bail!("{NIGHTLY_FILE} is empty; write a toolchain name (e.g. nightly-2026-06-23)");
    }
    Ok(toolchain.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args_of(step: &Step) -> Vec<&str> {
        step.args.iter().map(String::as_str).collect()
    }

    #[test]
    fn check_steps_run_every_formatter_once_with_check_flags() {
        let markdown_files = vec!["docs/notes.md".to_string()];
        let steps = steps("nightly-x", Some(&markdown_files), FormatMode::Check);
        let labels: Vec<&str> = steps.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(labels, ["rustfmt", "rustfmt:client", "leptosfmt", "rumdl"]);
        assert_eq!(
            args_of(&steps[0]),
            ["+nightly-x", "fmt", "--all", "--check"]
        );
        assert_eq!(
            args_of(&steps[1]),
            [
                "+nightly-x",
                "fmt",
                "--manifest-path",
                "crates/frontend/client/Cargo.toml",
                "--check"
            ]
        );
        assert_eq!(
            args_of(&steps[2]),
            ["--quiet", "--check", "crates/frontend/client/src"]
        );
        assert_eq!(args_of(&steps[3]), ["fmt", "--check", "docs/notes.md"]);
    }

    #[test]
    fn write_steps_double_pass_rustfmt_without_check_flags() {
        let markdown_files = vec!["docs/notes.md".to_string()];
        let steps = steps("nightly-x", Some(&markdown_files), FormatMode::Write);
        let labels: Vec<&str> = steps.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "rustfmt",
                "rustfmt:client",
                "rustfmt",
                "rustfmt:client",
                "leptosfmt",
                "rumdl"
            ]
        );
        assert!(steps.iter().all(|s| !s.args.iter().any(|a| a == "--check")));
        assert_eq!(
            args_of(&steps[4]),
            ["--quiet", "crates/frontend/client/src"]
        );
    }

    #[test]
    fn rumdl_step_omitted_without_config() {
        let steps = steps("nightly-x", None, FormatMode::Check);
        assert!(steps.iter().all(|s| s.label != "rumdl"));
    }

    #[test]
    fn nightly_pin_trims_the_toolchain_name() {
        assert_eq!(
            parse_nightly_pin("  nightly-2026-06-23\n").unwrap(),
            "nightly-2026-06-23"
        );
        assert!(parse_nightly_pin("   \n").is_err());
    }
}
