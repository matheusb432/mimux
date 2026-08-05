use std::path::Path;

use anyhow::{Result, bail};

use super::client;
use crate::task::Step;

const REQUIRED_CMDS: &[&str] = &["cargo", "trunk"];

pub(crate) fn plan(release: bool) -> Vec<Step> {
    let mut serve_args = vec!["run".to_string(), "--quiet".to_string()];
    if release {
        serve_args.push("--release".to_string());
    }
    serve_args.extend([
        "-p".to_string(),
        "mimux-server".to_string(),
        "--".to_string(),
        "--hermetic".to_string(),
    ]);
    vec![
        client::build_step(release),
        Step {
            label: "run mimux-server (hermetic, foreground)".into(),
            program: "cargo".into(),
            args: serve_args,
            env_overrides: vec![],
        },
    ]
}

pub(crate) fn exec_with(
    release: bool,
    have_cmd: &dyn Fn(&str) -> bool,
    run_step: &dyn Fn(&Step) -> Result<()>,
    restore_gitkeep: &dyn Fn() -> Result<()>,
) -> Result<()> {
    for &cmd in REQUIRED_CMDS {
        if !have_cmd(cmd) {
            bail!("{cmd} not found");
        }
    }
    let steps = plan(release);
    run_step(&steps[0])?;
    restore_gitkeep()?;
    run_step(&steps[1])?;
    Ok(())
}

pub fn exec(root: &Path, args: &crate::cli::UpArgs) -> Result<()> {
    exec_with(
        args.release,
        &|cmd| which::which(cmd).is_ok(),
        &|step| crate::task::run(step, root),
        &|| client::restore_gitkeep(root),
    )
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    #[test]
    fn debug_plan_builds_client_then_runs_hermetic_serve() {
        let steps = plan(false);
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].program, Path::new("trunk"));
        assert_eq!(
            steps[0].args,
            [
                "--config",
                "crates/frontend/mimux-client/Trunk.toml",
                "build",
            ]
        );
        assert!(!steps[0].args.iter().any(|a| a == "--release"));
        assert_eq!(steps[1].program, Path::new("cargo"));
        assert!(!steps[1].args.iter().any(|a| a == "--release"));
        assert_eq!(steps[1].args.last().unwrap(), "--hermetic");
    }

    #[test]
    fn release_flag_propagates_to_both_steps() {
        let steps = plan(true);
        assert!(steps[0].args.iter().any(|a| a == "--release"));
        assert!(steps[1].args.iter().any(|a| a == "--release"));
        assert_eq!(steps[1].args.last().unwrap(), "--hermetic");
    }

    #[test]
    fn no_color_scoped_only_to_the_client_build() {
        let steps = plan(false);
        assert!(
            steps[0]
                .env_overrides
                .iter()
                .any(|(k, v)| *k == "NO_COLOR" && v == "true")
        );
        assert!(steps[1].env_overrides.is_empty());
    }

    #[test]
    fn preflight_fails_before_any_step() {
        let ran = RefCell::new(Vec::<String>::new());
        let result = exec_with(
            false,
            &|cmd| cmd != "trunk",
            &|s| {
                ran.borrow_mut().push(s.label.clone());
                Ok(())
            },
            &|| Ok(()),
        );
        assert!(result.is_err());
        assert!(
            ran.borrow().is_empty(),
            "no step before preflight completes"
        );
        assert!(result.unwrap_err().to_string().contains("trunk"));
    }

    #[test]
    fn gitkeep_restored_between_client_build_and_serve() {
        let order = RefCell::new(Vec::<String>::new());
        exec_with(
            false,
            &|_| true,
            &|s| {
                order.borrow_mut().push(s.label.clone());
                Ok(())
            },
            &|| {
                order.borrow_mut().push("gitkeep".into());
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(
            *order.borrow(),
            vec![
                "build client".to_string(),
                "gitkeep".to_string(),
                "run mimux-server (hermetic, foreground)".to_string(),
            ]
        );
    }
}
