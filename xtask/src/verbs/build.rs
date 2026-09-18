use std::path::Path;

use anyhow::Result;

use super::{client, database};
use crate::{task, task::Step};

fn backend_build_step(release: bool) -> Step {
    let mut arguments = vec!["build".to_owned()];
    if release {
        arguments.push("--release".to_owned());
    }
    arguments.extend(["-p".to_owned(), "mimux".to_owned()]);
    Step::new("build backend", "cargo", arguments)
}

pub fn exec(root: &Path, release: bool) -> Result<()> {
    database::setup_development(root)?;
    let arguments = if release {
        vec!["--release".to_owned()]
    } else {
        Vec::new()
    };
    client::build(root, &arguments)?;
    task::run(&backend_build_step(release), root)
}
