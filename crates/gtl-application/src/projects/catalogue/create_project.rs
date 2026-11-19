use gtl_models::projects::catalogue::{PROJECTS_MAX, ProjectId, ProjectMetadata};
use sqlx::{Connection as _, SqliteConnection};

use super::{ProjectCatalogueError, has_settings};
use crate::{
    history::associate_render_projects,
    ports::{NewCatalogueProject, ProjectCatalogue, RegisterCatalogueProjectError},
};

pub struct CreateProject {
    pub id: ProjectId,
    pub metadata: ProjectMetadata,
    pub include_in_full_export: bool,
}

/// How the project joined the git module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreateProjectOk {
    /// Core lacked the project, which the catalogue now holds.
    Registered,
    /// Core already held the project under the same ID and title.
    Adopted,
}

/// Makes a project a git project: registers it in the catalogue when the catalogue lacks it, or
/// adopts the catalogue's project of that ID when its title matches, then keeps its settings.
#[cqrsy::command]
pub async fn execute(
    request: &CreateProject,
    catalogue: &dyn ProjectCatalogue,
    connection: &mut SqliteConnection,
) -> Result<CreateProjectOk, ProjectCatalogueError> {
    if has_settings(request.id.as_ref(), connection).await? {
        return Err(ProjectCatalogueError::AlreadyExists);
    }
    let count =
        sqlx::query_scalar!(r#"SELECT count(*) AS "count!: i64" FROM git_project_settings"#)
            .fetch_one(&mut *connection)
            .await?;
    if count >= i64::from(PROJECTS_MAX) {
        return Err(ProjectCatalogueError::LimitExceeded);
    }
    // The catalogue commits before the settings row, outside the module's write transaction, so
    // neither holds the database's write lock while waiting for the other.
    let joined = match catalogue.get_catalogue_project(&request.id).await? {
        Some(held) if held.metadata.title == request.metadata.title => CreateProjectOk::Adopted,
        Some(_) => return Err(ProjectCatalogueError::AlreadyExists),
        None => {
            catalogue
                .register_catalogue_project(&NewCatalogueProject {
                    id: request.id.clone(),
                    metadata: request.metadata.clone(),
                    include_in_full_export: request.include_in_full_export,
                })
                .await
                .map_err(|error| match error {
                    RegisterCatalogueProjectError::Conflict => ProjectCatalogueError::AlreadyExists,
                    RegisterCatalogueProjectError::Access(error) => error.into(),
                })?;
            CreateProjectOk::Registered
        }
    };
    insert_settings(&request.id, catalogue, connection).await?;
    Ok(joined)
}

/// Keeps default settings for the catalogue's project `id`, making it a git project, and
/// associates the renders of its directory with it.
pub(crate) async fn insert_settings(
    id: &ProjectId,
    catalogue: &dyn ProjectCatalogue,
    connection: &mut SqliteConnection,
) -> Result<(), ProjectCatalogueError> {
    let projects = catalogue.list_catalogue_projects().await?;
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    let inserted = sqlx::query!(
        "INSERT INTO git_project_settings (project_id) VALUES (?1) ON CONFLICT DO NOTHING",
        id.as_ref(),
    )
    .execute(&mut *transaction)
    .await?
    .rows_affected();
    if inserted == 0 {
        return Err(ProjectCatalogueError::AlreadyExists);
    }
    associate_render_projects::execute(&projects, &mut transaction)
        .await
        .map_err(ProjectCatalogueError::InvalidData)?;
    transaction.commit().await?;
    Ok(())
}
