//! One ordered orchestration step plus the shared process runners the verbs
//! execute their plans with.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

pub(crate) struct Step {
    pub(crate) label: String,
    pub(crate) program: PathBuf,
    pub(crate) args: Vec<String>,
    /// Env vars scoped ONLY to this one step; never exported globally.
    pub(crate) env_overrides: Vec<(&'static str, String)>,
}

impl Step {
    pub(crate) fn new(
        label: impl Into<String>,
        program: impl Into<PathBuf>,
        args: impl IntoIterator<Item: Into<String>>,
    ) -> Self {
        Self {
            label: label.into(),
            program: program.into(),
            args: args.into_iter().map(Into::into).collect(),
            env_overrides: vec![],
        }
    }
}

/// Run one step as a child process rooted at `root`; fail loud with the label.
pub(crate) fn run(step: &Step, root: &Path) -> Result<()> {
    if !status(step, root)?.success() {
        bail!("{} failed", step.label);
    }
    Ok(())
}

/// Run every step in order, stopping at the first failure.
pub(crate) fn run_all(steps: &[Step], root: &Path) -> Result<()> {
    for step in steps {
        eprintln!("==> {}", step.label);
        run(step, root)?;
    }
    Ok(())
}

/// Run every step even after failures, then fail once listing every failed
/// label with `remediation` — a check verb reports all drift in one pass.
pub(crate) fn check_all(steps: &[Step], root: &Path, remediation: &str) -> Result<()> {
    let outcomes = steps
        .iter()
        .map(|step| {
            eprintln!("==> {}", step.label);
            status(step, root).map(|status| (step.label.as_str(), status.success()))
        })
        .collect::<Result<Vec<_>>>()?;
    if let Some(message) = failure_message(&outcomes, remediation) {
        bail!(message);
    }
    Ok(())
}

fn status(step: &Step, root: &Path) -> Result<std::process::ExitStatus> {
    let mut cmd = std::process::Command::new(&step.program);
    cmd.args(&step.args).current_dir(root);
    for (k, v) in &step.env_overrides {
        cmd.env(k, v);
    }
    cmd.status()
        .with_context(|| format!("spawning {}", step.label))
}

fn failure_message(outcomes: &[(&str, bool)], remediation: &str) -> Option<String> {
    let failed = outcomes
        .iter()
        .filter_map(|(label, success)| (!*success).then_some(*label))
        .collect::<Vec<_>>();
    if failed.is_empty() {
        None
    } else {
        Some(format!(
            "check failed in: {} -- {remediation}",
            failed.join(", ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_message_lists_failed_steps() {
        let outcomes = [("format", false), ("docs", true), ("lint", false)];
        assert_eq!(
            failure_message(&outcomes, "repair it").as_deref(),
            Some("check failed in: format, lint -- repair it")
        );
        assert_eq!(failure_message(&[("format", true)], "repair it"), None);
    }
}
