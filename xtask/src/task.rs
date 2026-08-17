use std::{
    path::{Path, PathBuf},
    process::Child,
};

use anyhow::{Context, Result, bail};

pub(crate) struct Step {
    pub(crate) label: String,
    pub(crate) program: PathBuf,
    pub(crate) args: Vec<String>,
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

pub(crate) fn run(step: &Step, root: &Path) -> Result<()> {
    if !status(step, root)?.success() {
        bail!("{} failed", step.label);
    }
    Ok(())
}

fn status(step: &Step, root: &Path) -> Result<std::process::ExitStatus> {
    let mut command = std::process::Command::new(&step.program);
    command.args(&step.args).current_dir(root);
    for (key, value) in &step.env_overrides {
        command.env(key, value);
    }
    command
        .status()
        .with_context(|| format!("spawning {}", step.label))
}

pub(crate) fn spawn(step: &Step, root: &Path) -> Result<Child> {
    let mut command = std::process::Command::new(&step.program);
    command.args(&step.args).current_dir(root);
    for (key, value) in &step.env_overrides {
        command.env(key, value);
    }
    command
        .spawn()
        .with_context(|| format!("spawning {}", step.label))
}
