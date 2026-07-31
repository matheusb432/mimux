use std::path::Path;

use anyhow::Result;

use super::{format, lint};
use crate::task;

pub fn run(root: &Path, args_extra: &[String]) -> Result<()> {
    task::run_all(&[lint::fix_step(args_extra)], root)?;
    task::run_all(&format::write_steps(root)?, root)?;
    Ok(())
}
