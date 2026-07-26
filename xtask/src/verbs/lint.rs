//! `xtask lint` and the shared clippy plans.

use std::path::Path;

use anyhow::Result;

use crate::{process, task, task::Step};

pub fn run(root: &Path) -> Result<()> {
    task::check_all(&[check_step()], root, "run `just fix`")?;
    process::result("lint", "PASS");
    Ok(())
}

/// `--workspace` reaches `sapp-e2e`, whose build script otherwise downloads a
/// ~90 MB browser driver. The crate builds fine without it; only launching a
/// browser needs it, which no static check does.
const SKIP_PLAYWRIGHT_DRIVER: (&str, &str) = ("PLAYWRIGHT_SKIP_DRIVER_DOWNLOAD", "1");

pub(super) fn check_step() -> Step {
    let mut step = Step::new(
        "clippy",
        "cargo",
        [
            "clippy",
            "--workspace",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ],
    );
    step.env_overrides
        .push((SKIP_PLAYWRIGHT_DRIVER.0, SKIP_PLAYWRIGHT_DRIVER.1.into()));
    step
}

pub(super) fn fix_step(args_extra: &[String]) -> Step {
    let mut step = Step::new(
        "clippy:fix",
        "cargo",
        [
            "clippy",
            "--fix",
            "--workspace",
            "--all-targets",
            "--allow-dirty",
        ],
    );
    step.args.extend(args_extra.iter().cloned());
    step.env_overrides
        .push((SKIP_PLAYWRIGHT_DRIVER.0, SKIP_PLAYWRIGHT_DRIVER.1.into()));
    step
}
