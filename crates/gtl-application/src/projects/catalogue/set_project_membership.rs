use std::collections::BTreeSet;

use gtl_models::projects::catalogue::{
    ProjectId, ProjectIds, ProjectMutation, ProjectMutationOutcome, ProjectOperationMode,
};
use sqlx::{Connection as _, QueryBuilder, Sqlite, SqliteConnection};

use super::ProjectCatalogueError;
use crate::history::associate_render_projects;

pub enum ProjectMembership {
    Managed,
    Unmanaged,
}

pub struct SetProjectMembership {
    pub ids: ProjectIds,
    pub membership: ProjectMembership,
    pub mode: ProjectOperationMode,
}

#[cqrsy::command]
pub async fn execute(
    request: &SetProjectMembership,
    connection: &mut SqliteConnection,
) -> Result<Vec<ProjectMutation>, ProjectCatalogueError> {
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    let changed_ids: BTreeSet<ProjectId> = if request.mode == ProjectOperationMode::Apply {
        let update = match request.membership {
            ProjectMembership::Managed => "SET unmanaged_at = NULL WHERE unmanaged_at IS NOT NULL",
            ProjectMembership::Unmanaged => {
                "SET unmanaged_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE unmanaged_at IS NULL"
            }
        };
        let mut builder = QueryBuilder::<Sqlite>::new("UPDATE git_projects ");
        builder.push(update).push(" AND id IN (");
        let mut ids = builder.separated(", ");
        for id in request.ids.as_slice() {
            ids.push_bind(id.as_ref());
        }
        ids.push_unseparated(") RETURNING id");
        builder
            .build_query_scalar::<String>()
            .fetch_all(&mut *transaction)
            .await?
            .into_iter()
            .map(|id| {
                id.try_into()
                    .map_err(|error| ProjectCatalogueError::InvalidData(anyhow::Error::new(error)))
            })
            .collect::<Result<_, _>>()?
    } else {
        BTreeSet::new()
    };
    let mut mutations = Vec::new();
    for id in request.ids.as_slice() {
        let changed = if changed_ids.contains(id) {
            true
        } else {
            let managed = sqlx::query_scalar!(
                r#"SELECT unmanaged_at IS NULL AS "managed!: bool" FROM git_projects WHERE id = ?1"#,
                id.as_ref(),
            )
            .fetch_optional(&mut *transaction)
            .await?
            .ok_or(ProjectCatalogueError::NotFound)?;
            managed != matches!(request.membership, ProjectMembership::Managed)
        };
        mutations.push(ProjectMutation {
            id: id.clone(),
            outcome: if changed {
                ProjectMutationOutcome::Changed
            } else {
                ProjectMutationOutcome::Unchanged
            },
        });
    }
    if matches!(request.membership, ProjectMembership::Managed)
        && request.mode == ProjectOperationMode::Apply
    {
        associate_render_projects::execute((), &mut transaction)
            .await
            .map_err(ProjectCatalogueError::InvalidData)?;
    }
    transaction.commit().await?;
    Ok(mutations)
}
