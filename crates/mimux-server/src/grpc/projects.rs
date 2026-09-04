use mimux_application::projects::{
    create_project::{self, CreateProjectError},
    create_project_terminal_sessions::{
        self, CreateProjectTerminalSessionsError, ProjectTerminalSessionCreationError,
    },
    delete_project::{self, DeleteProjectError},
    disable_project::{self, DisableProjectError},
    enable_project::{self, EnableProjectError},
    get_project::{self, GetProjectError},
    list_projects::{self, ListProjectsError},
    set_project_appearance::{self, SetProjectAppearanceError},
    update_project::{self, ProjectColorChange, UpdateProjectError},
};
use mimux_models::{
    ProjectColor, ProjectIcon, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath,
    SessionName, ViewableFileExtensions,
};
use mimux_wire::{
    decode_project_file_ignore_mode,
    v1::{
        CreateProjectRequest, CreateProjectResponse, CreateProjectTerminalSessionsRequest,
        CreateProjectTerminalSessionsResponse, DeleteProjectRequest, DeleteProjectResponse,
        DisableProjectRequest, DisableProjectResponse, EnableProjectRequest, EnableProjectResponse,
        ErrorDetail, ErrorReason, GetProjectRequest, GetProjectResponse, ListProjectsRequest,
        ListProjectsResponse, SetProjectAppearanceRequest, SetProjectAppearanceResponse,
        UpdateProjectRequest, UpdateProjectResponse, project_service_server::ProjectService,
    },
};
use tonic::{Code, Request, Response, Status};

use crate::{
    grpc::{acquire_database_connection, error_detail, invalid_argument, logged_status, status},
    state::AppState,
};

#[derive(Clone)]
pub(super) struct ProjectApi {
    state: AppState,
}

impl ProjectApi {
    pub(super) const fn new(state: AppState) -> Self {
        Self { state }
    }
}

#[tonic::async_trait]
impl ProjectService for ProjectApi {
    async fn get_project(
        &self,
        request: Request<GetProjectRequest>,
    ) -> Result<Response<GetProjectResponse>, Status> {
        let project_id = decode_project_id(request.into_inner().project_id)?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        let project = get_project::execute(get_project::GetProject { project_id }, &mut connection)
            .await
            .map_err(get_project_status)?;
        Ok(Response::new(GetProjectResponse {
            project: Some((&project).into()),
        }))
    }

    async fn list_projects(
        &self,
        _: Request<ListProjectsRequest>,
    ) -> Result<Response<ListProjectsResponse>, Status> {
        let mut connection = acquire_database_connection(&self.state.database).await?;
        let projects = list_projects::execute(list_projects::ListProjects, &mut connection)
            .await
            .map_err(list_projects_status)?;
        Ok(Response::new(ListProjectsResponse {
            projects: projects.iter().map(Into::into).collect(),
        }))
    }

    async fn create_project(
        &self,
        request: Request<CreateProjectRequest>,
    ) -> Result<Response<CreateProjectResponse>, Status> {
        let request = request.into_inner();
        let command = create_project::CreateProject {
            project_id: decode_project_id(request.project_id)?,
            display_name: ProjectName::try_new(request.display_name)
                .map_err(|_| invalid_argument("display_name"))?,
            directory: ProjectPath::try_new(request.directory)
                .map_err(|_| invalid_argument("directory"))?,
            mux_session_name: ProjectMuxSessionName::try_new(request.mux_session_name)
                .map_err(|_| invalid_argument("mux_session_name"))?,
            color: request
                .color
                .map(ProjectColor::try_new)
                .transpose()
                .map_err(|_| invalid_argument("color"))?,
            viewable_extensions: decode_viewable_extensions(request.viewable_extensions)?,
            file_ignore_mode: decode_project_file_ignore_mode(request.file_ignore_mode)
                .map_err(|_| invalid_argument("file_ignore_mode"))?,
        };
        let mut connection = acquire_database_connection(&self.state.database).await?;
        create_project::execute(command, &mut connection)
            .await
            .map_err(create_project_status)?;
        Ok(Response::new(CreateProjectResponse {}))
    }

    async fn update_project(
        &self,
        request: Request<UpdateProjectRequest>,
    ) -> Result<Response<UpdateProjectResponse>, Status> {
        let command = decode_update_project(request.into_inner())?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        update_project::execute(command, &mut connection)
            .await
            .map_err(update_project_status)?;
        self.state.profile_terminal_tab_changes.notify_all();
        Ok(Response::new(UpdateProjectResponse {}))
    }

    async fn delete_project(
        &self,
        request: Request<DeleteProjectRequest>,
    ) -> Result<Response<DeleteProjectResponse>, Status> {
        let project_id = decode_project_id(request.into_inner().project_id)?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        delete_project::execute(
            delete_project::DeleteProject { project_id },
            &mut connection,
        )
        .await
        .map_err(delete_project_status)?;
        self.state.profile_terminal_tab_changes.notify_all();
        Ok(Response::new(DeleteProjectResponse {}))
    }

    async fn disable_project(
        &self,
        request: Request<DisableProjectRequest>,
    ) -> Result<Response<DisableProjectResponse>, Status> {
        let project_id = decode_project_id(request.into_inner().project_id)?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        disable_project::execute(
            disable_project::DisableProject { project_id },
            &mut connection,
        )
        .await
        .map_err(disable_project_status)?;
        self.state.profile_terminal_tab_changes.notify_all();
        Ok(Response::new(DisableProjectResponse {}))
    }

    async fn enable_project(
        &self,
        request: Request<EnableProjectRequest>,
    ) -> Result<Response<EnableProjectResponse>, Status> {
        let project_id = decode_project_id(request.into_inner().project_id)?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        enable_project::execute(
            enable_project::EnableProject { project_id },
            &mut connection,
        )
        .await
        .map_err(enable_project_status)?;
        Ok(Response::new(EnableProjectResponse {}))
    }

    async fn set_project_appearance(
        &self,
        request: Request<SetProjectAppearanceRequest>,
    ) -> Result<Response<SetProjectAppearanceResponse>, Status> {
        let request = request.into_inner();
        let project_id = decode_project_id(request.project_id)?;
        let icon = ProjectIcon::try_new(request.icon).map_err(|_| invalid_argument("icon"))?;
        let color_override = request
            .color_override
            .map(ProjectColor::try_new)
            .transpose()
            .map_err(|_| invalid_argument("color_override"))?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        set_project_appearance::execute(
            set_project_appearance::SetProjectAppearance {
                project_id,
                icon,
                color_override,
            },
            &mut connection,
        )
        .await
        .map_err(set_project_appearance_status)?;
        Ok(Response::new(SetProjectAppearanceResponse {}))
    }

    async fn create_project_terminal_sessions(
        &self,
        request: Request<CreateProjectTerminalSessionsRequest>,
    ) -> Result<Response<CreateProjectTerminalSessionsResponse>, Status> {
        let request = request.into_inner();
        let session_names = decode_session_names(request.session_names)?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        create_project_terminal_sessions::execute(
            create_project_terminal_sessions::CreateProjectTerminalSessions {
                project_id: decode_project_id(request.project_id)?,
                session_names,
            },
            &self.state.active_terminal_shell_lifecycle,
            &mut connection,
            &self.state.mux,
            self.state.terminal.clone(),
        )
        .await
        .map_err(create_project_terminal_sessions_status)?;
        Ok(Response::new(CreateProjectTerminalSessionsResponse {}))
    }
}

fn decode_update_project(
    request: UpdateProjectRequest,
) -> Result<update_project::UpdateProject, Status> {
    let project_id = decode_project_id(request.project_id)?;
    let changes = request.changes.ok_or_else(|| invalid_argument("changes"))?;
    let paths = request
        .update_mask
        .ok_or_else(|| invalid_argument("update_mask"))?
        .paths;
    if paths.is_empty() {
        return Err(invalid_argument("update_mask"));
    }

    let mut display_name = None;
    let mut directory = None;
    let mut mux_session_name = None;
    let mut color = ProjectColorChange::Unchanged;
    let mut viewable_extensions = None;
    let mut file_ignore_mode = None;
    for path in paths {
        match path.as_str() {
            "display_name" => {
                display_name = Some(
                    ProjectName::try_new(changes.display_name.clone())
                        .map_err(|_| invalid_argument("display_name"))?,
                );
            }
            "directory" => {
                directory = Some(
                    ProjectPath::try_new(changes.directory.clone())
                        .map_err(|_| invalid_argument("directory"))?,
                );
            }
            "mux_session_name" => {
                mux_session_name = Some(
                    ProjectMuxSessionName::try_new(changes.mux_session_name.clone())
                        .map_err(|_| invalid_argument("mux_session_name"))?,
                );
            }
            "color" => {
                color = changes
                    .color
                    .clone()
                    .map(ProjectColor::try_new)
                    .transpose()
                    .map_err(|_| invalid_argument("color"))?
                    .map_or(ProjectColorChange::Clear, ProjectColorChange::Set);
            }
            "viewable_extensions" => {
                viewable_extensions = Some(decode_viewable_extensions(
                    changes.viewable_extensions.clone(),
                )?);
            }
            "file_ignore_mode" => {
                file_ignore_mode = Some(
                    decode_project_file_ignore_mode(changes.file_ignore_mode)
                        .map_err(|_| invalid_argument("file_ignore_mode"))?,
                );
            }
            _ => return Err(invalid_argument("update_mask")),
        }
    }

    Ok(update_project::UpdateProject {
        project_id,
        display_name,
        directory,
        mux_session_name,
        color,
        viewable_extensions,
        file_ignore_mode,
    })
}

fn decode_viewable_extensions(values: Vec<String>) -> Result<ViewableFileExtensions, Status> {
    ViewableFileExtensions::try_new(values).map_err(|_| invalid_argument("viewable_extensions"))
}

fn decode_project_id(value: String) -> Result<ProjectId, Status> {
    ProjectId::try_new(value).map_err(|_| invalid_argument("project_id"))
}

fn decode_session_names(values: Vec<String>) -> Result<Vec<SessionName>, Status> {
    values
        .into_iter()
        .map(|value| {
            let session_name = SessionName::try_new(value.clone())
                .map_err(|_| invalid_argument("session_names"))?;
            if session_name.as_ref() != value {
                return Err(invalid_argument("session_names"));
            }
            Ok(session_name)
        })
        .collect()
}

fn project_not_found(project_id: ProjectId) -> Status {
    status(
        Code::NotFound,
        "project was not found",
        ErrorDetail {
            project_id: Some(project_id.into_inner()),
            ..error_detail(ErrorReason::ProjectNotFound)
        },
    )
}

fn unexpected(context: &str, error: &impl std::fmt::Display, message: &'static str) -> Status {
    logged_status(
        context,
        error,
        Code::Internal,
        message,
        error_detail(ErrorReason::Unexpected),
    )
}

fn get_project_status(error: GetProjectError) -> Status {
    match error {
        GetProjectError::NotFound { project_id } => project_not_found(project_id),
        GetProjectError::Unexpected(error) => unexpected(
            "getting project failed",
            &error,
            "project could not be read",
        ),
    }
}

fn list_projects_status(error: ListProjectsError) -> Status {
    match error {
        ListProjectsError::Unexpected(error) => unexpected(
            "listing projects failed",
            &error,
            "projects could not be listed",
        ),
    }
}

fn create_project_status(error: CreateProjectError) -> Status {
    match error {
        CreateProjectError::AlreadyExists => status(
            Code::AlreadyExists,
            "project identity or metadata already exists",
            error_detail(ErrorReason::ProjectMetadataConflict),
        ),
        CreateProjectError::Unexpected(error) => unexpected(
            "creating project failed",
            &error,
            "project could not be created",
        ),
    }
}

fn update_project_status(error: UpdateProjectError) -> Status {
    match error {
        UpdateProjectError::NotFound { project_id } => project_not_found(project_id),
        UpdateProjectError::Conflict => status(
            Code::AlreadyExists,
            "project metadata conflicts with another project",
            error_detail(ErrorReason::ProjectMetadataConflict),
        ),
        UpdateProjectError::NoChanges => invalid_argument("update_mask"),
        UpdateProjectError::Unexpected(error) => unexpected(
            "updating project failed",
            &error,
            "project could not be updated",
        ),
    }
}

fn delete_project_status(error: DeleteProjectError) -> Status {
    match error {
        DeleteProjectError::NotFound { project_id } => project_not_found(project_id),
        DeleteProjectError::Unexpected(error) => unexpected(
            "deleting project failed",
            &error,
            "project could not be deleted",
        ),
    }
}

fn disable_project_status(error: DisableProjectError) -> Status {
    match error {
        DisableProjectError::NotFound { project_id } => project_not_found(project_id),
        DisableProjectError::AlreadyDisabled { project_id } => status(
            Code::FailedPrecondition,
            "project is already disabled",
            ErrorDetail {
                project_id: Some(project_id.into_inner()),
                ..error_detail(ErrorReason::ProjectAlreadyDisabled)
            },
        ),
        DisableProjectError::Unexpected(error) => unexpected(
            "disabling project failed",
            &error,
            "project could not be disabled",
        ),
    }
}

fn enable_project_status(error: EnableProjectError) -> Status {
    match error {
        EnableProjectError::NotFound { project_id } => project_not_found(project_id),
        EnableProjectError::AlreadyEnabled { project_id } => status(
            Code::FailedPrecondition,
            "project is already enabled",
            ErrorDetail {
                project_id: Some(project_id.into_inner()),
                ..error_detail(ErrorReason::ProjectAlreadyEnabled)
            },
        ),
        EnableProjectError::Unexpected(error) => unexpected(
            "enabling project failed",
            &error,
            "project could not be enabled",
        ),
    }
}

fn set_project_appearance_status(error: SetProjectAppearanceError) -> Status {
    match error {
        SetProjectAppearanceError::ProjectNotFound { project_id } => project_not_found(project_id),
        SetProjectAppearanceError::Unexpected(error) => unexpected(
            "setting project appearance failed",
            &error,
            "project appearance could not be set",
        ),
    }
}

fn create_project_terminal_sessions_status(error: CreateProjectTerminalSessionsError) -> Status {
    match error {
        CreateProjectTerminalSessionsError::ProjectNotFound { project_id } => {
            project_not_found(project_id)
        }
        CreateProjectTerminalSessionsError::EmptySelection
        | CreateProjectTerminalSessionsError::DuplicateSelection { .. } => status(
            Code::InvalidArgument,
            "terminal session selection is invalid",
            error_detail(ErrorReason::InvalidSessionSelection),
        ),
        CreateProjectTerminalSessionsError::InvalidSessionSelection {
            project_id,
            session_name: _,
        } => status(
            Code::InvalidArgument,
            "terminal session does not belong to the project",
            ErrorDetail {
                project_id: Some(project_id.into_inner()),
                ..error_detail(ErrorReason::InvalidSessionSelection)
            },
        ),
        CreateProjectTerminalSessionsError::Unexpected(error) => unexpected(
            "reading project for terminal session creation failed",
            &error,
            "project terminal sessions could not be created",
        ),
        CreateProjectTerminalSessionsError::Creation {
            project_id,
            session_name,
            created_session_names,
            source,
        } => {
            let already_exists = matches!(
                &source,
                ProjectTerminalSessionCreationError::Multiplexer(
                    mimux_application::ports::MuxClientError::AlreadyExists { .. }
                )
            );
            let detail = ErrorDetail {
                project_id: Some(project_id.into_inner()),
                session_name: Some(session_name.into()),
                created_session_names: created_session_names
                    .into_iter()
                    .map(String::from)
                    .collect(),
                ..error_detail(if already_exists {
                    ErrorReason::AlreadyExists
                } else {
                    ErrorReason::TerminalUnavailable
                })
            };
            if already_exists {
                status(
                    Code::AlreadyExists,
                    "terminal session already exists",
                    detail,
                )
            } else {
                logged_status(
                    "creating project terminal sessions failed",
                    &source,
                    Code::Unavailable,
                    "project terminal sessions could not be created",
                    detail,
                )
            }
        }
    }
}
