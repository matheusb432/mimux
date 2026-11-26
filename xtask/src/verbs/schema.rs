use std::{ffi::OsString, path::Path};

use anyhow::{Context as _, Result, bail};

use super::database::{self, CATALOGS, Catalog};
use crate::process;

/// Selects the schema objects of one catalog, leaving out SQLite's own and every ledger.
fn schema_query(catalog: &Catalog) -> String {
    let owned = match catalog.objects {
        Some(pattern) => format!("name GLOB '{pattern}'"),
        None => CATALOGS
            .iter()
            .filter_map(|other| other.objects)
            .map(|pattern| format!("name NOT GLOB '{pattern}'"))
            .collect::<Vec<_>>()
            .join(" AND "),
    };
    format!(
        "
SELECT trim(sql) || ';'
FROM sqlite_schema
WHERE sql IS NOT NULL
  AND name NOT GLOB '_sqlx_migrations*'
  AND name NOT LIKE 'sqlite_%'
  AND {owned}
ORDER BY
    CASE type
        WHEN 'table' THEN 0
        WHEN 'index' THEN 1
        WHEN 'trigger' THEN 2
        WHEN 'view' THEN 3
        ELSE 4
    END,
    name
"
    )
}

pub fn exec(root: &Path, check: bool) -> Result<()> {
    let database_directory = tempfile::tempdir()?;
    let database_path = database_directory
        .path()
        .canonicalize()
        .context("resolving schema database directory")?
        .join("schema.db");
    database::setup(root, &database_path)?;
    let mut stale = Vec::new();
    for catalog in &CATALOGS {
        let generated = generate(&database_path, catalog)?;
        let snapshot_path = root.join(catalog.schema_snapshot);
        if check {
            let current = std::fs::read_to_string(&snapshot_path)
                .with_context(|| format!("reading schema snapshot {}", snapshot_path.display()))?;
            if current != generated {
                stale.push(snapshot_path.display().to_string());
            }
            continue;
        }
        std::fs::write(&snapshot_path, generated)
            .with_context(|| format!("writing schema snapshot {}", snapshot_path.display()))?;
        println!("Updated schema snapshot: {}", snapshot_path.display());
    }
    if !stale.is_empty() {
        bail!(
            "schema snapshots are stale: {}\nrun `just infra schema`",
            stale.join(", ")
        );
    }
    if check {
        println!("OK: schema snapshots match the migration catalogs");
    }
    Ok(())
}

fn generate(database_path: &Path, catalog: &Catalog) -> Result<String> {
    let output = process::output_path(
        "SQLite schema extraction",
        Path::new("sqlite3"),
        &schema_arguments(database_path, &schema_query(catalog)),
    )?;
    if !output.status.success() {
        let diagnostic = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        bail!("SQLite schema extraction failed: {diagnostic}");
    }
    let snapshot = String::from_utf8(output.stdout).context("schema snapshot is not UTF-8")?;
    Ok(format!("{}\n", snapshot.trim_end()))
}

fn schema_arguments(database_path: &Path, query: &str) -> Vec<OsString> {
    vec![
        OsString::from("-batch"),
        OsString::from("-noheader"),
        OsString::from("-readonly"),
        OsString::from("-newline"),
        OsString::from("\n\n"),
        database_path.as_os_str().to_owned(),
        OsString::from(query),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_catalog_extracts_its_own_objects_without_ledgers() {
        let [core, git, tasks] = &CATALOGS;
        let core_query = schema_query(core);
        let git_query = schema_query(git);
        let tasks_query = schema_query(tasks);

        for query in [&core_query, &git_query, &tasks_query] {
            assert!(query.contains("name NOT GLOB '_sqlx_migrations*'"));
            assert!(query.contains("name NOT LIKE 'sqlite_%'"));
            assert!(query.contains("CASE type"));
        }
        assert!(core_query.contains("name NOT GLOB 'git_*'"));
        assert!(git_query.contains("AND name GLOB 'git_*'"));
        assert!(core_query.contains("name NOT GLOB 'tasks_*'"));
        assert!(tasks_query.contains("AND name GLOB 'tasks_*'"));
    }
}
