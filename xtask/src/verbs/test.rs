use std::path::Path;

use anyhow::{Context, Result, bail};
use xtk_test::{OutputPath, Run, Test, TestCountDiscovery, surface};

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

impl Scope {
    const fn name(self) -> &'static str {
        match self {
            Self::Unit => "test",
            Self::E2e => "e2e",
            Self::All => "all",
        }
    }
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

fn unit_tests(cargo_arguments: &[String]) -> Result<Vec<Test>> {
    let emits_summary = cargo_test_emits_summary(cargo_arguments);
    let test = Test::try_new(
        "workspace",
        if emits_summary {
            surface::CARGO
        } else {
            surface::OPAQUE
        },
        "cargo",
    )
    .context("defining workspace Cargo test")?
    .args(cargo_test_arguments(cargo_arguments));
    let test = if emits_summary {
        test.test_count_discovery(TestCountDiscovery::CARGO_TEST_HARNESS)
            .verbose_arguments(["--", "--nocapture"])
    } else {
        test
    };
    Ok(vec![test])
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
            .test_count_discovery(TestCountDiscovery::CARGO_TEST_HARNESS)
            .accepts_evidences(),
    ])
}

fn selected_tests(scope: Scope, cargo_arguments: &[String], evidences: bool) -> Result<Vec<Test>> {
    match scope {
        Scope::Unit => unit_tests(cargo_arguments),
        Scope::E2e if cargo_arguments.is_empty() => e2e_tests(evidences),
        Scope::E2e => bail!("focused Cargo arguments are not supported with --e2e"),
        Scope::All => {
            let mut tests = unit_tests(cargo_arguments)?;
            tests.extend(e2e_tests(evidences)?);
            Ok(tests)
        }
    }
}

fn run_tests(
    scope: Scope,
    cargo_arguments: &[String],
    root: &Path,
    evidences: bool,
    verbose: bool,
    json: bool,
) -> Result<()> {
    let tests = selected_tests(scope, cargo_arguments, evidences)?
        .into_iter()
        .map(|test| test.current_dir(root))
        .collect::<Vec<_>>();
    Run::try_new(scope.name(), tests)?
        .verbose(verbose)
        .json(json)
        .output_path(OutputPath::default())
        .try_with_evidences(evidences)?
        .execute()?;
    Ok(())
}

pub(crate) fn exec_all(root: &Path) -> Result<()> {
    run_tests(Scope::All, &[], root, false, false, false)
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

    run_tests(
        scope_of(args.e2e, args.all),
        &args.cargo_arguments,
        root,
        args.evidences,
        args.verbose,
        args.json,
    )
}

fn test_coverage_step(arguments_extra: &[String]) -> Step {
    let mut arguments = vec!["llvm-cov".to_string()];
    if !cargo_package_scope_is_explicit(arguments_extra) {
        arguments.push("--workspace".to_string());
    }
    if !coverage_output_is_explicit(arguments_extra) {
        arguments.push("--quiet".to_string());
    }
    arguments.extend(arguments_extra.iter().cloned());
    Step::new("test coverage", "cargo", arguments)
}

fn cargo_test_arguments(arguments_extra: &[String]) -> Vec<String> {
    let mut arguments = vec!["test".to_string()];
    if !cargo_package_scope_is_explicit(arguments_extra) {
        arguments.extend(
            ["--workspace", "--exclude", "mimux-e2e"]
                .into_iter()
                .map(str::to_string),
        );
    }
    arguments.extend(arguments_extra.iter().cloned());
    arguments
}

fn cargo_package_scope_is_explicit(arguments: &[String]) -> bool {
    arguments
        .iter()
        .take_while(|argument| argument.as_str() != "--")
        .any(|argument| {
            matches!(
                argument.as_str(),
                "-p" | "--package" | "--workspace" | "--all" | "--manifest-path"
            ) || argument.starts_with("-p=")
                || argument.starts_with("--package=")
                || argument.starts_with("--manifest-path=")
        })
}

fn cargo_test_emits_summary(arguments: &[String]) -> bool {
    !arguments.iter().any(|argument| {
        matches!(
            argument.as_str(),
            "-h" | "--help" | "--list" | "--no-run" | "--version"
        )
    })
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
    fn cargo_test_defaults_to_non_e2e_workspace_members() {
        assert_eq!(
            cargo_test_arguments(&["--no-run".to_string()]),
            ["test", "--workspace", "--exclude", "mimux-e2e", "--no-run"]
        );
    }

    #[test]
    fn cargo_test_preserves_an_explicit_package_scope() {
        assert_eq!(
            cargo_test_arguments(&[
                "-p".to_string(),
                "xtask".to_string(),
                "--no-run".to_string()
            ]),
            ["test", "-p", "xtask", "--no-run"]
        );
    }

    #[test]
    fn cargo_test_execution_only_modes_do_not_require_a_summary() {
        for argument in ["--help", "--list", "--no-run", "--version"] {
            assert!(!cargo_test_emits_summary(&[argument.to_string()]));
        }
        assert!(cargo_test_emits_summary(&["selected_test".to_string()]));
    }

    #[test]
    fn all_scope_combines_focused_host_and_browser_tests() {
        assert_eq!(
            selected_tests(Scope::All, &["-p=xtask".to_string()], false)
                .unwrap()
                .len(),
            2
        );
        assert!(selected_tests(Scope::E2e, &["-p=xtask".to_string()], false).is_err());
    }

    #[test]
    fn test_coverage_defaults_to_workspace_and_quiet() {
        assert_eq!(
            test_coverage_step(&["--show-missing-lines".to_string()]).args,
            ["llvm-cov", "--workspace", "--quiet", "--show-missing-lines"]
        );
    }

    #[test]
    fn test_coverage_preserves_an_explicit_package_scope() {
        assert_eq!(
            test_coverage_step(&["--package=xtask".to_string()]).args,
            ["llvm-cov", "--quiet", "--package=xtask"]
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
