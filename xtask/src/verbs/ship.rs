//! `xtask ship` — preflight + ship the environment locally.
//!
//! Runs the static gate and the full test matrix, rebuilds `sapp-serve`,
//! starts the `tailscale serve` HTTPS proxy (`just tls up`), verifies it,
//! then smokes the tailnet URL.
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

use super::tls::{HTTPS_PORT, tailscale_json};
use crate::{env, tailscale, task::Step};

/// Required `.env` keys for bring-up. `tailscale serve` derives the rest from the tailnet.
const REQUIRED_ENV_KEYS: &[&str] = &["SAPP_PORT"];

/// Commands that must be on PATH before orchestration starts.
/// `just` is intentionally absent — its path comes from `SAPP_UP_JUST` and is
/// checked separately in `exec_with` so the override is validated, not the literal "just".
const REQUIRED_CMDS: &[&str] = &["cargo", "trunk", "curl", "tailscale"];

/// Build the ordered sequence of orchestration steps (pure: no I/O, no side effects).
///
/// `url` — the resolved tailnet HTTPS URL, smoked as the final step.
/// `force` — skip only the test preflight; release build, tls bring-up, and the
/// HTTPS smoke still run.
pub(crate) fn plan(just: &str, url: &str, force: bool) -> Vec<Step> {
    let j = PathBuf::from(just);
    let mut steps = Vec::new();

    if !force {
        // Side-effect-free first: the static gate plus the full test matrix
        // before any external mutation, delegating to the canonical verbs
        // rather than duplicating their step logic here.
        steps.push(Step::new("run static gate", j.clone(), ["check"]));
        steps.push(Step::new(
            "run full test gate",
            j.clone(),
            ["test", "--all"],
        ));
    }

    steps.extend([
        // NO_COLOR scoped to this step only — trunk's colored output corrupts a captured log.
        Step {
            label: "rebuild sapp-serve".into(),
            program: j.clone(),
            args: vec!["serve".into(), "rebuild".into()],
            env_overrides: vec![("NO_COLOR", "true".into())],
        },
        // Service start, serve check, HTTPS smoke.
        Step {
            label: "start tailscale serve".into(),
            program: j.clone(),
            args: vec!["tls".into(), "up".into()],
            env_overrides: vec![],
        },
        Step {
            label: "check tailscale serve".into(),
            program: j.clone(),
            args: vec!["tls".into(), "status".into()],
            env_overrides: vec![],
        },
        Step {
            label: "smoke HTTPS URL".into(),
            program: "curl".into(),
            args: vec![
                "-fsS".into(),
                "-I".into(),
                "--connect-timeout".into(),
                "5".into(),
                url.to_owned(),
            ],
            env_overrides: vec![],
        },
    ]);

    steps
}

/// Run preflight checks + all orchestration steps.
///
/// Injected seams (`have_cmd`, `ts_status`, `run_step`) keep every branch
/// unit-testable without a live environment. Preflight runs to completion before
/// the first step is invoked.
pub(crate) fn exec_with(
    env_file: &Path,
    just: &str,
    force: bool,
    have_cmd: &dyn Fn(&str) -> bool,
    ts_status: &dyn Fn() -> Result<String>,
    run_step: &dyn Fn(&Step) -> Result<()>,
) -> Result<()> {
    // ── Preflight (side-effect-free; must fail before ANY mutation) ───────────
    env::dotenv_require(env_file, REQUIRED_ENV_KEYS)?;

    // Validate the actual just binary (may be overridden via SAPP_UP_JUST), not hardcoded "just".
    if !have_cmd(just) {
        bail!("{just} not found");
    }
    for &cmd in REQUIRED_CMDS {
        if !have_cmd(cmd) {
            bail!("{cmd} not found");
        }
    }

    // Resolve the tailnet URL for the serve step's final smoke.
    let url = tailscale::self_https_url(&ts_status()?, HTTPS_PORT)?;

    // ── Execute ordered steps via injected runner ─────────────────────────────
    for step in &plan(just, &url, force) {
        eprintln!("==> {}", step.label);
        run_step(step)?;
    }

    println!("Environment up: {url}");
    Ok(())
}

/// Top-level verb: ship the full SSH-agent-phone environment locally.
///
/// Reads `SAPP_UP_ENV_FILE` (default `.env`) and `SAPP_UP_JUST` (default `just`).
pub fn exec(root: &Path, args: &crate::cli::ShipArgs) -> Result<()> {
    let env_file_str = std::env::var("SAPP_UP_ENV_FILE").unwrap_or_else(|_| ".env".into());
    let env_file = if Path::new(&env_file_str).is_absolute() {
        std::path::PathBuf::from(env_file_str)
    } else {
        root.join(&env_file_str)
    };
    let just = std::env::var("SAPP_UP_JUST").unwrap_or_else(|_| "just".into());

    exec_with(
        &env_file,
        &just,
        args.force,
        &|cmd| which::which(cmd).is_ok(),
        &|| tailscale_json(&["status", "--json"]),
        &|step| crate::task::run(step, root),
    )
}

// ── unit tests ────────────────────────────────────────────────────────────────
// All hermetic: no real just/cargo/curl/tailscale. Seams injected via closures.
#[cfg(test)]
mod tests {
    use std::{cell::Cell, io::Write as _};

    use tempfile::NamedTempFile;

    use super::*;

    const STATUS_RUNNING: &str =
        r#"{"BackendState":"Running","Self":{"DNSName":"box.tailnet.ts.net."}}"#;
    const URL: &str = "https://box.tailnet.ts.net";

    fn env_with_port(f: &mut NamedTempFile) {
        writeln!(f, "SAPP_PORT=7681").unwrap();
    }

    #[test]
    fn preflight_fails_before_any_step_on_missing_key() {
        let f = NamedTempFile::new().unwrap(); // no SAPP_PORT

        let step_ran = Cell::new(false);
        let result = exec_with(
            f.path(),
            "just",
            false,
            &|_| true,
            &|| Ok(STATUS_RUNNING.into()),
            &|_| {
                step_ran.set(true);
                Ok(())
            },
        );

        assert!(result.is_err(), "must fail on missing SAPP_PORT");
        assert!(
            !step_ran.get(),
            "no step must execute before preflight completes"
        );
        assert!(
            result.unwrap_err().to_string().contains("SAPP_PORT"),
            "error must name the missing key"
        );
    }

    #[test]
    fn tests_precede_mutations_in_step_order() {
        let steps = plan("just", URL, false);
        let test_gate_idx = steps
            .iter()
            .position(|s| s.args == vec!["test".to_string(), "--all".to_string()])
            .expect("test gate step must be in plan");
        let first_mutation_idx = steps
            .iter()
            .position(|s| s.args == vec!["tls".to_string(), "up".to_string()])
            .expect("tls up (first mutation) must be in plan");
        assert!(
            test_gate_idx < first_mutation_idx,
            "test gate (idx {test_gate_idx}) must precede tls up (idx {first_mutation_idx})"
        );
    }

    #[test]
    fn no_color_scoped_only_to_rebuild_step() {
        let steps = plan("just", URL, false);
        let rebuild = steps
            .iter()
            .find(|s| s.label == "rebuild sapp-serve")
            .expect("rebuild step must exist");
        assert!(
            rebuild
                .env_overrides
                .iter()
                .any(|(k, v)| *k == "NO_COLOR" && v == "true")
        );
        for step in steps.iter().filter(|s| s.label != "rebuild sapp-serve") {
            assert!(
                step.env_overrides.iter().all(|(k, _)| *k != "NO_COLOR"),
                "step '{}' must not carry a NO_COLOR override",
                step.label
            );
        }
    }

    #[test]
    fn full_step_order() {
        let steps = plan("just", URL, false);
        let expected: &[(&str, &str)] = &[
            ("run static gate", "just"),
            ("run full test gate", "just"),
            ("rebuild sapp-serve", "just"),
            ("start tailscale serve", "just"),
            ("check tailscale serve", "just"),
            ("smoke HTTPS URL", "curl"),
        ];
        assert_eq!(steps.len(), expected.len());
        for (i, ((exp_label, exp_prog), step)) in expected.iter().zip(&steps).enumerate() {
            assert_eq!(step.label.as_str(), *exp_label, "step[{i}] label");
            assert_eq!(step.program, PathBuf::from(exp_prog), "step[{i}] program");
        }
        // The smoke step carries the resolved URL as its last arg.
        assert_eq!(steps.last().unwrap().args.last().unwrap(), URL);
    }

    #[test]
    fn force_skips_only_the_gate_preflights() {
        let steps = plan("just", URL, true);
        assert_eq!(steps.len(), 4);
        assert_eq!(steps.first().unwrap().label, "rebuild sapp-serve");
        assert!(
            steps
                .iter()
                .all(|s| s.args != vec!["test".to_string(), "--all".to_string()]
                    && s.args != vec!["check".to_string()])
        );
        assert_eq!(steps.last().unwrap().args.last().unwrap(), URL);
    }

    #[test]
    fn preflight_validates_override_just_not_plain_just() {
        let mut f = NamedTempFile::new().unwrap();
        env_with_port(&mut f);

        let step_ran = Cell::new(false);
        let result = exec_with(
            f.path(),
            "/opt/custom/just",
            false,
            &|cmd| cmd != "just", // plain "just" absent; override present
            &|| Ok(STATUS_RUNNING.into()),
            &|_| {
                step_ran.set(true);
                Ok(())
            },
        );
        if let Err(ref e) = result {
            assert!(
                !e.to_string().contains("just not found"),
                "must not reject the override binary; got: {e}"
            );
        }
        assert!(
            step_ran.get(),
            "a step must run when the override binary is present"
        );
    }

    #[test]
    fn preflight_fails_on_missing_required_command() {
        let mut f = NamedTempFile::new().unwrap();
        env_with_port(&mut f);

        let step_ran = Cell::new(false);
        let result = exec_with(
            f.path(),
            "just",
            false,
            &|cmd| cmd != "tailscale", // tailscale absent
            &|| Ok(STATUS_RUNNING.into()),
            &|_| {
                step_ran.set(true);
                Ok(())
            },
        );
        assert!(result.is_err(), "must fail when tailscale is missing");
        assert!(
            !step_ran.get(),
            "no step must run before preflight completes"
        );
        assert!(result.unwrap_err().to_string().contains("tailscale"));
    }
}
