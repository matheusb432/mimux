use std::path::Path;

use anyhow::Result;

use super::client;
use crate::{task, task::Step};

fn backend_build_step(release: bool) -> Step {
    let mut arguments = vec!["build".to_owned()];
    if release {
        arguments.push("--release".to_owned());
    }
    arguments.extend([
        "--manifest-path".to_owned(),
        "crates/backend/mimux-server/Cargo.toml".to_owned(),
    ]);
    Step::new("build backend", "cargo", arguments)
}

pub fn exec(root: &Path, release: bool) -> Result<()> {
    task::run(&client::build_step(release), root)?;
    client::restore_gitkeep(root)?;
    task::run(&backend_build_step(release), root)
}
