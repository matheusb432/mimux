use std::path::Path;

use anyhow::Result;
use xtk_test::{Run, RunConfig, Test, summary};

use crate::verbs::browser::evidence;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Scope {
    Unit,
    E2e,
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

fn unit_tests() -> Vec<Test> {
    vec![
        cargo_test("workspace", []),
        cargo_test("client", ["-p", "mimux-client"]),
    ]
}

fn e2e_tests(evidences: bool) -> Vec<Test> {
    let mut args = vec!["run", "--quiet", "-p", "xtask", "--", "test-browser"];
    if evidences {
        args.push("--evidences");
    }
    vec![Test::new("browser", "cargo").args(args).accepts_evidences()]
}

fn all_tests(evidences: bool) -> Vec<Test> {
    let mut tests = unit_tests();
    tests.extend(e2e_tests(evidences));
    tests
}

fn cargo_test(label: &str, selection: impl IntoIterator<Item = &'static str>) -> Test {
    let mut args = vec!["test"];
    args.extend(selection);
    Test::new(label, "cargo")
        .args(args)
        .verbose_arguments(["--", "--nocapture"])
        .summary_parser(summary::cargo)
}

fn run_scope(
    scope: &str,
    tests: Vec<Test>,
    root: &Path,
    args: &crate::cli::TestArgs,
    report_evidence: bool,
) -> Result<()> {
    let tests = tests
        .into_iter()
        .map(|test| test.current_dir(root))
        .collect::<Vec<_>>();
    let result = Run::new(scope, tests)
        .config(RunConfig::default())
        .verbose(args.verbose)
        .json(args.json)
        .artifacts_path(root.join(".artifacts"))
        .evidences_from_cargo_manifest(args.evidences, include_str!("../../Cargo.toml"))?
        .execute();
    if report_evidence && !args.json {
        evidence::print_report(root, args.evidences);
    }
    result?;
    Ok(())
}

pub fn exec(root: &Path, args: &crate::cli::TestArgs) -> Result<()> {
    match scope_of(args.e2e, args.all) {
        Scope::Unit => run_scope("test", unit_tests(), root, args, false),
        Scope::E2e => run_scope("e2e", e2e_tests(args.evidences), root, args, true),
        Scope::All => run_scope("all", all_tests(args.evidences), root, args, true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_flags_map_to_scopes() {
        assert_eq!(scope_of(false, false), Scope::Unit);
        assert_eq!(scope_of(true, false), Scope::E2e);
        assert_eq!(scope_of(false, true), Scope::All);
    }
}
