use gtl_models::projects::catalogue::{
    ProjectId, ProjectMutationOutcome, ProjectOperationMode, ProjectStatus,
};
use sqlx::{Connection as _, SqliteConnection};

use super::catalogue::ProjectCatalogueError;

pub struct SetProjectStatus {
    pub id: ProjectId,
    pub status: ProjectStatus,
    pub mode: ProjectOperationMode,
}

pub struct SetProjectStatusOk {
    pub target_status: ProjectStatus,
    pub outcome: ProjectMutationOutcome,
}

#[cqrsy::command]
pub async fn execute(
    request: &SetProjectStatus,
    connection: &mut SqliteConnection,
) -> Result<SetProjectStatusOk, ProjectCatalogueError> {
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    let applied_paused = if request.mode == ProjectOperationMode::Apply {
        match request.status {
            ProjectStatus::Active => {
                sqlx::query_scalar!(
                    r#"UPDATE git_projects SET paused_at = NULL
                    WHERE id = ?1 AND unmanaged_at IS NULL AND paused_at IS NOT NULL
                    RETURNING paused_at IS NOT NULL AS "paused!: bool""#,
                    request.id.as_ref(),
                )
                .fetch_optional(&mut *transaction)
                .await?
            }
            ProjectStatus::Paused => {
                sqlx::query_scalar!(
                    r#"UPDATE git_projects SET paused_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
                    WHERE id = ?1 AND unmanaged_at IS NULL AND paused_at IS NULL
                    RETURNING paused_at IS NOT NULL AS "paused!: bool""#,
                    request.id.as_ref(),
                )
                .fetch_optional(&mut *transaction)
                .await?
            }
        }
    } else {
        None
    };
    let applied_status = applied_paused.map(|paused| {
        if paused {
            ProjectStatus::Paused
        } else {
            ProjectStatus::Active
        }
    });
    let changed = if applied_status.is_some() {
        true
    } else {
        let paused = sqlx::query_scalar!(
            r#"SELECT paused_at IS NOT NULL AS "paused!: bool"
            FROM git_projects WHERE id = ?1 AND unmanaged_at IS NULL"#,
            request.id.as_ref(),
        )
        .fetch_optional(&mut *transaction)
        .await?
        .ok_or(ProjectCatalogueError::NotFound)?;
        paused != (request.status == ProjectStatus::Paused)
    };
    transaction.commit().await?;
    Ok(SetProjectStatusOk {
        target_status: applied_status.unwrap_or(request.status),
        outcome: if changed {
            ProjectMutationOutcome::Changed
        } else {
            ProjectMutationOutcome::Unchanged
        },
    })
}
