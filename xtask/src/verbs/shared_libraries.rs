use std::path::Path;

use anyhow::Result;

use super::check_structure;
use crate::{task, task::Step};

pub(crate) fn exec(root: &Path) -> Result<()> {
    let packages = check_structure::top_level_library_packages(root)?;
    for step in check_steps(&packages) {
        task::run(&step, root)?;
    }
    Ok(())
}

fn check_steps(packages: &[String]) -> [Step; 2] {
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
