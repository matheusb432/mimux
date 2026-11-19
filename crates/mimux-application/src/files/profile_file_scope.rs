use anyhow::Context as _;
use mimux_models::{ProfileFileFilter, ProfileId, ProjectFileIgnoreMode, ProjectId, ProjectPath};

pub(super) struct StoredProfileFileScope {
    pub(super) file_filter: ProfileFileFilter,
    pub(super) projects: Vec<StoredProfileProject>,
}

pub(super) struct StoredProfileProject {
    pub(super) project_id: ProjectId,
    pub(super) configured_root: ProjectPath,
    pub(super) file_ignore_mode: ProjectFileIgnoreMode,
}

pub(super) async fn load(
    profile_id: ProfileId,
    connection: &mut sqlx::SqliteConnection,
) -> anyhow::Result<Option<StoredProfileFileScope>> {
    let rows = sqlx::query!(
        r#"
        SELECT
            profile.file_filter AS "file_filter!",
            project.project_id AS "project_id?",
            project.directory AS "directory?",
            project.file_ignore_mode AS "file_ignore_mode?"
        FROM profile
        LEFT JOIN profile_project
          ON profile_project.profile_id = profile.profile_id
         AND profile_project.position IS NOT NULL
        LEFT JOIN project
          ON project.project_id = profile_project.project_id
         AND project.paused_at IS NULL AND project.unmanaged_at IS NULL
        WHERE profile.profile_id = ?1
        ORDER BY profile_project.position
        "#,
        profile_id.as_ref(),
    )
    .fetch_all(connection)
    .await
    .context("reading stored profile file scope")?;
    let Some(first) = rows.first() else {
        return Ok(None);
    };
    let file_filter = first
        .file_filter
        .parse::<ProfileFileFilter>()
        .context("validating stored profile file filter")?;
    let projects = rows
        .into_iter()
        .filter_map(|row| {
            row.project_id
                .map(|project_id| (project_id, row.directory, row.file_ignore_mode))
        })
        .map(|(project_id, directory, file_ignore_mode)| {
            let directory = directory.context("active profile project has no directory")?;
            let file_ignore_mode =
                file_ignore_mode.context("active profile project has no file ignore mode")?;
            Ok(StoredProfileProject {
                project_id: ProjectId::try_new(project_id)
                    .context("validating stored project ID")?,
                configured_root: ProjectPath::try_new(directory.into())
                    .context("validating stored project directory")?,
                file_ignore_mode: ProjectFileIgnoreMode::try_from(file_ignore_mode.as_str())
                    .context("validating stored project file ignore mode")?,
            })
        })
        .collect::<anyhow::Result<_>>()?;

    Ok(Some(StoredProfileFileScope {
        file_filter,
        projects,
    }))
}
