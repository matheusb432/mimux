use std::path::Path;

use anyhow::{Result, bail};

use super::{build, database};
use crate::task::{self, Step};

const REQUIRED_CMDS: &[&str] = &["cargo", "trunk", "tmux"];

fn preflight(have_command: &dyn Fn(&str) -> bool) -> Result<()> {
    let missing_commands = REQUIRED_CMDS
        .iter()
        .copied()
        .filter(|command| !have_command(command))
        .collect::<Vec<_>>();
    if !missing_commands.is_empty() {
        bail!(
            "required commands are missing: {}\nrun `just bootstrap`, then retry `just ship`",
            missing_commands.join(", ")
        );
    }

    Ok(())
}

fn deployment_steps(root: &Path) -> [Step; 3] {
    let mimux = root.join("target/release/mimux");
    [
        Step::new("stop Mimux", &mimux, ["down"]),
        Step::new("set up Mimux", &mimux, ["setup"]),
        Step::new("start Mimux", mimux, ["up"]),
    ]
}

fn deploy(root: &Path) -> Result<()> {
    for step in deployment_steps(root) {
        task::run(&step, root)?;
    }
    Ok(())
}

pub fn exec(root: &Path, args: &crate::cli::ShipArgs) -> Result<()> {
    preflight(&|command| which::which(command).is_ok())?;
    database::setup_development(root)?;

    if !args.force {
        task::run(&Step::new("quality check", "just", ["check"]), root)?;
    }

    build::exec(root, true)?;

    if !args.force {
        task::run(
            &Step::new("full test matrix", "just", ["_test-all-prebuilt"]),
            root,
        )?;
    }

    deploy(root)?;
    println!("Mimux is running");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deployment_stops_then_migrates_then_starts() {
        let root = Path::new("/workspace/mimux");
        let steps = deployment_steps(root);

        assert_eq!(
            steps.map(|step| (step.label, step.program, step.args)),
            [
                (
                    "stop Mimux".to_owned(),
                    root.join("target/release/mimux"),
                    vec!["down".to_owned()],
                ),
                (
                    "set up Mimux".to_owned(),
                    root.join("target/release/mimux"),
                    vec!["setup".to_owned()],
                ),
                (
                    "start Mimux".to_owned(),
                    root.join("target/release/mimux"),
                    vec!["up".to_owned()],
                ),
            ]
        );
    }

    #[test]
    fn preflight_fails_on_missing_required_command() {
        let result = preflight(&|command| command != "trunk");
        assert!(result.is_err(), "must fail when trunk is missing");
        let error = result.unwrap_err().to_string();
        assert!(error.contains("trunk"), "got: {error}");
        assert!(error.contains("just bootstrap"), "got: {error}");
        assert!(error.contains("just ship"), "got: {error}");
    }

    #[test]
    fn preflight_does_not_require_tailscale_or_curl() {
        assert!(preflight(&|command| matches!(command, "cargo" | "trunk" | "tmux")).is_ok());
    }
}
