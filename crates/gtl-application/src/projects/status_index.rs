use gtl_models::{
    projects::catalogue::Project,
    repository::status::{RepositoryStatus, StatusChanges, StatusHead, StatusUpstream},
};
use gtl_wire::viewer::projects::{
    ViewerProject, ViewerProjectBranchComparison, ViewerProjectStatus,
};
use sqlx::SqliteConnection;

/// Records `project`'s status read, unless `catalogue` moved the project or its settings changed
/// its comparison branch since the read.
pub async fn record(
    project: &ViewerProject,
    status: Option<&ViewerProjectStatus>,
    catalogue: &[Project],
    connection: &mut SqliteConnection,
) -> anyhow::Result<()> {
    let Some(source) = catalogue
        .iter()
        .find(|held| held.id == project.id)
        .map(|held| held.metadata.source.to_string())
    else {
        return Ok(());
    };
    let current =
        super::list_viewer_projects::get_project(&project.id, catalogue, connection).await?;
    if !current.is_some_and(|current| {
        current.path == project.path && current.comparison_branch == project.comparison_branch
    }) {
        return Ok(());
    }
    if status.is_none() {
        let refreshed = sqlx::query!(
            "UPDATE git_project_status_index SET checked_at = unixepoch()
             WHERE project_id = ?1 AND comparison_branch = ?2 AND source_value = ?3",
            project.id.as_ref(),
            project.comparison_branch.as_ref(),
            source,
        )
        .execute(&mut *connection)
        .await?
        .rows_affected();
        if refreshed > 0 {
            return Ok(());
        }
    }
    let (branch, tracked, untracked) = match status.map(|status| &status.status) {
        Some(RepositoryStatus::Present { head, changes }) => {
            let branch = match head {
                StatusHead::Branch { name, .. } => Some(name.as_str()),
                StatusHead::Detached => Some("Detached HEAD"),
                StatusHead::Unavailable => None,
            };
            let changes = match changes {
                StatusChanges::Clean => (Some(false), Some(false)),
                StatusChanges::Changed { tracked, untracked } => {
                    (Some(!tracked.is_zero()), Some(!untracked.is_zero()))
                }
                StatusChanges::Unavailable => (None, None),
            };
            (branch, changes.0, changes.1)
        }
        Some(RepositoryStatus::Absent) | None => (None, None, None),
    };
    let ahead = status
        .and_then(|status| match &status.branch_comparison {
            ViewerProjectBranchComparison::Branch { commits_ahead, .. } => {
                Some(commits_ahead.into_inner())
            }
            ViewerProjectBranchComparison::Upstream => match &status.status {
                RepositoryStatus::Present {
                    head:
                        StatusHead::Branch {
                            upstream: StatusUpstream::Tracking { ahead, .. },
                            ..
                        },
                    ..
                } => Some(ahead.into_inner()),
                _ => None,
            },
            ViewerProjectBranchComparison::Unavailable { .. } => None,
        })
        .map(i64::try_from)
        .transpose()?;
    sqlx::query!(
        "INSERT INTO git_project_status_index
            (project_id, source_value, comparison_branch, branch, commits_ahead, tracked_changes, untracked_changes, checked_at)
         SELECT project_id, ?7, comparison_branch, ?2, ?3, ?4, ?5, unixepoch()
         FROM git_project_settings WHERE project_id = ?1 AND comparison_branch = ?6
         ON CONFLICT(project_id) DO UPDATE SET
            source_value = excluded.source_value, comparison_branch = excluded.comparison_branch,
            branch = excluded.branch, commits_ahead = excluded.commits_ahead,
            tracked_changes = excluded.tracked_changes, untracked_changes = excluded.untracked_changes,
            checked_at = excluded.checked_at",
        project.id.as_ref(),
        branch,
        ahead,
        tracked,
        untracked,
        project.comparison_branch.as_ref(),
        source,
    )
    .execute(&mut *connection)
    .await?;
    Ok(())
}
