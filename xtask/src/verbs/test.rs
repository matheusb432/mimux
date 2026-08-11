use std::path::Path;

use anyhow::{Context, Result};
use xtk_test::{OutputPath, Run, RunConfig, Test, surface};

use crate::{
    cli::TestCommand,
    task::{self, Step},
};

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

fn unit_tests() -> Result<Vec<Test>> {
    Ok(vec![
        cargo_test("workspace", [])?,
        cargo_test("client", ["-p", "mimux-client"])?,
    ])
}

fn e2e_tests(evidences: bool) -> Result<Vec<Test>> {
    let mut args = vec!["run", "--quiet", "-p", "xtask", "--", "test-browser"];
    if evidences {
        args.push("--evidences");
    }
    Ok(vec![
        Test::try_new("browser", surface::CARGO, "cargo")
            .context("defining browser test")?
            .args(args)
            .accepts_evidences(),
    ])
}

fn all_tests(evidences: bool) -> Result<Vec<Test>> {
    let mut tests = unit_tests()?;
    tests.extend(e2e_tests(evidences)?);
    Ok(tests)
}

fn cargo_test(label: &str, selection: impl IntoIterator<Item = &'static str>) -> Result<Test> {
    let mut args = vec!["test"];
    args.extend(selection);
    Ok(Test::try_new(label, surface::CARGO, "cargo")
        .with_context(|| format!("defining {label} Cargo test"))?
        .args(args)
        .verbose_arguments(["--", "--nocapture"]))
}

fn run_scope(
    scope: &str,
    tests: Vec<Test>,
    root: &Path,
    args: &crate::cli::TestArgs,
) -> Result<()> {
    let tests = tests
        .into_iter()
        .map(|test| test.current_dir(root))
        .collect::<Vec<_>>();
    Run::try_new(scope, tests)?
        .config(RunConfig::default())
        .verbose(args.verbose)
        .json(args.json)
        .output_path(OutputPath::default())
        .try_with_evidences(args.evidences)?
        .execute()?;
    Ok(())
}

pub fn exec(root: &Path, args: &crate::cli::TestArgs) -> Result<()> {
    if let Some(TestCommand::Coverage(coverage)) = &args.command {
        task::run(&test_coverage_step(&coverage.arguments_extra), root)?;
        if coverage_cleanup_is_required(&coverage.arguments_extra) {
            task::run(
                &Step::new(
                    "clean coverage artifacts",
                    "cargo",
                    ["clean", "--target-dir", "target/llvm-cov-target"],
                ),
                root,
            )?;
        }
        return Ok(());
    }

    match scope_of(args.e2e, args.all) {
        Scope::Unit => run_scope("test", unit_tests()?, root, args),
        Scope::E2e => run_scope("e2e", e2e_tests(args.evidences)?, root, args),
        Scope::All => run_scope("all", all_tests(args.evidences)?, root, args),
    }
}

fn test_coverage_step(arguments_extra: &[String]) -> Step {
    let mut arguments = vec!["llvm-cov".to_string(), "--workspace".to_string()];
    if !coverage_output_is_explicit(arguments_extra) {
        arguments.push("--quiet".to_string());
    }
    arguments.extend(arguments_extra.iter().cloned());
    Step::new("test coverage", "cargo", arguments)
}

fn coverage_cleanup_is_required(arguments: &[String]) -> bool {
    !arguments
        .iter()
        .take_while(|argument| argument.as_str() != "--")
        .any(|argument| matches!(argument.as_str(), "-h" | "--help" | "--no-report"))
}

fn coverage_output_is_explicit(arguments: &[String]) -> bool {
    arguments
        .iter()
        .take_while(|argument| argument.as_str() != "--")
        .any(|argument| {
            matches!(argument.as_str(), "--quiet" | "--verbose")
                || argument.strip_prefix('-').is_some_and(|flags| {
                    !flags.is_empty() && flags.bytes().all(|flag| matches!(flag, b'q' | b'v'))
                })
        })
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

    #[test]
    fn test_coverage_defaults_to_quiet_and_forwards_arguments() {
        assert_eq!(
            test_coverage_step(&["--show-missing-lines".to_string()]).args,
            ["llvm-cov", "--workspace", "--quiet", "--show-missing-lines"]
        );
    }

    #[test]
    fn test_coverage_preserves_explicit_output_options_before_test_arguments() {
        for option in ["-q", "-v", "-vv", "--quiet", "--verbose"] {
            assert!(coverage_output_is_explicit(&[option.to_string()]));
        }
        assert!(!coverage_output_is_explicit(&[
            "--".to_string(),
            "--verbose".to_string(),
        ]));
    }

    #[test]
    fn test_coverage_cleanup_requires_a_generated_report() {
        assert!(!coverage_cleanup_is_required(&["--help".to_string()]));
        assert!(!coverage_cleanup_is_required(&["--no-report".to_string()]));
        assert!(coverage_cleanup_is_required(&[
            "--".to_string(),
            "--help".to_string(),
        ]));
    }
}
