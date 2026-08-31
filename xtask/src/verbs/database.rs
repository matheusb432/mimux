use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result, bail};

use crate::{process, sqlx_cli};

const DEVELOPMENT_DATABASE: &str = ".run/dev-state/data/mimux/mimux.db";

pub fn setup_development(root: &Path) -> Result<()> {
    let database_path = root.join(DEVELOPMENT_DATABASE);
    setup(root, &database_path)?;
    println!(
        "Development database migrations are current: `{}`",
        database_path.display()
    );
    Ok(())
}

pub fn migrate_application() -> Result<()> {
    let database_path = mimux_infra::db::database_path()?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("building the database migration runtime")?;
    runtime.block_on(async {
        let pool = mimux_infra::db::build_migration_pool(&database_path).await?;
        mimux_infra::db::migrate_database(&database_path, &pool).await?;
        mimux_infra::db::check_database_ready(&pool).await?;
        pool.close().await;
        Ok::<_, anyhow::Error>(())
    })?;
    println!(
        "Application database migrations are current: `{}`",
        database_path.display()
    );
    Ok(())
}

pub(super) fn setup(root: &Path, database_path: &Path) -> Result<()> {
    validate_migration_catalog(root)?;
    let parent = database_path
        .parent()
        .context("database path must have a parent directory")?;
    std::fs::create_dir_all(parent)
        .with_context(|| format!("creating database directory {}", parent.display()))?;
    let parent = parent
        .canonicalize()
        .with_context(|| format!("resolving database directory {}", parent.display()))?;
    let file_name = database_path
        .file_name()
        .context("database path must have a file name")?;
    let database_path = parent.join(file_name);
    let database_url = format!("sqlite://{}", database_path.display());
    let sqlx = sqlx_cli::ensure(root)?;
    process::run_path(
        "development database migration",
        &sqlx,
        &setup_arguments(root, &database_url),
    )
}

fn migration_directory(root: &Path) -> PathBuf {
    root.join("crates/mimux-migrator/migrations")
}

fn validate_migration_catalog(root: &Path) -> Result<()> {
    let directory = migration_directory(root);
    let mut names = std::fs::read_dir(&directory)
        .with_context(|| format!("reading migration catalog {}", directory.display()))?
        .filter_map(|entry| match entry {
            Ok(entry)
                if entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension == "sql") =>
            {
                Some(
                    entry
                        .file_name()
                        .into_string()
                        .map_err(|_| anyhow::anyhow!("migration file name is not UTF-8")),
                )
            }
            Ok(_) => None,
            Err(error) => Some(Err(error.into())),
        })
        .collect::<Result<Vec<_>>>()?;
    names.sort();
    validate_migration_names(&names)
}

fn validate_migration_names(names: &[String]) -> Result<()> {
    for (index, name) in names.iter().enumerate() {
        let expected_prefix = format!("{:04}_", index + 1);
        if !name.starts_with(&expected_prefix) {
            bail!(
                "migration catalog must use gapless sequential versions: expected `{expected_prefix}*.sql`, found `{name}`"
            );
        }
    }
    Ok(())
}

fn setup_arguments(root: &Path, database_url: &str) -> Vec<OsString> {
    vec![
        OsString::from("database"),
        OsString::from("setup"),
        OsString::from("--source"),
        migration_directory(root).into_os_string(),
        OsString::from("--no-dotenv"),
        OsString::from("--database-url"),
        OsString::from(database_url),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_uses_the_canonical_migration_catalog() {
        assert_eq!(
            setup_arguments(Path::new("/repo"), "sqlite:///tmp/mimux.db"),
            [
                OsString::from("database"),
                OsString::from("setup"),
                OsString::from("--source"),
                OsString::from("/repo/crates/mimux-migrator/migrations"),
                OsString::from("--no-dotenv"),
                OsString::from("--database-url"),
                OsString::from("sqlite:///tmp/mimux.db"),
            ]
        );
    }

    #[test]
    fn development_database_matches_the_online_sqlx_url() {
        assert_eq!(
            PathBuf::from(DEVELOPMENT_DATABASE),
            Path::new(".run/dev-state/data/mimux/mimux.db")
        );
    }

    #[test]
    fn migration_names_must_be_gapless_sequential_versions() {
        assert!(
            validate_migration_names(&[
                "0001_initial.sql".to_owned(),
                "0002_add_project.sql".to_owned(),
            ])
            .is_ok()
        );

        let error = validate_migration_names(&[
            "0001_initial.sql".to_owned(),
            "20260824000000_add_project.sql".to_owned(),
        ])
        .unwrap_err()
        .to_string();
        assert!(error.contains("expected `0002_*.sql`"), "got: {error}");
    }
}
