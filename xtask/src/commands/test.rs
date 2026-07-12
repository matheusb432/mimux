//! `xtask test` — the canonical test matrix (cli-just-automation §5): a fast quiet gate by
//! default, `--e2e` for browser smokes only, `--all` for the gate plus browser smokes, and
//! `--verbose` (composes with any scope) for full tool logs instead of the terse default.
//!
//! Orchestrates the existing per-domain recipes (`just serve test`, `just serve test-browser`)
//! rather than reimplementing their fmt/clippy/structure/grep checks here.

use std::path::Path;

use anyhow::{Result, bail};

use super::steps::Step;

/// Commands that must be on PATH before any scope runs.
const REQUIRED_CMDS: &[&str] = &["cargo", "just"];

/// Which slice of the suite to run, derived from `--e2e`/`--all` (clap enforces they
/// cannot both be set).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Scope {
    /// fmt-check, check-no-legacy-mux, check-structure, workspace + client host Rust tests.
    Gate,
    /// Browser smokes only.
    E2e,
    /// `Gate` followed by `E2e`.
    All,
}

pub(crate) fn scope_of(e2e: bool, all: bool) -> Scope {
    if e2e {
        Scope::E2e
    } else if all {
        Scope::All
    } else {
        Scope::Gate
    }
}

/// `cargo test`'s quiet-by-default / full-logs-under-verbose tail: `--quiet`, or
/// `-- --nocapture` when `verbose`.
fn quiet_or_nocapture(verbose: bool) -> Vec<String> {
    if verbose {
        vec!["--".to_string(), "--nocapture".to_string()]
    } else {
        vec!["--quiet".to_string()]
    }
}

/// The default gate: one call into `just serve test` (fmt-check, check-no-legacy-mux,
/// check-structure, workspace `cargo test` already wired there) plus client host tests,
/// which `serve test` does not cover.
fn gate_steps(verbose: bool) -> Vec<Step> {
    let mut server_args = vec!["serve".to_string(), "test".to_string()];
    server_args.extend(quiet_or_nocapture(verbose));

    let mut client_args = vec![
        "test".to_string(),
        "-p".to_string(),
        "sapp-client".to_string(),
    ];
    client_args.extend(quiet_or_nocapture(verbose));

    vec![
        Step {
            label: "server domain gate (fmt-check, check-structure, workspace tests)".into(),
            program: "just".into(),
            args: server_args,
            env_overrides: vec![],
        },
        Step {
            label: "client host tests".into(),
            program: "cargo".into(),
            args: client_args,
            env_overrides: vec![],
        },
    ]
}

/// Browser smokes only, via the existing `just serve test-browser` module recipe.
fn e2e_steps() -> Vec<Step> {
    vec![Step {
        label: "browser smoke".into(),
        program: "just".into(),
        args: vec!["serve".into(), "test-browser".into()],
        env_overrides: vec![],
    }]
}

/// Build the ordered steps for `scope` (pure: no I/O). The gate runs before browser smokes
/// under `All` — fast Rust checks fail loud before the slow Playwright run starts.
pub(crate) fn plan(scope: Scope, verbose: bool) -> Vec<Step> {
    match scope {
        Scope::Gate => gate_steps(verbose),
        Scope::E2e => e2e_steps(),
        Scope::All => {
            let mut steps = gate_steps(verbose);
            steps.extend(e2e_steps());
            steps
        }
    }
}

/// Preflight, then run every step in `plan` via the injected runner.
pub(crate) fn exec_with(
    scope: Scope,
    verbose: bool,
    have_cmd: &dyn Fn(&str) -> bool,
    run_step: &dyn Fn(&Step) -> Result<()>,
) -> Result<()> {
    for &cmd in REQUIRED_CMDS {
        if !have_cmd(cmd) {
            bail!("{cmd} not found");
        }
    }
    for step in &plan(scope, verbose) {
        eprintln!("==> {}", step.label);
        run_step(step)?;
    }
    Ok(())
}

pub fn exec(root: &Path, args: &crate::cli::TestArgs) -> Result<()> {
    exec_with(
        scope_of(args.e2e, args.all),
        args.verbose,
        &|cmd| which::which(cmd).is_ok(),
        &|step| super::steps::run(step, root),
    )
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    #[test]
    fn default_scope_is_gate() {
        assert_eq!(scope_of(false, false), Scope::Gate);
    }

    #[test]
    fn e2e_flag_selects_e2e_scope() {
        assert_eq!(scope_of(true, false), Scope::E2e);
    }

    #[test]
    fn all_flag_selects_all_scope() {
        assert_eq!(scope_of(false, true), Scope::All);
    }

    #[test]
    fn gate_plan_runs_server_domain_then_client_host_tests() {
        let steps = plan(Scope::Gate, false);
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].args, vec!["serve", "test", "--quiet"]);
        assert_eq!(steps[1].args, vec!["test", "-p", "sapp-client", "--quiet"]);
    }

    #[test]
    fn verbose_drops_quiet_and_adds_nocapture() {
        let steps = plan(Scope::Gate, true);
        assert_eq!(steps[0].args, vec!["serve", "test", "--", "--nocapture"]);
        assert_eq!(
            steps[1].args,
            vec!["test", "-p", "sapp-client", "--", "--nocapture"]
        );
    }

    #[test]
    fn e2e_plan_is_browser_smoke_only() {
        let steps = plan(Scope::E2e, false);
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].args, vec!["serve", "test-browser"]);
    }

    #[test]
    fn all_plan_runs_gate_then_e2e() {
        let steps = plan(Scope::All, false);
        assert_eq!(steps.len(), 3);
        assert_eq!(steps[0].args, vec!["serve", "test", "--quiet"]);
        assert_eq!(steps[1].args, vec!["test", "-p", "sapp-client", "--quiet"]);
        assert_eq!(steps[2].args, vec!["serve", "test-browser"]);
    }

    #[test]
    fn preflight_fails_before_any_step() {
        let ran = RefCell::new(Vec::<String>::new());
        let result = exec_with(Scope::Gate, false, &|cmd| cmd != "just", &|s| {
            ran.borrow_mut().push(s.label.clone());
            Ok(())
        });
        assert!(result.is_err());
        assert!(ran.borrow().is_empty(), "no step before preflight passes");
        assert!(result.unwrap_err().to_string().contains("just"));
    }
}
