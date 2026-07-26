//! `xtask check` -- the read-only aggregate static gate: every formatter in
//! check mode, clippy `-D warnings`, the structure and `SQLx` cache checks,
//! the ast-grep scan, and native ast-grep rule tests when the repo carries
//! `sgconfig.yml`. It does not run the product test matrix or mutate the
//! repository; the product test matrix stays in `xtask test`.

use std::path::Path;

use anyhow::Result;

use super::{ast_grep, check_structure, format, lint};
use crate::{process, task, task::Step};

pub fn exec(root: &Path) -> Result<()> {
    let shared_library_packages = check_structure::top_level_library_packages(root)?;
    task::check_all(
        &steps(
            format::check_steps(root)?,
            ast_grep::check_steps(root),
            &shared_library_packages,
        ),
        root,
        "run `just fix` / `just fmt`",
    )?;
    process::result("check", "PASS");
    Ok(())
}

/// Append the non-formatting read-only checks (pure: no I/O). The structure
/// and `SQLx` checks re-enter this binary; it is already built when they run.
fn steps(
    mut formatting: Vec<Step>,
    ast_grep: Vec<Step>,
    shared_library_packages: &[String],
) -> Vec<Step> {
    formatting.push(lint::check_step());
    formatting.push(Step::new(
        "check-structure",
        "cargo",
        ["run", "--quiet", "-p", "xtask", "--", "check-structure"],
    ));
    formatting.extend(shared_library_check_steps(shared_library_packages));
    formatting.push(Step::new(
        "sqlx-prepare-check",
        "cargo",
        ["run", "--quiet", "-p", "xtask", "--", "prepare", "--check"],
    ));
    formatting.extend(ast_grep);
    formatting
}

fn shared_library_check_steps(packages: &[String]) -> [Step; 2] {
    let package_arguments = packages
        .iter()
        .flat_map(|package| ["--package".to_string(), package.clone()])
        .collect::<Vec<_>>();
    let mut native_arguments = vec!["check".to_string(), "--lib".to_string()];
    native_arguments.extend(package_arguments.clone());
    let mut wasm_arguments = vec![
        "check".to_string(),
        "--lib".to_string(),
        "--target".to_string(),
        "wasm32-unknown-unknown".to_string(),
    ];
    wasm_arguments.extend(package_arguments);

    [
        Step::new("check-shared-libraries-native", "cargo", native_arguments),
        Step::new("check-shared-libraries-wasm", "cargo", wasm_arguments),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aggregate_appends_native_wasm_sqlx_and_ast_grep_steps() {
        let formatting = vec![Step::new("rustfmt", "cargo", ["fmt"])];
        let steps = steps(
            formatting,
            vec![
                Step::new("check-ast-grep-rules", "ast-grep", ["scan"]),
                Step::new(
                    "test-ast-grep-rules",
                    "ast-grep",
                    ["test", "--test-dir", "rule-tests", "--skip-snapshot-tests"],
                ),
            ],
            &["models".into(), "wire".into()],
        );
        let labels: Vec<&str> = steps.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "rustfmt",
                "clippy",
                "check-structure",
                "check-shared-libraries-native",
                "check-shared-libraries-wasm",
                "sqlx-prepare-check",
                "check-ast-grep-rules",
                "test-ast-grep-rules",
            ]
        );
        assert_eq!(
            steps[3].args,
            ["check", "--lib", "--package", "models", "--package", "wire"]
        );
        assert_eq!(
            steps[4].args,
            [
                "check",
                "--lib",
                "--target",
                "wasm32-unknown-unknown",
                "--package",
                "models",
                "--package",
                "wire"
            ]
        );
    }

    #[test]
    fn ast_grep_step_omitted_without_config() {
        let steps = steps(vec![], vec![], &["models".into(), "wire".into()]);
        let labels: Vec<&str> = steps.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "clippy",
                "check-structure",
                "check-shared-libraries-native",
                "check-shared-libraries-wasm",
                "sqlx-prepare-check"
            ]
        );
    }
}
