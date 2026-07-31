use std::path::Path;

use anyhow::Result;

use crate::{task, task::Step};

pub fn run(root: &Path) -> Result<()> {
    task::check_all(&[check_step()], root, "run `just fix`")?;
    Ok(())
}

// Static checks do not need the browser driver downloaded by the E2E build script.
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
