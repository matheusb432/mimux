use std::path::Path;

use anyhow::Result;

use crate::{
    sqlx_cli,
    task::{self, Step},
};

pub fn exec(root: &Path, check: bool) -> Result<()> {
    let sqlx = sqlx_cli::ensure(root)?;

    let database_dir = tempfile::tempdir()?;
    let database_path = database_dir.path().canonicalize()?.join("prepare.db");
    let database_url = format!("sqlite://{}", database_path.display());

    task::run(
        &Step {
            label: "create preparation database".into(),
            program: sqlx.clone(),
            args: database_setup_arguments()
                .into_iter()
                .map(str::to_owned)
                .collect(),
            env_overrides: query_environment(&database_url),
        },
        root,
    )?;
    task::run(
        &Step {
            label: "prepare checked SQLx queries".into(),
            program: sqlx,
            args: prepare_arguments(check)
                .into_iter()
                .map(str::to_owned)
                .collect(),
            env_overrides: query_environment(&database_url),
        },
        root,
    )
}

fn prepare_arguments(check: bool) -> Vec<&'static str> {
    let mut arguments = vec!["prepare"];
    if check {
        arguments.push("--check");
    }
    arguments.extend([
        "--workspace",
        "--no-dotenv",
        "--",
        "--package",
        "mimux-application",
    ]);
    arguments
}

fn database_setup_arguments() -> [&'static str; 4] {
    [
        "database",
        "setup",
        "--source",
        "crates/backend/mimux-infra/migrations",
    ]
}

fn query_environment(database_url: &str) -> Vec<(&'static str, String)> {
    vec![
        ("SQLX_OFFLINE", "false".to_owned()),
        ("DATABASE_URL", database_url.to_owned()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn database_setup_uses_backend_migrations() {
        assert_eq!(
            database_setup_arguments(),
            [
                "database",
                "setup",
                "--source",
                "crates/backend/mimux-infra/migrations",
            ]
        );
    }

    #[test]
    fn prepare_check_changes_only_the_sqlx_check_flag() {
        assert_eq!(
            prepare_arguments(false),
            [
                "prepare",
                "--workspace",
                "--no-dotenv",
                "--",
                "--package",
                "mimux-application",
            ]
        );
        assert_eq!(
            prepare_arguments(true),
            [
                "prepare",
                "--check",
                "--workspace",
                "--no-dotenv",
                "--",
                "--package",
                "mimux-application",
            ]
        );
    }
}
