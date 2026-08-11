use std::path::Path;

use anyhow::Result;

use crate::task::Step;

pub(crate) fn build_step(release: bool) -> Step {
    let mut arguments = vec![
        "--config".to_owned(),
        "crates/frontend/mimux-client/Trunk.toml".to_owned(),
        "build".to_owned(),
    ];
    if release {
        arguments.push("--release".to_owned());
    }
    Step {
        label: "build client".into(),
        program: "trunk".into(),
        args: arguments,
        env_overrides: vec![("NO_COLOR", "true".into())],
    }
}

pub(crate) fn serve_step(release: bool, port: u16) -> Step {
    let mut arguments = vec![
        "--config".to_owned(),
        "crates/frontend/mimux-client/Trunk.toml".to_owned(),
        "serve".to_owned(),
        "--port".to_owned(),
        port.to_string(),
    ];
    if release {
        arguments.push("--release".to_owned());
    }
    Step {
        label: "serve client with Trunk".into(),
        program: "trunk".into(),
        args: arguments,
        env_overrides: vec![("NO_COLOR", "true".into())],
    }
}

pub(crate) fn restore_gitkeep(root: &Path) -> Result<()> {
    std::fs::write(root.join("crates/frontend/mimux-client/dist/.gitkeep"), "")?;
    Ok(())
}
