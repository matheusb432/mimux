//! `xtask test` -- the test matrix, run through the captured gate: tests only
//! (static checks live in `xtask check`), full output in the log file, a
//! summary table plus `RESULT` line on stdout. `--e2e` runs browser smokes
//! only, `--all` runs both scopes, `--verbose` streams live.

use std::path::Path;

use anyhow::Result;

use crate::{
    gate::{self, Job, Kind},
    task::Step,
    verbs::browser::evidence,
};

/// Which slice of the suite to run, derived from `--e2e`/`--all` (clap
/// enforces they cannot both be set).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Scope {
    /// Workspace host tests plus the client host tests excluded from
    /// `default-members`.
    Unit,
    /// Browser smokes only.
    E2e,
    /// `Unit` followed by `E2e`.
    All,
}

pub(crate) fn scope_of(e2e: bool, all: bool) -> Scope {
    if e2e {
        Scope::E2e
    } else if all {
        Scope::All
    } else {
        Scope::Unit
    }
}

/// The unit plan: workspace tests (default members), then the client host
/// tests `default-members` excludes (pure: no I/O).
fn unit_plan(verbose: bool) -> Vec<(Step, Kind)> {
    vec![
        (cargo_test_step("workspace", [], verbose), Kind::Cargo),
        (
            cargo_test_step("client", ["-p", "sapp-client"], verbose),
            Kind::Cargo,
        ),
    ]
}

/// The e2e plan: browser smokes via this binary's `test-browser` verb, which
/// owns the browser install-and-retry logic (pure: no I/O).
fn e2e_plan(evidences: bool) -> Vec<(Step, Kind)> {
    let mut args = vec!["run", "--quiet", "-p", "xtask", "--", "test-browser"];
    if evidences {
        args.push("--evidences");
    }
    vec![(Step::new("browser", "cargo", args), Kind::Plain)]
}

fn all_plan(verbose: bool, evidences: bool) -> Vec<(Step, Kind)> {
    let mut plan = unit_plan(verbose);
    plan.extend(e2e_plan(evidences));
    plan
}

fn cargo_test_step(
    label: &str,
    selection: impl IntoIterator<Item = &'static str>,
    verbose: bool,
) -> Step {
    let mut args = vec!["test"];
    args.extend(selection);
    if verbose {
        args.extend(["--", "--nocapture"]);
    }
    Step::new(label, "cargo", args)
}

fn run_gate(scope: &str, plan: Vec<(Step, Kind)>, verbose: bool, root: &Path) -> Result<()> {
    let jobs: Vec<Job> = plan
        .into_iter()
        .map(|(step, kind)| Job::new(step, kind))
        .collect();
    gate::run(scope, &jobs, verbose, root)
}

/// Runs the e2e gate and says where the run's evidence landed.
///
/// The gate captures the child's output into the log, so the child's own
/// report never reaches the terminal; this one does.
fn run_with_e2e_report(
    scope: &str,
    plan: Vec<(Step, Kind)>,
    root: &Path,
    args: &crate::cli::TestArgs,
) -> Result<()> {
    let gate = run_gate(scope, plan, args.verbose, root);
    evidence::print_report(root, args.evidences);
    gate
}

pub fn exec(root: &Path, args: &crate::cli::TestArgs) -> Result<()> {
    let verbose = args.verbose;
    match scope_of(args.e2e, args.all) {
        Scope::Unit => run_gate("test", unit_plan(verbose), verbose, root),
        Scope::E2e => run_with_e2e_report("e2e", e2e_plan(args.evidences), root, args),
        Scope::All => run_with_e2e_report("all", all_plan(verbose, args.evidences), root, args),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args_of(step: &Step) -> Vec<&str> {
        step.args.iter().map(String::as_str).collect()
    }

    #[test]
    fn scope_flags_map_to_scopes() {
        assert_eq!(scope_of(false, false), Scope::Unit);
        assert_eq!(scope_of(true, false), Scope::E2e);
        assert_eq!(scope_of(false, true), Scope::All);
    }

    #[test]
    fn unit_plan_runs_workspace_then_client_host_tests() {
        let plan = unit_plan(false);
        assert_eq!(plan.len(), 2);
        assert_eq!(plan[0].0.label, "workspace");
        assert_eq!(args_of(&plan[0].0), ["test"]);
        assert!(matches!(plan[0].1, Kind::Cargo));
        assert_eq!(plan[1].0.label, "client");
        assert_eq!(args_of(&plan[1].0), ["test", "-p", "sapp-client"]);
    }

    #[test]
    fn verbose_disables_test_capture() {
        let plan = unit_plan(true);
        assert_eq!(args_of(&plan[0].0), ["test", "--", "--nocapture"]);
        assert_eq!(
            args_of(&plan[1].0),
            ["test", "-p", "sapp-client", "--", "--nocapture"]
        );
    }

    #[test]
    fn e2e_plan_reenters_the_browser_verb() {
        let plan = e2e_plan(false);
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].0.label, "browser");
        assert_eq!(
            args_of(&plan[0].0),
            ["run", "--quiet", "-p", "xtask", "--", "test-browser"]
        );
        assert!(matches!(plan[0].1, Kind::Plain));
    }

    #[test]
    fn e2e_plan_forwards_the_evidence_flag() {
        assert_eq!(
            args_of(&e2e_plan(true)[0].0),
            [
                "run",
                "--quiet",
                "-p",
                "xtask",
                "--",
                "test-browser",
                "--evidences"
            ]
        );
    }

    #[test]
    fn all_plan_combines_unit_and_e2e_jobs_under_one_gate() {
        let plan = all_plan(false, false);
        let labels = plan
            .iter()
            .map(|(step, _)| step.label.as_str())
            .collect::<Vec<_>>();

        assert_eq!(labels, ["workspace", "client", "browser"]);
    }
}
