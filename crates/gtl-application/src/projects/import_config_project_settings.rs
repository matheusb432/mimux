//! Moves the `[[projects]]` entries of gtl's config.toml into the git module's project settings.

use gtl_models::paths::ProjectName;
use sqlx::{Connection as _, SqliteConnection};

use super::{
    catalogue::{ProjectCatalogueError, git_projects},
    project_settings::{ConfigProjectSettings, directory_name, encode_tag_patterns},
};
use crate::ports::ProjectCatalogue;

/// What moving config.toml's `[[projects]]` entries into the settings table did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportConfigProjectSettingsOk {
    /// An earlier start moved them.
    AlreadyImported,
    /// The entries whose name matched a git project's checkout directory or title now live in
    /// its settings.
    Imported {
        matched: usize,
        unmatched: Vec<ProjectName>,
    },
}

/// Moves `entries` into the settings of the git projects whose checkout directory name, or
/// title, they name, once: a later call finds the import recorded and changes nothing. Projects
/// core has yet to register are matched through their legacy rows.
#[cqrsy::command]
pub async fn execute(
    entries: &[ConfigProjectSettings],
    catalogue: &dyn ProjectCatalogue,
    connection: &mut SqliteConnection,
) -> Result<ImportConfigProjectSettingsOk, ProjectCatalogueError> {
    let projects = git_projects(catalogue, connection).await?;
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    let imported = sqlx::query_scalar!(
        r#"SELECT EXISTS(SELECT 1 FROM git_project_settings_config_imports) AS "imported!: bool""#
    )
    .fetch_one(&mut *transaction)
    .await?;
    if imported {
        return Ok(ImportConfigProjectSettingsOk::AlreadyImported);
    }
    let mut directories: Vec<(String, String, String)> = projects
        .iter()
        .map(|project| {
            (
                project.id.to_string(),
                project.metadata.title.to_string(),
                project.metadata.source.to_string(),
            )
        })
        .collect();
    for legacy in sqlx::query!(
        r#"SELECT id AS "id!", title, source_value FROM git_legacy_projects
        WHERE id IN (SELECT project_id FROM git_project_settings)"#
    )
    .fetch_all(&mut *transaction)
    .await?
    {
        if !directories.iter().any(|(id, _, _)| *id == legacy.id) {
            directories.push((legacy.id, legacy.title, legacy.source_value));
        }
    }
    let mut matched = 0;
    let mut unmatched = Vec::new();
    for entry in entries {
        let ids: Vec<&str> = directories
            .iter()
            .filter(|(_, title, directory)| {
                directory_name(directory) == entry.name || title.as_str() == entry.name.as_str()
            })
            .map(|(id, _, _)| id.as_str())
            .collect();
        if ids.is_empty() {
            unmatched.push(entry.name.clone());
            continue;
        }
        let tag_patterns = entry.tag_patterns.as_ref().map(encode_tag_patterns);
        for id in ids {
            sqlx::query!(
                "UPDATE git_project_settings
                SET excluded_from_push_all = ?2, tag_patterns_json = coalesce(?3, tag_patterns_json)
                WHERE project_id = ?1",
                id,
                entry.excluded_from_push_all,
                tag_patterns,
            )
            .execute(&mut *transaction)
            .await?;
        }
        matched += 1;
    }
    let recorded = i64::try_from(entries.len()).unwrap_or(i64::MAX);
    sqlx::query!(
        "INSERT INTO git_project_settings_config_imports (entries) VALUES (?1)",
        recorded
    )
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(ImportConfigProjectSettingsOk::Imported { matched, unmatched })
}
