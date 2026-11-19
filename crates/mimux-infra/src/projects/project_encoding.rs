use anyhow::Context as _;
use mimux_models::{
    ProjectFileIgnoreMode, ProjectGroups, ProjectPauseSelector, ProjectStatus,
    ViewableFileExtension, ViewableFileExtensions,
};

/// Decodes `paused_by`, which is set exactly while the project is paused, and the
/// `unmanaged_at IS NOT NULL` flag; the timestamps themselves carry no status.
pub(super) fn decode_project_status(
    paused_by: Option<&str>,
    unmanaged: bool,
) -> anyhow::Result<ProjectStatus> {
    let paused = paused_by
        .map(ProjectPauseSelector::try_from)
        .transpose()
        .context("validating stored project pause selector")?;
    Ok(ProjectStatus::from_parts(paused, unmanaged))
}

/// Encodes a status as its `paused_by` value and whether it is unmanaged.
pub(super) fn encode_project_status(status: ProjectStatus) -> (Option<&'static str>, bool) {
    (
        status.paused_by().map(ProjectPauseSelector::as_str),
        !status.is_managed(),
    )
}

/// Replaces a project's groups with `groups`.
pub(super) async fn replace_project_groups(
    connection: &mut sqlx::SqliteConnection,
    id: &str,
    groups: &ProjectGroups,
) -> sqlx::Result<()> {
    sqlx::query!("DELETE FROM project_group WHERE project_id = ?1", id)
        .execute(&mut *connection)
        .await?;
    for group in groups.iter() {
        let group = group.as_str();
        sqlx::query!(
            "INSERT INTO project_group (project_id, group_name) VALUES (?1, ?2)",
            id,
            group
        )
        .execute(&mut *connection)
        .await?;
    }
    Ok(())
}

pub(super) fn encode_viewable_extensions(
    extensions: &ViewableFileExtensions,
) -> anyhow::Result<String> {
    let values = extensions
        .as_slice()
        .iter()
        .map(ViewableFileExtension::as_str)
        .collect::<Vec<_>>();
    serde_json::to_string(&values).context("encoding viewable file extensions")
}

pub(super) fn decode_viewable_extensions(raw: &str) -> anyhow::Result<ViewableFileExtensions> {
    let values = serde_json::from_str::<Vec<String>>(raw)
        .context("decoding stored viewable file extensions")?;
    ViewableFileExtensions::try_new(values).context("validating stored viewable file extensions")
}

pub(super) fn decode_file_ignore_mode(raw: &str) -> anyhow::Result<ProjectFileIgnoreMode> {
    ProjectFileIgnoreMode::try_from(raw).context("validating stored project file ignore mode")
}
