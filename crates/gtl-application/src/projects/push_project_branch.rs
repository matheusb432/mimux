//! Pushes one project's checked-out branch to `origin`, as push-all pushes each project's, whatever
//! push-all exclusions say, since the owner named the project.

use gtl_models::{
    failure::{ErrorMeta, Failure, Resource},
    git::GitEffectMode,
    projects::{catalogue::ProjectId, scope::ProjectScope},
};

use crate::{
    ports::{GitClient, ProjectClient, ProjectClientError},
    projects::{push_repositories::push_one, remote_sync::RepoSyncResult},
};

#[derive(Debug, Clone)]
pub struct PushProjectBranch {
    pub project_id: ProjectId,
    pub mode: GitEffectMode,
}

#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum PushProjectBranchError {
    #[error("project {0} is not an active project")]
    #[meta(failure = Failure::Gone { resource: Resource::Project })]
    NotFound(ProjectId),
    #[error(transparent)]
    #[meta(transparent)]
    ProjectClient(#[from] ProjectClientError),
    #[error(transparent)]
    #[meta(private(Internal))]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::command]
pub async fn execute(
    request: PushProjectBranch,
    git: &impl GitClient,
    projects: &impl ProjectClient,
) -> Result<RepoSyncResult, PushProjectBranchError> {
    let scope = ProjectScope::try_new(vec![request.project_id.clone()])
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    let repository = projects
        .list_projects(Some(&scope))
        .await?
        .pop()
        .ok_or(PushProjectBranchError::NotFound(request.project_id))?;
    let git = git.clone();
    let mode = request.mode;
    tokio::task::spawn_blocking(move || push_one(&git, &repository, mode).result)
        .await
        .map_err(|error| PushProjectBranchError::Unexpected(error.into()))
}
