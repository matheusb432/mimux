use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result, bail};

use crate::{process, sqlx_cli};

const DEVELOPMENT_DATABASE: &str = ".run/dev-state/data/mimux/mimux.db";

/// A module's migration catalog and the ledger table its migrations record in; mimux-migrator
/// applies the same catalogs in this order.
pub(crate) struct Catalog {
    pub(crate) directory: &'static str,
    ledger: &'static str,
    /// Where the catalog's schema snapshot lives, beside the module's database adapters.
    pub(crate) schema_snapshot: &'static str,
    /// The table and index names the catalog owns, as a SQLite GLOB pattern.
    pub(crate) objects: Option<&'static str>,
}

pub(crate) const CATALOGS: [Catalog; 3] = [
    Catalog {
        directory: "crates/mimux-migrator/migrations",
        ledger: "_sqlx_migrations",
        schema_snapshot: "crates/mimux-infra/schema.sql",
        objects: None,
    },
    Catalog {
        directory: "crates/mimux-migrator/migrations_git",
        ledger: "_sqlx_migrations_git",
        schema_snapshot: "crates/gtl-infra/schema.sql",
        objects: Some("git_*"),
    },
    Catalog {
        directory: "crates/mimux-migrator/migrations_tasks",
        ledger: "_sqlx_migrations_tasks",
        schema_snapshot: "crates/pwf-infra/schema.sql",
        objects: Some("tasks_*"),
    },
];

pub(crate) fn development_database(root: &Path) -> PathBuf {
    root.join(DEVELOPMENT_DATABASE)
}

pub fn setup_development(root: &Path) -> Result<()> {
    let database_path = development_database(root);
    setup(root, &database_path)?;
    println!(
        "Development database migrations are current: `{}`",
        database_path.display()
    );
    Ok(())
}

pub(super) fn setup(root: &Path, database_path: &Path) -> Result<()> {
    for catalog in &CATALOGS {
        validate_migration_catalog(&root.join(catalog.directory))?;
    }
    let parent = database_path
        .parent()
        .context("database path must have a parent directory")?;
    std::fs::create_dir_all(parent)
        .with_context(|| format!("creating database directory {}", parent.display()))?;
    let parent = std::path::absolute(parent)
        .with_context(|| format!("resolving database directory {}", parent.display()))?;
    let file_name = database_path
        .file_name()
        .context("database path must have a file name")?;
    let database_url = sqlx_cli::sqlite_url(&parent.join(file_name));
    let sqlx = sqlx_cli::find()?;
    let configuration = tempfile::tempdir().context("creating the sqlx configuration directory")?;
    for catalog in &CATALOGS {
        let configuration_path = configuration
            .path()
            .join(format!("{}.toml", catalog.ledger));
        std::fs::write(&configuration_path, ledger_configuration(catalog.ledger))
            .with_context(|| format!("writing {}", configuration_path.display()))?;
        process::run_path(
            "development database migration",
            &sqlx,
            &setup_arguments(
                &root.join(catalog.directory),
                &configuration_path,
                &database_url,
            ),
        )?;
    }
    Ok(())
}

fn ledger_configuration(ledger: &str) -> String {
    format!("[migrate]\ntable-name = \"{ledger}\"\n")
}

fn validate_migration_catalog(directory: &Path) -> Result<()> {
    let mut names = std::fs::read_dir(directory)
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

/// Creates the database when it is missing and applies one catalog's pending migrations.
fn setup_arguments(directory: &Path, configuration: &Path, database_url: &str) -> Vec<OsString> {
    vec![
        OsString::from("database"),
        OsString::from("setup"),
        OsString::from("--source"),
        directory.as_os_str().to_owned(),
        OsString::from("--config"),
        configuration.as_os_str().to_owned(),
        OsString::from("--no-dotenv"),
        OsString::from("--database-url"),
        OsString::from(database_url),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_applies_each_catalog_with_its_own_ledger() {
        assert_eq!(
            setup_arguments(
                Path::new("/repo/migrations_git"),
                Path::new("/tmp/git.toml"),
                "sqlite:///tmp/mimux.db"
            ),
            [
                OsString::from("database"),
                OsString::from("setup"),
                OsString::from("--source"),
                OsString::from("/repo/migrations_git"),
                OsString::from("--config"),
                OsString::from("/tmp/git.toml"),
                OsString::from("--no-dotenv"),
                OsString::from("--database-url"),
                OsString::from("sqlite:///tmp/mimux.db"),
            ]
        );
        assert_eq!(
            ledger_configuration("_sqlx_migrations_git"),
            "[migrate]\ntable-name = \"_sqlx_migrations_git\"\n"
        );
        assert_eq!(
            CATALOGS.map(|catalog| catalog.ledger),
            [
                "_sqlx_migrations",
                "_sqlx_migrations_git",
                "_sqlx_migrations_tasks"
            ]
        );
    }

    #[test]
    fn development_database_matches_the_online_sqlx_url() {
        let cargo_configuration = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../.cargo/config.toml"
        ))
        .unwrap();

        assert!(
            cargo_configuration.contains(&format!(
                "DATABASE_URL = \"sqlite://{DEVELOPMENT_DATABASE}\""
            )),
            "the DATABASE_URL in .cargo/config.toml must name {DEVELOPMENT_DATABASE}"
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
