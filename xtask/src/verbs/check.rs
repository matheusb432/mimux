use std::path::Path;

use anyhow::Result;

use super::{ast_grep, check_structure, format, lint};
use crate::{task, task::Step};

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
    Ok(())
}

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
