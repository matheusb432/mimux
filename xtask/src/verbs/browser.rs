//! `xtask test-browser` -- the browser smokes.
//!
//! The suite is Rust: `sapp-e2e` drives Playwright through `playwright-rs`,
//! which ships its own Node binary, so neither Node nor npm is a prerequisite.
//! Installing browsers is the only step that can touch the network, and it is
//! the flaky one, so it keeps a bounded retry.

pub(crate) mod evidence;

use std::{path::Path, process::Command};

use anyhow::{Result, bail};

/// Engines the smokes can run against. Chromium is the default; webkit
/// reproduces iOS Safari, which is where this phone-first application ships.
const ENGINES: &[&str] = &["chromium", "webkit"];

/// Maximum browser-install attempts before giving up.
const INSTALL_ATTEMPTS_MAX: u32 = 4;

/// Concurrent spec threads. Each spec owns a browser and a `sapp-serve`, so an
/// unbounded run would open one of each per test at once.
const TEST_THREADS: &str = "4";

/// Keeps the ~90 MB Playwright driver in a stable, gitignored path instead of
/// `target/`, so `cargo clean` and the static gates' skip flag do not force a
/// re-download.
const DRIVER_CACHE_DIR: &str = ".cache/playwright-driver";

/// Outcome of the install-decision helper.
#[derive(Debug, PartialEq)]
pub(crate) enum InstallOutcome {
    /// Install succeeded on the given attempt number.
    Installed { attempt: u32 },
    /// All `attempts_max` attempts failed or stalled.
    Failed,
}

/// Runs `try_install` until it succeeds or `attempts_max` is reached.
///
/// The installer is idempotent and reports an already-present browser as
/// success, so there is no separate cache probe to keep in sync with a pinned
/// build number.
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

/// Selects the engines to run from `SAPP_BROWSER`: one named engine, or every
/// engine when unset.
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

/// Runs `xtask test-browser`: install the browsers, then run the smokes on
/// each selected engine. With `evidences`, every spec -- passing or failing --
/// leaves a screenshot under `.artifacts/e2e`.
pub fn exec(root: &Path, evidences: bool) -> Result<()> {
    let requested = std::env::var("SAPP_BROWSER").ok();
    let engines = engines_from_env(requested.as_deref());
    if engines.is_empty() {
        bail!(
            "SAPP_BROWSER={} is not one of {ENGINES:?}",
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
                    "sapp-e2e",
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

    crate::process::result("test-browser", "PASS");
    Ok(())
}

/// Runs the spec binary once per engine, stopping at the first engine that
/// fails.
fn run_smokes(root: &Path, engines: &[&str], cache_dir: &Path, evidences: bool) -> Result<()> {
    for engine in engines {
        println!("==> browser smokes on {engine}");
        let mut command = Command::new("cargo");
        command
            .args([
                "test",
                "-p",
                "sapp-e2e",
                "--test",
                "browser",
                "--",
                "--test-threads",
                TEST_THREADS,
            ])
            .env("SAPP_BROWSER", engine)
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
        command.env("SAPP_E2E_EVIDENCE", "1");
    } else {
        command.env_remove("SAPP_E2E_EVIDENCE");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_engine_runs_when_none_is_requested() {
        assert_eq!(engines_from_env(None), ["chromium", "webkit"]);
    }

    #[test]
    fn a_requested_engine_runs_alone() {
        assert_eq!(engines_from_env(Some("webkit")), ["webkit"]);
        assert_eq!(engines_from_env(Some("chromium")), ["chromium"]);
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
        disabled.env("SAPP_E2E_EVIDENCE", "inherited");
        configure_evidence(&mut disabled, false);
        let disabled_value = disabled
            .get_envs()
            .find(|(name, _)| *name == "SAPP_E2E_EVIDENCE")
            .map(|(_, value)| value);
        assert_eq!(disabled_value, Some(None));

        let mut enabled = Command::new("true");
        configure_evidence(&mut enabled, true);
        let enabled_value = enabled
            .get_envs()
            .find(|(name, _)| *name == "SAPP_E2E_EVIDENCE")
            .and_then(|(_, value)| value);
        assert_eq!(enabled_value, Some(std::ffi::OsStr::new("1")));
    }
}
