// migrates scripts/up.sh

use std::path::Path;

use anyhow::{Result, bail};

use crate::{caddy, env};

/// Required `.env` keys for the bring-up orchestration.
const REQUIRED_ENV_KEYS: &[&str] = &[
    "DDNS_DOMAIN",
    "DDNS_TOKEN",
    "CADDY_PORT",
    "CADDY_LAN_IP",
    "SAPP_PORT",
];

/// Commands that must be on PATH before orchestration starts.
/// `shellspec` is intentionally absent — it was retired; do not re-add.
/// `just` is intentionally absent — its binary path is resolved from `SAPP_UP_JUST`
/// and checked separately in `exec_with` so the override is validated, not the literal "just".
const REQUIRED_CMDS: &[&str] = &["cargo", "trunk", "curl", "ss", "ip"];

/// One ordered orchestration step.
pub(crate) struct Step {
    pub(crate) label: String,
    pub(crate) program: String,
    pub(crate) args: Vec<String>,
    /// Env vars scoped ONLY to this one step; never exported globally.
    pub(crate) env_overrides: Vec<(&'static str, String)>,
}

/// Build the ordered sequence of orchestration steps (pure: no I/O, no side effects).
///
/// `caddy_exists` — whether `bin/caddy` is present; drives the conditional stop step.
/// `skip_stop`    — the `SAPP_UP_SKIP_EXISTING_CADDY_STOP=1` guard from `up.sh`.
pub(crate) fn plan(
    just: &str,
    caddy_exists: bool,
    skip_stop: bool,
    domain: &str,
    port: &str,
) -> Vec<Step> {
    let url = format!("https://{domain}.ddns.example:{port}");
    let j = just.to_owned();
    let mut steps: Vec<Step> = Vec::new();

    // Side-effect-free first: tests before any external mutation (mirrors up.sh order).
    // `just test-shell` is retired; replaced by `cargo test -p xtask` (migrates scripts/up.sh).
    steps.push(Step {
        label: "run xtask tests".into(),
        program: "cargo".into(),
        args: vec!["test".into(), "-p".into(), "xtask".into()],
        env_overrides: vec![],
    });
    steps.push(Step {
        label: "run server tests".into(),
        program: j.clone(),
        args: vec!["serve".into(), "test".into()],
        env_overrides: vec![],
    });

    // Conditional: stop existing Caddy only when `bin/caddy` is present and the guard is off.
    if caddy_exists && !skip_stop {
        steps.push(Step {
            label: "stop existing Caddy".into(),
            program: j.clone(),
            args: vec!["tls".into(), "down".into()],
            env_overrides: vec![],
        });
    }

    // External mutation steps.
    steps.push(Step {
        label: "build Caddy".into(),
        program: j.clone(),
        args: vec!["tls".into(), "build-caddy".into()],
        env_overrides: vec![],
    });
    steps.push(Step {
        label: "sync DDNS".into(),
        program: j.clone(),
        args: vec!["tls".into(), "ddns-set".into()],
        env_overrides: vec![],
    });
    steps.push(Step {
        label: "ensure production cert".into(),
        program: j.clone(),
        args: vec!["tls".into(), "cert".into(), "--prod".into()],
        env_overrides: vec![],
    });
    // NO_COLOR scoped to this step only — trunk's colored output corrupts a captured log.
    // Mirrors `run_step_trunk_safe` in up.sh; do NOT export NO_COLOR globally.
    steps.push(Step {
        label: "rebuild sapp-serve".into(),
        program: j.clone(),
        args: vec!["serve".into(), "rebuild".into()],
        env_overrides: vec![("NO_COLOR", "true".into())],
    });

    // Service start, listener check, HTTPS smoke.
    steps.push(Step {
        label: "start Caddy proxy".into(),
        program: j.clone(),
        args: vec!["tls".into(), "up".into()],
        env_overrides: vec![],
    });
    steps.push(Step {
        label: "check Caddy listener".into(),
        program: j.clone(),
        args: vec!["tls".into(), "status".into()],
        env_overrides: vec![],
    });
    steps.push(Step {
        label: "smoke HTTPS URL".into(),
        program: "curl".into(),
        args: vec![
            "-fsS".into(),
            "-I".into(),
            "--connect-timeout".into(),
            "5".into(),
            url,
        ],
        env_overrides: vec![],
    });

    steps
}

/// Run preflight checks + all orchestration steps.
///
/// Injected seams (`have_cmd`, `ip_output_fn`, `run_step`) keep every branch
/// unit-testable without a live environment.
///
/// Order guarantee: preflight runs to completion before the first step is invoked.
/// All `have_cmd` + `dotenv_require` checks fire before any mutation.
pub(crate) fn exec_with(
    env_file: &Path,
    just: &str,
    caddy_exists: bool,
    skip_stop: bool,
    have_cmd: &dyn Fn(&str) -> bool,
    ip_output_fn: &dyn Fn() -> Option<String>,
    run_step: &dyn Fn(&Step) -> Result<()>,
) -> Result<()> {
    // ── Preflight (side-effect-free; must fail before ANY mutation) ───────────
    env::dotenv_require(env_file, REQUIRED_ENV_KEYS)?;

    // Validate the actual just binary (may be overridden via SAPP_UP_JUST), not hardcoded "just".
    // Mirrors up.sh's `require_command "$just_bin"`.
    if !have_cmd(just) {
        bail!("{just} not found");
    }
    for &cmd in REQUIRED_CMDS {
        if !have_cmd(cmd) {
            bail!("{cmd} not found");
        }
    }

    caddy::assert_lan_ip_assigned(env_file, ip_output_fn)?;

    // ── Resolve values needed for the step plan and the final URL ─────────────
    let domain = env::dotenv_get(env_file, "DDNS_DOMAIN")?.unwrap_or_default();
    let port = env::dotenv_get(env_file, "CADDY_PORT")?.unwrap_or_default();
    let url = format!("https://{domain}.ddns.example:{port}");

    // ── Execute ordered steps via injected runner ─────────────────────────────
    let steps = plan(just, caddy_exists, skip_stop, &domain, &port);
    for step in &steps {
        eprintln!("==> {}", step.label);
        run_step(step)?;
    }

    println!("Environment up: {url}");
    Ok(())
}

/// Top-level verb: bring the full SSH-agent-phone environment up.
///
/// Reads `SAPP_UP_ENV_FILE` (default `.env`), `SAPP_UP_JUST` (default `just`),
/// and `SAPP_UP_SKIP_EXISTING_CADDY_STOP` from the environment — mirroring `up.sh`.
pub fn exec(root: &Path) -> Result<()> {
    let env_file_str = std::env::var("SAPP_UP_ENV_FILE").unwrap_or_else(|_| ".env".into());
    let env_file = if std::path::Path::new(&env_file_str).is_absolute() {
        std::path::PathBuf::from(env_file_str)
    } else {
        root.join(&env_file_str)
    };
    let just = std::env::var("SAPP_UP_JUST").unwrap_or_else(|_| "just".into());
    let caddy_exists = root.join("bin").join("caddy").is_file();
    let skip_stop = std::env::var("SAPP_UP_SKIP_EXISTING_CADDY_STOP").as_deref() == Ok("1");

    exec_with(
        &env_file,
        &just,
        caddy_exists,
        skip_stop,
        &|cmd| which::which(cmd).is_ok(),
        &|| {
            std::process::Command::new("ip")
                .args(["-4", "-o", "addr", "show", "scope", "global"])
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        },
        &|step| {
            let mut cmd = std::process::Command::new(&step.program);
            cmd.args(&step.args);
            for (k, v) in &step.env_overrides {
                cmd.env(k, v);
            }
            let status = cmd.status()?;
            if !status.success() {
                bail!(
                    "{} failed (exit {})",
                    step.label,
                    status.code().unwrap_or(-1)
                );
            }
            Ok(())
        },
    )
}

// ── unit tests ────────────────────────────────────────────────────────────────
// All hermetic: no real just/cargo/curl/network. Seams injected via closures.

#[cfg(test)]
mod tests {
    use std::{cell::Cell, io::Write as _};

    use tempfile::NamedTempFile;

    use super::*;

    fn write_full_env(f: &mut NamedTempFile) {
        write!(
            f,
            "DDNS_DOMAIN=sample-app\n\
             DDNS_TOKEN=tok-123\n\
             CADDY_PORT=8443\n\
             CADDY_LAN_IP=192.168.1.50\n\
             SAPP_PORT=7681\n"
        )
        .unwrap();
    }

    const FAKE_IP_OUTPUT: &str =
        "2: eth0    inet 192.168.1.50/24 brd 192.168.1.255 scope global eth0\n";

    // ── up_spec.sh: "fails preflight before running commands when .env is incomplete" ──

    #[test]
    fn preflight_fails_before_any_step_on_missing_key() {
        let mut f = NamedTempFile::new().unwrap();
        // CADDY_LAN_IP is absent — dotenv_require must catch it before any step runs.
        write!(
            f,
            "DDNS_DOMAIN=sample-app\n\
             DDNS_TOKEN=tok-123\n\
             CADDY_PORT=8443\n\
             SAPP_PORT=7681\n"
        )
        .unwrap();

        let step_ran = Cell::new(false);
        let result = exec_with(
            f.path(),
            "just",
            false,
            false,
            &|_| true,
            &|| Some(FAKE_IP_OUTPUT.to_owned()),
            &|_| {
                step_ran.set(true);
                Ok(())
            },
        );

        assert!(result.is_err(), "must fail on missing CADDY_LAN_IP");
        assert!(
            !step_ran.get(),
            "no step must execute before preflight completes"
        );
        let err = result.unwrap_err().to_string();
        assert!(
            err.contains("CADDY_LAN_IP"),
            "error must name the missing key; got: {err}"
        );
    }

    // ── up_spec.sh: "runs tests before mutating DNS, certs, and services" ──
    // Reproduced as an ORDER assertion on the pure plan value.

    #[test]
    fn tests_precede_mutations_in_step_order() {
        // caddy_exists=false, skip_stop=true: no conditional stop step, cleaner ordering test.
        let steps = plan("just", false, true, "sample-app", "8443");

        let cargo_test_idx = steps
            .iter()
            .position(|s| s.program == "cargo" && s.args.iter().any(|a| a == "test"))
            .expect("cargo test step must be in plan");

        let serve_test_idx = steps
            .iter()
            .position(|s| {
                s.program == "just" && s.args == vec!["serve".to_string(), "test".to_string()]
            })
            .expect("serve test step must be in plan");

        let first_mutation_idx = steps
            .iter()
            .position(|s| s.args == vec!["tls".to_string(), "build-caddy".to_string()])
            .expect("build-caddy (first mutation) must be in plan");

        assert!(
            cargo_test_idx < first_mutation_idx,
            "cargo test (idx {cargo_test_idx}) must precede first mutation (idx {first_mutation_idx})"
        );
        assert!(
            serve_test_idx < first_mutation_idx,
            "serve test (idx {serve_test_idx}) must precede first mutation (idx {first_mutation_idx})"
        );
        // cargo test must come before serve test (mirrors up.sh step order)
        assert!(
            cargo_test_idx < serve_test_idx,
            "cargo test (idx {cargo_test_idx}) must appear before serve test (idx {serve_test_idx})"
        );
    }

    // ── NO_COLOR scoped to the rebuild step only (mirrors run_step_trunk_safe in up.sh) ──

    #[test]
    fn no_color_scoped_only_to_rebuild_step() {
        let steps = plan("just", false, true, "test", "8443");

        let rebuild = steps
            .iter()
            .find(|s| s.label == "rebuild sapp-serve")
            .expect("rebuild sapp-serve step must exist");
        assert!(
            rebuild
                .env_overrides
                .iter()
                .any(|(k, v)| *k == "NO_COLOR" && v == "true"),
            "rebuild step must have NO_COLOR=true override"
        );

        for step in steps.iter().filter(|s| s.label != "rebuild sapp-serve") {
            assert!(
                step.env_overrides.iter().all(|(k, _)| *k != "NO_COLOR"),
                "step '{}' must not carry a NO_COLOR override",
                step.label
            );
        }
    }

    // ── SAPP_UP_JUST override: preflight must check the override binary, not "just" ──
    //
    // (a) override binary present, plain "just" absent → must NOT bail on "just not found"
    // (b) override binary absent → must bail before any step runs

    #[test]
    fn preflight_validates_override_just_not_plain_just() {
        // Case (a): override present, plain "just" absent → preflight must pass the just check.
        let mut f = NamedTempFile::new().unwrap();
        write_full_env(&mut f);

        let step_ran = Cell::new(false);
        let result_a = exec_with(
            f.path(),
            "/opt/custom/just",
            false,
            false,
            // plain "just" absent; the override path is considered present
            &|cmd| cmd != "just",
            &|| Some(FAKE_IP_OUTPUT.to_owned()),
            &|_| {
                step_ran.set(true);
                Ok(())
            },
        );
        // With the bug: REQUIRED_CMDS has "just" → have_cmd("just") == false → bails "just not
        // found" With the fix: checks have_cmd("/opt/custom/just") == true → passes; steps
        // run.
        if let Err(ref e) = result_a {
            let msg = e.to_string();
            assert!(
                !msg.contains("just not found"),
                "preflight must not reject the override binary as absent; got: {msg}"
            );
        }
        assert!(
            step_ran.get(),
            "at least one step must run when the override binary is present"
        );

        // Case (b): override binary absent → preflight must fail before any step.
        let mut f2 = NamedTempFile::new().unwrap();
        write_full_env(&mut f2);

        let step_ran_b = Cell::new(false);
        let result_b = exec_with(
            f2.path(),
            "/broken/just",
            false,
            false,
            &|_| false, // nothing found
            &|| Some(FAKE_IP_OUTPUT.to_owned()),
            &|_| {
                step_ran_b.set(true);
                Ok(())
            },
        );
        assert!(
            result_b.is_err(),
            "must fail when override binary is absent"
        );
        assert!(
            !step_ran_b.get(),
            "no step must execute before preflight completes"
        );
        let err = result_b.unwrap_err().to_string();
        assert!(
            err.contains("/broken/just"),
            "error must name the missing override binary; got: {err}"
        );
    }

    // ── Full step order: all labels + programs in exact index order ──
    //
    // Catches any reordering at ANY position, not just tests-before-mutations.

    #[test]
    fn full_step_order_no_caddy_stop() {
        // caddy_exists=false → no conditional "stop existing Caddy" step → 9 steps total.
        let steps = plan("just", false, false, "my-domain", "8443");

        let expected: &[(&str, &str)] = &[
            ("run xtask tests", "cargo"),
            ("run server tests", "just"),
            ("build Caddy", "just"),
            ("sync DDNS", "just"),
            ("ensure production cert", "just"),
            ("rebuild sapp-serve", "just"),
            ("start Caddy proxy", "just"),
            ("check Caddy listener", "just"),
            ("smoke HTTPS URL", "curl"),
        ];

        assert_eq!(
            steps.len(),
            expected.len(),
            "plan must emit exactly {} steps when caddy_exists=false, got {}",
            expected.len(),
            steps.len(),
        );
        for (i, ((exp_label, exp_prog), step)) in expected.iter().zip(&steps).enumerate() {
            assert_eq!(
                step.label.as_str(),
                *exp_label,
                "step[{i}] label: expected {exp_label:?}, got {:?}",
                step.label,
            );
            assert_eq!(
                step.program.as_str(),
                *exp_prog,
                "step[{i}] program: expected {exp_prog:?}, got {:?}",
                step.program,
            );
        }
    }

    // ── missing required command aborts preflight before any step ──

    #[test]
    fn preflight_fails_on_missing_required_command() {
        let mut f = NamedTempFile::new().unwrap();
        write_full_env(&mut f);

        let step_ran = Cell::new(false);
        let result = exec_with(
            f.path(),
            "just",
            false,
            false,
            &|cmd| cmd != "trunk", // trunk is absent
            &|| Some(FAKE_IP_OUTPUT.to_owned()),
            &|_| {
                step_ran.set(true);
                Ok(())
            },
        );

        assert!(result.is_err(), "must fail when trunk is missing");
        assert!(
            !step_ran.get(),
            "no step must run before preflight completes"
        );
        let err = result.unwrap_err().to_string();
        assert!(
            err.contains("trunk"),
            "error must name the missing command; got: {err}"
        );
    }
}
