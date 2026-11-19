//! The settings the git module keeps for each project beside core's catalogue entry, and how they
//! reach gtl's settings model: push-all exclusions by project title and tag patterns by checkout
//! directory name, as the push and tag operations look them up.

use std::{collections::BTreeMap, path::Path, sync::Arc};

use anyhow::Context as _;
use gtl_models::{
    paths::ProjectName,
    projects::catalogue::Project,
    settings::{PushAllExclusions, UserSettings},
    tags::{TagPatternName, TagPatternSet, TagTemplate},
};
use sqlx::SqliteConnection;

use super::catalogue::{ProjectCatalogueError, git_projects};
use crate::ports::{ProjectCatalogue, UserSettingsLoadError, UserSettingsReader};

/// One `[[projects]]` entry of gtl's config.toml, which named a project by its checkout
/// directory's name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigProjectSettings {
    pub name: ProjectName,
    pub excluded_from_push_all: bool,
    pub tag_patterns: Option<TagPatternSet>,
}

/// The per-project settings that gtl's settings model reads by project name.
#[derive(Clone, Debug, Default)]
pub struct ProjectSettingsOverlay {
    push_all_exclusions: PushAllExclusions,
    tag_patterns: BTreeMap<ProjectName, TagPatternSet>,
}

impl ProjectSettingsOverlay {
    /// `settings` with these push-all exclusions and project tag patterns.
    #[must_use]
    pub fn apply(&self, settings: UserSettings) -> UserSettings {
        let tag_patterns = settings
            .tag_patterns()
            .clone()
            .with_projects(self.tag_patterns.clone());
        settings
            .with_push_all_exclusions(self.push_all_exclusions.clone())
            .with_tag_patterns(tag_patterns)
    }
}

/// Reads every git project's push-all exclusion and tag patterns.
pub async fn load_overlay(
    catalogue: &dyn ProjectCatalogue,
    connection: &mut SqliteConnection,
) -> Result<ProjectSettingsOverlay, ProjectCatalogueError> {
    let projects = git_projects(catalogue, connection).await?;
    let rows = sqlx::query!(
        r#"SELECT project_id AS "project_id!", excluded_from_push_all AS "excluded!: bool",
            tag_patterns_json
        FROM git_project_settings
        WHERE excluded_from_push_all = 1 OR tag_patterns_json IS NOT NULL"#
    )
    .fetch_all(&mut *connection)
    .await?;
    let mut excluded = Vec::new();
    let mut tag_patterns = BTreeMap::new();
    for row in rows {
        let Some(project) = projects
            .iter()
            .find(|project| project.id.as_ref() == row.project_id)
        else {
            continue;
        };
        if row.excluded {
            excluded.push(
                ProjectName::try_new(project.metadata.title.to_string())
                    .map_err(|error| ProjectCatalogueError::InvalidData(error.into()))?,
            );
        }
        if let Some(json) = row.tag_patterns_json {
            let patterns =
                decode_tag_patterns(&json).map_err(ProjectCatalogueError::InvalidData)?;
            tag_patterns.insert(checkout_name(project), patterns);
        }
    }
    Ok(ProjectSettingsOverlay {
        push_all_exclusions: PushAllExclusions::new(excluded),
        tag_patterns,
    })
}

fn checkout_name(project: &Project) -> ProjectName {
    directory_name(project.metadata.source.as_ref())
}

pub(super) fn directory_name(directory: &str) -> ProjectName {
    Path::new(directory)
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| ProjectName::try_new(name.to_owned()).ok())
        .unwrap_or_default()
}

/// A settings reader that applies the git projects' settings to the user's.
#[derive(Clone)]
pub struct ProjectSettingsReader<R> {
    user_settings: R,
    overlay: Arc<ProjectSettingsOverlay>,
}

impl<R> ProjectSettingsReader<R> {
    pub fn new(user_settings: R, overlay: ProjectSettingsOverlay) -> Self {
        Self {
            user_settings,
            overlay: Arc::new(overlay),
        }
    }
}

impl<R: UserSettingsReader> UserSettingsReader for ProjectSettingsReader<R> {
    fn load(&self) -> Result<UserSettings, UserSettingsLoadError> {
        Ok(self.overlay.apply(self.user_settings.load()?))
    }
}

/// Encodes tag patterns as `git_project_settings.tag_patterns_json` holds them.
#[must_use]
pub fn encode_tag_patterns(patterns: &TagPatternSet) -> String {
    let templates: serde_json::Map<String, serde_json::Value> = patterns
        .patterns()
        .map(|(name, template)| (name.to_string(), template.to_string().into()))
        .collect();
    serde_json::json!({
        "default": patterns.default_name().map(ToString::to_string),
        "patterns": templates,
    })
    .to_string()
}

/// Decodes tag patterns as `git_project_settings.tag_patterns_json` holds them.
pub fn decode_tag_patterns(json: &str) -> anyhow::Result<TagPatternSet> {
    #[derive(serde::Deserialize)]
    struct Document {
        default: Option<String>,
        patterns: BTreeMap<String, String>,
    }
    let document: Document = serde_json::from_str(json).context("reading stored tag patterns")?;
    let patterns = document
        .patterns
        .into_iter()
        .map(|(name, template)| {
            Ok((
                TagPatternName::try_new(name)?,
                template.parse::<TagTemplate>()?,
            ))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let default = document.default.map(TagPatternName::try_new).transpose()?;
    Ok(TagPatternSet::try_new(patterns, default)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_patterns_survive_their_stored_form() {
        let patterns = TagPatternSet::try_new(
            [
                (
                    TagPatternName::try_new("release".to_owned()).unwrap(),
                    "v{major}.{minor}.{patch}".parse::<TagTemplate>().unwrap(),
                ),
                (
                    TagPatternName::try_new("nightly".to_owned()).unwrap(),
                    "nightly-{major}.{minor}.{patch}"
                        .parse::<TagTemplate>()
                        .unwrap(),
                ),
            ],
            Some(TagPatternName::try_new("release".to_owned()).unwrap()),
        )
        .unwrap();

        assert_eq!(
            decode_tag_patterns(&encode_tag_patterns(&patterns)).unwrap(),
            patterns
        );
    }
}
