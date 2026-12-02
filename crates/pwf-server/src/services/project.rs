use pwf_application::project::{
    TaskLocationError,
    add_project::{self, AddProjectError},
    add_vault_project::{self, AddVaultProjectError},
    get_project::GetProjectError,
    get_project_scope_default,
    list_projects::{self, ListProjectsError},
    pause_project::{self, PauseProjectError},
    remove_project::{self, RemoveProjectError},
    rename_project::{self, RenameProjectError},
    resume_project::{self, ResumeProjectError},
    select_project::{self, SelectProjectError},
    update_project::{self, UpdateProjectError},
};
use pwf_infra::obsidian::ObsidianProjectTaskFilesClient;
use pwf_wire::{
    pb::{self, project_service_server::ProjectService},
    proto,
};
use tonic::{Request, Response, Status};

use super::{run_blocking_mutation, run_blocking_read};
use crate::AppState;

pub(crate) struct ProjectGrpcService {
    state: AppState,
}

impl ProjectGrpcService {
    pub(crate) fn new(state: AppState) -> Self {
        Self { state }
    }
}

#[tonic::async_trait]
impl ProjectService for ProjectGrpcService {
    async fn add_vault_project(
        &self,
        request: Request<pb::AddVaultProjectRequest>,
    ) -> Result<Response<pb::AddVaultProjectResponse>, Status> {
        let command = proto::project::add_vault_project_request(request.into_inner())?;
        run_blocking_read(&self.state, move |state| async move {
            add_vault_project::execute(
                command,
                &state.projects,
                &state.home,
                &state.project_directory,
            )
            .await
        })
        .await?
        .inspect(|_| self.state.task_directories_changed.notify_one())
        .map(proto::project::add_vault_project_response)
        .map(Response::new)
        .map_err(|error| match error {
            AddVaultProjectError::AddProject(error) => add_project_status(error),
            AddVaultProjectError::ResolveVault { .. } | AddVaultProjectError::NotVault { .. } => {
                Status::failed_precondition(error.to_string())
            }
            AddVaultProjectError::RelativeVault { .. }
            | AddVaultProjectError::NonUnicode { .. }
            | AddVaultProjectError::Title(_) => Status::invalid_argument(error.to_string()),
        })
    }

    async fn add_project(
        &self,
        request: Request<pb::AddProjectRequest>,
    ) -> Result<Response<pb::AddProjectResponse>, Status> {
        let fields = proto::project::add_project_request(request.into_inner())?;
        add_project::execute(fields, &self.state.projects, &self.state.home)
            .await
            .inspect(|_| self.state.task_directories_changed.notify_one())
            .map(proto::project::add_project_response)
            .map(Response::new)
            .map_err(add_project_status)
    }

    async fn delete_project(
        &self,
        request: Request<pb::DeleteProjectRequest>,
    ) -> Result<Response<pb::DeleteProjectResponse>, Status> {
        let project_id = proto::project::delete_project_request(request.into_inner())?;
        remove_project::execute(project_id, &self.state.projects)
            .await
            .inspect(|()| self.state.task_directories_changed.notify_one())
            .map(|()| proto::project::delete_project_response())
            .map(Response::new)
            .map_err(|error| remove_project_status(&error))
    }

    async fn get_default_scope(
        &self,
        _request: Request<pb::GetDefaultScopeRequest>,
    ) -> Result<Response<pb::GetDefaultScopeResponse>, Status> {
        get_project_scope_default::execute(self.state.projects.catalogue().as_ref())
            .await
            .map(proto::project::get_default_scope_response)
            .map(Response::new)
            .map_err(|error| Status::unavailable(error.to_string()))
    }

    async fn get_project(
        &self,
        request: Request<pb::GetProjectRequest>,
    ) -> Result<Response<pb::GetProjectResponse>, Status> {
        let query = proto::project::get_project_request(request.into_inner())?;
        select_project::execute(query, &self.state.projects)
            .await
            .map(proto::project::get_project_response)
            .map(Response::new)
            .map_err(|error| select_project_status(&error))
    }

    async fn list_projects(
        &self,
        request: Request<pb::ListProjectsRequest>,
    ) -> Result<Response<pb::ListProjectsResponse>, Status> {
        let status = proto::project::list_projects_request(request.into_inner())?;
        list_projects::execute(status, &self.state.projects)
            .await
            .map(proto::project::list_projects_response)
            .map(Response::new)
            .map_err(|error| list_projects_status(&error))
    }

    async fn pause_project(
        &self,
        request: Request<pb::PauseProjectRequest>,
    ) -> Result<Response<pb::PauseProjectResponse>, Status> {
        let project_id = proto::project::pause_project_request(request.into_inner())?;
        pause_project::execute(project_id, &self.state.projects)
            .await
            .map(proto::project::pause_project_response)
            .map(Response::new)
            .map_err(|error| pause_project_status(&error))
    }

    async fn rename_project(
        &self,
        request: Request<pb::RenameProjectRequest>,
    ) -> Result<Response<pb::RenameProjectResponse>, Status> {
        let command = proto::project::rename_project_request(request.into_inner())?;
        run_blocking_mutation(&self.state, move |state| async move {
            rename_project::execute(
                command,
                &state.projects,
                &ObsidianProjectTaskFilesClient,
                &state.home,
            )
            .await
        })
        .await?
        .inspect(|_| self.state.task_directories_changed.notify_one())
        .map(proto::project::rename_project_response)
        .map(Response::new)
        .map_err(rename_project_status)
    }

    async fn resume_project(
        &self,
        request: Request<pb::ResumeProjectRequest>,
    ) -> Result<Response<pb::ResumeProjectResponse>, Status> {
        let project_id = proto::project::resume_project_request(request.into_inner())?;
        resume_project::execute(project_id, &self.state.projects, &self.state.home)
            .await
            .map(proto::project::resume_project_response)
            .map(Response::new)
            .map_err(resume_project_status)
    }

    async fn update_project(
        &self,
        request: Request<pb::UpdateProjectRequest>,
    ) -> Result<Response<pb::UpdateProjectResponse>, Status> {
        let command = proto::project::update_project_request(request.into_inner())?;
        update_project::execute(command, &self.state.projects)
            .await
            .map(|()| proto::project::update_project_response())
            .map(Response::new)
            .map_err(|error| update_project_status(&error))
    }
}

fn task_location_status(error: &TaskLocationError) -> Status {
    Status::failed_precondition(error.to_string())
}

fn add_project_status(error: AddProjectError) -> Status {
    match error {
        AddProjectError::DuplicateProjectId { .. }
        | AddProjectError::DuplicateProjectTitle { .. }
        | AddProjectError::CatalogueTitleDiffers { .. }
        | AddProjectError::DuplicateProjectDirectory { .. } => {
            Status::already_exists(error.to_string())
        }
        AddProjectError::TaskLocation(error) => task_location_status(&error),
        AddProjectError::Unexpected { .. } => Status::internal(error.to_string()),
    }
}

fn select_project_status(error: &SelectProjectError) -> Status {
    match error {
        SelectProjectError::ProjectNotFound { .. } => Status::not_found(error.to_string()),
        SelectProjectError::Unexpected { .. } => Status::internal(error.to_string()),
    }
}

pub(super) fn get_project_status(error: &GetProjectError) -> Status {
    match error {
        GetProjectError::ProjectNotFound { .. } => Status::not_found(error.to_string()),
        GetProjectError::ProjectNotActive(_) => Status::failed_precondition(error.to_string()),
        GetProjectError::Unexpected { .. } => Status::internal(error.to_string()),
    }
}

fn list_projects_status(error: &ListProjectsError) -> Status {
    Status::internal(error.to_string())
}

fn pause_project_status(error: &PauseProjectError) -> Status {
    match error {
        PauseProjectError::ProjectNotFound { .. } => Status::not_found(error.to_string()),
        PauseProjectError::Unexpected { .. } => Status::internal(error.to_string()),
    }
}

fn remove_project_status(error: &RemoveProjectError) -> Status {
    match error {
        RemoveProjectError::ProjectNotFound { .. } => Status::not_found(error.to_string()),
        RemoveProjectError::Unexpected { .. } => Status::internal(error.to_string()),
    }
}

fn rename_project_status(error: RenameProjectError) -> Status {
    match error {
        RenameProjectError::ProjectIdFixed { .. }
        | RenameProjectError::DestinationInsideProject { .. }
        | RenameProjectError::DestinationInsideSource { .. }
        | RenameProjectError::DestinationOccupied { .. } => {
            Status::failed_precondition(error.to_string())
        }
        RenameProjectError::SourceProjectNotFound { .. } => Status::not_found(error.to_string()),
        RenameProjectError::SourceProjectChanged { .. } => Status::aborted(error.to_string()),
        RenameProjectError::DestinationProjectIdExists { .. }
        | RenameProjectError::DestinationProjectTitleExists { .. }
        | RenameProjectError::DestinationDirectoryExists { .. } => {
            Status::already_exists(error.to_string())
        }
        RenameProjectError::TaskLocation(error) => task_location_status(&error),
        RenameProjectError::Unexpected { .. }
        | RenameProjectError::StageTaskFiles { .. }
        | RenameProjectError::DiscardTaskFiles { .. }
        | RenameProjectError::BackupRetained { .. }
        | RenameProjectError::TaskFilesCommitRolledBack { .. }
        | RenameProjectError::TaskFilesCommitRollbackFailed { .. } => {
            Status::internal(error.to_string())
        }
    }
}

fn resume_project_status(error: ResumeProjectError) -> Status {
    match error {
        ResumeProjectError::ProjectNotFound { .. } => Status::not_found(error.to_string()),
        ResumeProjectError::TaskLocation(error) => task_location_status(&error),
        ResumeProjectError::Unexpected { .. } => Status::internal(error.to_string()),
    }
}

fn update_project_status(error: &UpdateProjectError) -> Status {
    match error {
        UpdateProjectError::ProjectNotFound { .. } => Status::not_found(error.to_string()),
        UpdateProjectError::DuplicateProjectDirectory { .. } => {
            Status::already_exists(error.to_string())
        }
        UpdateProjectError::Unexpected { .. } => Status::internal(error.to_string()),
    }
}
