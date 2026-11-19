use gtl_application::{
    ports::{
        ProjectCatalogueDataError, ProjectCatalogueUnavailableError, ProjectClient,
        ProjectClientError,
    },
    projects::{
        catalogue::{ProjectCatalogueError, list_projects},
        find_project_by_repository,
    },
    viewer::push::ViewerPushProject,
};
use gtl_models::{
    paths::{ProjectName, RepositoryRoot},
    projects::{ProjectRepository, catalogue::ProjectStatusFilter, scope::ProjectScope},
};

use crate::app_state::SqliteAppState;

/// The git projects' repositories: the catalogue's projects this module keeps settings for.
#[derive(Clone, Debug)]
pub struct ProjectRepositoryClient {
    database: SqliteAppState,
}

impl ProjectRepositoryClient {
    #[must_use]
    pub fn new(database: SqliteAppState) -> Self {
        Self { database }
    }

    /// Lists active projects, only those in `scope` when one is given.
    pub async fn list_projects(
        &self,
        scope: Option<&ProjectScope>,
    ) -> Result<Vec<ProjectRepository>, ProjectClientError> {
        self.list_repositories(ProjectStatusFilter::Active, scope.cloned())
            .await
    }

    /// Lists active and paused projects for operations that name one project explicitly.
    pub async fn list_managed_projects(
        &self,
    ) -> Result<Vec<ProjectRepository>, ProjectClientError> {
        self.list_repositories(ProjectStatusFilter::All, None).await
    }

    async fn list_repositories(
        &self,
        filter: ProjectStatusFilter,
        scope: Option<ProjectScope>,
    ) -> Result<Vec<ProjectRepository>, ProjectClientError> {
        let mut connection = self
            .database
            .connection()
            .await
            .map_err(ProjectCatalogueUnavailableError::Dependency)?;
        let projects = list_projects::execute(
            filter,
            self.database.project_catalogue().as_ref(),
            &mut connection,
        )
        .await
        .map_err(|error| match error {
            error @ ProjectCatalogueError::InvalidData(_) => {
                ProjectClientError::InvalidData(ProjectCatalogueDataError::Dependency(error.into()))
            }
            error => ProjectClientError::Unavailable(ProjectCatalogueUnavailableError::Dependency(
                error.into(),
            )),
        })?;
        projects
            .into_iter()
            .filter(|project| {
                scope
                    .as_ref()
                    .is_none_or(|scope| scope.contains(&project.id))
            })
            .map(|project| {
                let name = ProjectName::try_new(project.metadata.title.to_string())
                    .map_err(ProjectCatalogueDataError::from)?;
                let path = project
                    .metadata
                    .source
                    .resolve()
                    .map_err(ProjectCatalogueDataError::from)?;
                Ok(ProjectRepository {
                    name,
                    path,
                    remote: project.metadata.git_remote,
                })
            })
            .collect()
    }
}

impl ProjectClient for ProjectRepositoryClient {
    async fn list_projects(
        &self,
        scope: Option<&ProjectScope>,
    ) -> Result<Vec<ProjectRepository>, ProjectClientError> {
        Self::list_projects(self, scope).await
    }
}

impl ViewerPushProject for ProjectRepositoryClient {
    fn project_name(&self, path: &RepositoryRoot) -> anyhow::Result<Option<ProjectName>> {
        self.database.block_on(async {
            find_project_by_repository::project_name(
                path,
                self.database.project_catalogue().as_ref(),
                &mut *self.database.connection().await?,
            )
            .await
        })
    }
}
