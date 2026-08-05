pub(crate) mod evidence;

use std::{path::Path, process::Command};

use anyhow::{Result, bail};

const ENGINES: &[&str] = &[
    // "chromium", // ? uncomment to test chromium
    "webkit",
];

const INSTALL_ATTEMPTS_MAX: u32 = 4;

// Each spec owns a browser and server process.
const TEST_THREADS: &str = "4";

// Keep the driver outside target so cargo clean does not force a new download.
const DRIVER_CACHE_DIR: &str = ".cache/playwright-driver";

#[derive(Debug, PartialEq)]
pub(crate) enum InstallOutcome {
    Installed { attempt: u32 },
    Failed,
}

pub(crate) fn decide_install(try_install: &dyn Fn() -> bool, attempts_max: u32) -> InstallOutcome {
    let mut attempt = 1_u32;
    loop {
        if try_install() {
            return InstallOutcome::Installed { attempt };
        }
        if attempt >= attempts_max {
            return InstallOutcome::Failed;
        }
        attempt += 1;
        eprintln!("browser install stalled or failed; retrying ({attempt}/{attempts_max})...");
    }
}

pub(crate) fn engines_from_env(requested: Option<&str>) -> Vec<&'static str> {
    match requested {
        Some(name) => ENGINES
            .iter()
            .copied()
            .filter(|engine| *engine == name)
            .collect(),
        None => ENGINES.to_vec(),
    }
}

pub fn exec(root: &Path, evidences: bool) -> Result<()> {
    let server = root.join("target/release/mimux-server");
    if !server.is_file() {
        bail!(
            "browser smokes require {} (run `just build --release`)",
            server.display()
        );
    }
    let client = root.join("crates/frontend/mimux-client/dist/index.html");
    if !client.is_file() {
        bail!(
            "browser smokes require {} (run `just build --release`)",
            client.display()
        );
    }
    let requested = std::env::var("MIMUX_BROWSER").ok();
    let engines = engines_from_env(requested.as_deref());
    if engines.is_empty() {
        bail!(
            "MIMUX_BROWSER={} is not one of {ENGINES:?}",
            requested.unwrap_or_default()
        );
    }

    let cache_dir = root.join(DRIVER_CACHE_DIR);
    let outcome = decide_install(
        &|| {
            Command::new("cargo")
                .args([
                    "run",
                    "--quiet",
                    "-p",
                    "mimux-e2e",
                    "--bin",
                    "install-browsers",
                    "--",
                ])
                .args(&engines)
                .env("PLAYWRIGHT_DRIVER_CACHE_DIR", &cache_dir)
                .current_dir(root)
                .status()
                .is_ok_and(|status| status.success())
        },
        INSTALL_ATTEMPTS_MAX,
    );

    match outcome {
        InstallOutcome::Installed { attempt } => {
            println!("playwright browsers ready (attempt {attempt})");
        }
        InstallOutcome::Failed => {
            bail!("playwright browser install failed after {INSTALL_ATTEMPTS_MAX} attempts");
        }
    }

    evidence::prune(root, evidences)?;
    let smokes = run_smokes(root, &engines, &cache_dir, evidences);
    evidence::print_report(root, evidences);
    smokes?;

    Ok(())
}

fn run_smokes(root: &Path, engines: &[&str], cache_dir: &Path, evidences: bool) -> Result<()> {
    for engine in engines {
        println!("==> browser smokes on {engine}");
        let mut command = Command::new("cargo");
        command
            .args([
                "test",
                "-p",
                "mimux-e2e",
                "--test",
                "browser",
                "--",
                "--test-threads",
                TEST_THREADS,
                // Keep server-harness and benchmark coverage out of the browser smoke gate.
                "--skip",
                "mimux_server_lifecycle",
                "--skip",
                "terminal_performance::terminal_xterm_write_benchmark",
            ])
            .env("MIMUX_BROWSER", engine)
            .env("PLAYWRIGHT_DRIVER_CACHE_DIR", cache_dir)
            .current_dir(root);
        configure_evidence(&mut command, evidences);
        if !command.status()?.success() {
            bail!("browser smokes failed on {engine}");
        }
    }
    Ok(())
}

fn configure_evidence(command: &mut Command, evidences: bool) {
    if evidences {
        command.env("MIMUX_E2E_EVIDENCE", "1");
    } else {
        command.env_remove("MIMUX_E2E_EVIDENCE");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_engine_runs_when_none_is_requested() {
        assert_eq!(engines_from_env(None), ["webkit"]);
    }

    #[test]
    fn a_requested_engine_runs_only_when_enabled() {
        assert_eq!(engines_from_env(Some("webkit")), ["webkit"]);
        assert!(engines_from_env(Some("chromium")).is_empty());
    }

    #[test]
    fn an_unknown_engine_selects_nothing_so_the_verb_can_report_it() {
        assert!(engines_from_env(Some("firefox")).is_empty());
    }

    #[test]
    fn install_succeeds_on_the_first_attempt() {
        assert_eq!(
            decide_install(&|| true, INSTALL_ATTEMPTS_MAX),
            InstallOutcome::Installed { attempt: 1 }
        );
    }

    #[test]
    fn install_retries_after_a_failure() {
        use std::cell::Cell;
        let calls = Cell::new(0_u32);
        let outcome = decide_install(
            &|| {
                let attempt = calls.get() + 1;
                calls.set(attempt);
                attempt == 2
            },
            INSTALL_ATTEMPTS_MAX,
        );
        assert_eq!(outcome, InstallOutcome::Installed { attempt: 2 });
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn install_gives_up_after_the_attempt_cap() {
        use std::cell::Cell;
        let calls = Cell::new(0_u32);
        let outcome = decide_install(
            &|| {
                calls.set(calls.get() + 1);
                false
            },
            INSTALL_ATTEMPTS_MAX,
        );
        assert_eq!(outcome, InstallOutcome::Failed);
        assert_eq!(calls.get(), INSTALL_ATTEMPTS_MAX);
    }

    #[test]
    fn evidence_environment_is_explicit_for_both_modes() {
        let mut disabled = Command::new("true");
        disabled.env("MIMUX_E2E_EVIDENCE", "inherited");
        configure_evidence(&mut disabled, false);
        let disabled_value = disabled
            .get_envs()
            .find(|(name, _)| *name == "MIMUX_E2E_EVIDENCE")
            .map(|(_, value)| value);
        assert_eq!(disabled_value, Some(None));

        let mut enabled = Command::new("true");
        configure_evidence(&mut enabled, true);
        let enabled_value = enabled
            .get_envs()
            .find(|(name, _)| *name == "MIMUX_E2E_EVIDENCE")
            .and_then(|(_, value)| value);
        assert_eq!(enabled_value, Some(std::ffi::OsStr::new("1")));
    }
}
