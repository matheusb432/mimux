//! Creates or restores each selected repository independently.

use std::path::Path;

use gtl_models::{
    failure::{ErrorMeta, Failure, ProjectFailure, RepositoryFailure},
    paths::RepositoryRoot,
    projects::catalogue::{
        ProjectCollectionError, ProjectDirectorySource, ProjectGroups, ProjectId, ProjectMetadata,
        ProjectTitle,
    },
};
use gtl_wire::viewer::projects::{ImportProjectRepositories, ProjectImportSelection};
use sqlx::SqliteConnection;

use crate::{
    ports::ProjectCatalogue,
    projects::catalogue::{
        ProjectCatalogueError,
        create_project::{self, CreateProject},
        has_settings,
    },
    repositories::find_repositories,
};

/// How one selected repository joined the catalogue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportProjectRepositoryOk {
    Created,
    Restored,
}

/// Why one selected repository could not join the catalogue.
#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum ImportProjectRepositoryError {
    /// The folder or its catalogue entry changed after the scan.
    #[error("repository changed since the scan")]
    #[meta(failure = ProjectFailure::ScanStale)]
    Stale,
    #[error("repository is already a managed project")]
    #[meta(failure = ProjectFailure::AlreadyManaged)]
    AlreadyManaged,
    /// The selection names an invalid field or a folder that is not a repository.
    #[error(transparent)]
    #[meta(failure)]
    Refused(Failure),
    #[error(transparent)]
    #[meta(transparent)]
    Catalogue(#[from] ProjectCatalogueError),
    #[error("inspect the selected repository")]
    #[meta(private(Internal))]
    Inspect(#[source] std::io::Error),
    #[error(transparent)]
    #[meta(private(Internal))]
    Collection(#[from] ProjectCollectionError),
}

/// The result of importing one selected repository.
#[derive(Debug)]
pub struct ImportProjectRepositoryAttempt {
    pub path: String,
    pub project_id: String,
    pub result: Result<ImportProjectRepositoryOk, ImportProjectRepositoryError>,
}

#[cqrsy::command]
pub async fn execute(
    request: ImportProjectRepositories,
    catalogue: &dyn ProjectCatalogue,
    connection: &mut SqliteConnection,
) -> Vec<ImportProjectRepositoryAttempt> {
    let mut attempts = Vec::with_capacity(request.selections.len());
    for selection in request.selections {
        let result = import_one(&selection, catalogue, connection).await;
        attempts.push(ImportProjectRepositoryAttempt {
            result,
            path: selection.path,
            project_id: selection.project_id,
        });
    }
    attempts
}

async fn import_one(
    selection: &ProjectImportSelection,
    catalogue: &dyn ProjectCatalogue,
    connection: &mut SqliteConnection,
) -> Result<ImportProjectRepositoryOk, ImportProjectRepositoryError> {
    let source = ProjectDirectorySource::try_new(selection.path.clone())
        .map_err(|_| invalid_selection("path"))?;
    let path = Path::new(source.as_ref());
    match path.canonicalize() {
        Ok(canonical) => {
            if !RepositoryRoot::try_new(canonical).is_ok_and(|canonical| canonical.as_ref() == path)
            {
                return Err(ImportProjectRepositoryError::Stale);
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(ImportProjectRepositoryError::Stale);
        }
        Err(error) => return Err(ImportProjectRepositoryError::Inspect(error)),
    }
    if !find_repositories::is_discoverable_repository(path) {
        return Err(ImportProjectRepositoryError::Refused(
            RepositoryFailure::NotARepository {
                path: path.to_path_buf(),
            }
            .into(),
        ));
    }

    let existing = catalogue
        .list_catalogue_projects()
        .await
        .map_err(ProjectCatalogueError::from)?
        .into_iter()
        .find(|project| project.metadata.source == source);
    if let Some(existing) = existing {
        if selection.project_id != existing.id.as_ref() {
            return Err(ImportProjectRepositoryError::Stale);
        }
        if has_settings(existing.id.as_ref(), connection)
            .await
            .map_err(ProjectCatalogueError::from)?
        {
            return Err(ImportProjectRepositoryError::AlreadyManaged);
        }
        create_project::insert_settings(&existing.id, catalogue, connection).await?;
        return Ok(ImportProjectRepositoryOk::Restored);
    }

    let id: ProjectId = selection
        .project_id
        .clone()
        .try_into()
        .map_err(|_| invalid_selection("project_id"))?;
    let title: ProjectTitle = selection
        .title
        .clone()
        .try_into()
        .map_err(|_| invalid_selection("title"))?;
    let request = CreateProject {
        id,
        metadata: ProjectMetadata {
            title,
            source,
            git_remote: None,
            color: None,
            groups: ProjectGroups::try_new(Vec::new())?,
        },
        include_in_full_export: true,
    };
    create_project::execute(&request, catalogue, connection).await?;
    Ok(ImportProjectRepositoryOk::Created)
}

fn invalid_selection(field: &str) -> ImportProjectRepositoryError {
    ImportProjectRepositoryError::Refused(Failure::InvalidRequest {
        field: field.to_owned(),
    })
}
