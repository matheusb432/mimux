//! One ordered orchestration step plus the shared process runner the
//! ship/up verbs execute their plans with.

use std::path::Path;

use anyhow::{Result, bail};

pub(crate) struct Step {
    pub(crate) label: String,
    pub(crate) program: String,
    pub(crate) args: Vec<String>,
    /// Env vars scoped ONLY to this one step; never exported globally.
    pub(crate) env_overrides: Vec<(&'static str, String)>,
}

/// Run one step as a child process rooted at `root`; fail loud with the label.
pub(crate) fn run(step: &Step, root: &Path) -> Result<()> {
    let mut cmd = std::process::Command::new(&step.program);
    cmd.args(&step.args).current_dir(root);
    for (k, v) in &step.env_overrides {
        cmd.env(k, v);
    }
    let status = cmd.status()?;
    if !status.success() {
        bail!(
            "{} failed (exit {})",
            step.label,
            status.code().unwrap_or(-1)
        );
    }
    Ok(())
}
