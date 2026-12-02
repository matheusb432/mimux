use std::time::Instant;

use mimux_application::{
    ports::TerminalClientError,
    projects::{
        create_project::{self, CreateProjectError},
        create_project_terminal_sessions::{
            self, CreateProjectTerminalSessionsError, ProjectTerminalSessionCreationError,
        },
        create_remote_project_terminal_sessions,
        delete_project::{self, DeleteProjectError},
        get_project::{self, GetProjectError},
        list_projects::{self, ListProjectsError},
        pause_project::{self, PauseProjectError},
        project_selection::{ProjectOutcome, ProjectSelection, ProjectStateOutcome},
        resume_project::{self, ResumeProjectError},
        set_project_appearance::{self, SetProjectAppearanceError},
        set_project_management::{self, SetProjectManagementError},
        update_project::{self, UpdateProjectError},
    },
    terminal::remote_host_admission,
};
use mimux_models::{
    ProjectChanges, ProjectColor, ProjectIcon, ProjectId, RemoteHost, RemoteHostSignOfLife,
    SessionName, project::session_selection::ProjectTerminalSessionSelection,
};
use mimux_wire::{
    DecodeModelError, decode_project_update_warnings, encode_project_update_warnings,
    pb::{
        CreateProjectRequest, CreateProjectResponse, CreateProjectTerminalSessionsRequest,
        CreateProjectTerminalSessionsResponse, DeleteProjectRequest, DeleteProjectResponse,
        ErrorDetail, ErrorReason, GetProjectRequest, GetProjectResponse, ListProjectsRequest,
        ListProjectsResponse, ManageProjectRequest, ManageProjectResponse, PauseProjectRequest,
        PauseProjectResponse, ProjectStateOutcomeKind, ResumeProjectRequest, ResumeProjectResponse,
        SetProjectAppearanceRequest, SetProjectAppearanceResponse, UnmanageProjectRequest,
        UnmanageProjectResponse, UpdateProjectRequest, UpdateProjectResponse,
        pause_project_request, project_service_server::ProjectService, resume_project_request,
    },
};
use tonic::{Code, Request, Response, Status};

use crate::{
    grpc::{
        ErrorChain, error_detail, host_unavailable_status, host_unavailable_status_with,
        invalid_argument, logged_status, project_checkout_missing_status, status,
        unavailable_hosts,
    },
    project_module_rows::HostedModuleProjectRows,
    remote_hosts::RemoteHosts,
    state::{AppState, CommittedChange},
};

#[derive(Clone)]
pub(super) struct ProjectApi {
    state: AppState,
}

impl ProjectApi {
    pub(super) const fn new(state: AppState) -> Self {
        Self { state }
    }

    /// Every successful project mutation publishes this, so views never decide per mutation
    /// whether a project change can affect them.
    fn publish_project_catalog_change(&self) {
        self.state
            .committed_changes
            .publish(CommittedChange::ProjectCatalog);
    }

    fn publish_if_changed(&self, outcomes: &[ProjectOutcome]) {
        if outcomes
            .iter()
            .any(|outcome| outcome.outcome == ProjectStateOutcome::Changed)
        {
            self.publish_project_catalog_change();
        }
    }

    async fn set_management(
        &self,
        project_id: ProjectId,
        managed: bool,
    ) -> Result<mimux_wire::pb::ProjectStateOutcome, Status> {
        let outcome = set_project_management::execute(
            set_project_management::SetProjectManagement {
                project_id: project_id.clone(),
                managed,
            },
            &self.state.db,
        )
        .await
        .map_err(set_project_management_status)?;
        let outcome = ProjectOutcome {
            project_id,
            outcome,
        };
        self.publish_if_changed(std::slice::from_ref(&outcome));
        Ok(encode_outcome(&outcome))
    }
}

#[tonic::async_trait]
impl ProjectService for ProjectApi {
    async fn get_project(
        &self,
        request: Request<GetProjectRequest>,
    ) -> Result<Response<GetProjectResponse>, Status> {
        let project_id = decode_project_id(request.into_inner().project_id)?;
        let project = get_project::execute(get_project::GetProject { project_id }, &self.state.db)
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
        let projects = list_projects::execute(list_projects::ListProjects, &self.state.db)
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
            profile_id: request
                .profile_id
                .map(super::decode_profile_id)
                .transpose()?,
            project: request
                .project
                .ok_or_else(|| invalid_argument("project"))?
                .try_into()
                .map_err(decode_error_status)?,
        };
        create_project::execute(command, &self.state.db)
            .await
            .map_err(create_project_status)?;
        self.publish_project_catalog_change();
        Ok(Response::new(CreateProjectResponse {}))
    }

    async fn update_project(
        &self,
        request: Request<UpdateProjectRequest>,
    ) -> Result<Response<UpdateProjectResponse>, Status> {
        let command = decode_update_project(request.into_inner())?;
        update_project::execute(command, &self.state.db)
            .await
            .map_err(update_project_status)?;
        self.publish_project_catalog_change();
        Ok(Response::new(UpdateProjectResponse {}))
    }

    async fn delete_project(
        &self,
        request: Request<DeleteProjectRequest>,
    ) -> Result<Response<DeleteProjectResponse>, Status> {
        let project_id = decode_project_id(request.into_inner().project_id)?;
        delete_project::execute(
            delete_project::DeleteProject { project_id },
            &self.state.db,
            &HostedModuleProjectRows,
        )
        .await
        .map_err(delete_project_status)?;
        self.publish_project_catalog_change();
        Ok(Response::new(DeleteProjectResponse {}))
    }

    async fn pause_project(
        &self,
        request: Request<PauseProjectRequest>,
    ) -> Result<Response<PauseProjectResponse>, Status> {
        let selection = match request.into_inner().selection {
            Some(pause_project_request::Selection::ProjectId(id)) => {
                ProjectSelection::Id(decode_project_id(id)?)
            }
            Some(pause_project_request::Selection::Affiliation(affiliation)) => {
                ProjectSelection::Affiliation(decode_affiliation(affiliation)?)
            }
            None => return Err(invalid_argument("selection")),
        };
        let outcomes =
            pause_project::execute(pause_project::PauseProject { selection }, &self.state.db)
                .await
                .map_err(pause_project_status)?;
        self.publish_if_changed(&outcomes);
        Ok(Response::new(PauseProjectResponse {
            outcomes: outcomes.iter().map(encode_outcome).collect(),
        }))
    }

    async fn resume_project(
        &self,
        request: Request<ResumeProjectRequest>,
    ) -> Result<Response<ResumeProjectResponse>, Status> {
        let selection = match request.into_inner().selection {
            Some(resume_project_request::Selection::ProjectId(id)) => {
                ProjectSelection::Id(decode_project_id(id)?)
            }
            Some(resume_project_request::Selection::Affiliation(affiliation)) => {
                ProjectSelection::Affiliation(decode_affiliation(affiliation)?)
            }
            None => return Err(invalid_argument("selection")),
        };
        let outcomes =
            resume_project::execute(resume_project::ResumeProject { selection }, &self.state.db)
                .await
                .map_err(resume_project_status)?;
        self.publish_if_changed(&outcomes);
        Ok(Response::new(ResumeProjectResponse {
            outcomes: outcomes.iter().map(encode_outcome).collect(),
        }))
    }

    async fn unmanage_project(
        &self,
        request: Request<UnmanageProjectRequest>,
    ) -> Result<Response<UnmanageProjectResponse>, Status> {
        let project_id = decode_project_id(request.into_inner().project_id)?;
        let outcome = self.set_management(project_id, false).await?;
        Ok(Response::new(UnmanageProjectResponse {
            outcome: Some(outcome),
        }))
    }

    async fn manage_project(
        &self,
        request: Request<ManageProjectRequest>,
    ) -> Result<Response<ManageProjectResponse>, Status> {
        let project_id = decode_project_id(request.into_inner().project_id)?;
        let outcome = self.set_management(project_id, true).await?;
        Ok(Response::new(ManageProjectResponse {
            outcome: Some(outcome),
        }))
    }

    async fn set_project_appearance(
        &self,
        request: Request<SetProjectAppearanceRequest>,
    ) -> Result<Response<SetProjectAppearanceResponse>, Status> {
        let request = request.into_inner();
        let project_id = decode_project_id(request.project_id)?;
        let terminal_tab_title =
            mimux_wire::decode_project_terminal_tab_title(request.terminal_tab_title)
                .map_err(|_| invalid_argument("terminal_tab_title"))?;
        let icon = ProjectIcon::try_new(request.icon).map_err(|_| invalid_argument("icon"))?;
        let color_override = request
            .color_override
            .map(|value| ProjectColor::try_new(&value))
            .transpose()
            .map_err(|_| invalid_argument("color_override"))?;
        set_project_appearance::execute(
            set_project_appearance::SetProjectAppearance {
                project_id,
                icon,
                color_override,
                terminal_tab_title,
            },
            &self.state.db,
        )
        .await
        .map_err(set_project_appearance_status)?;
        self.publish_project_catalog_change();
        Ok(Response::new(SetProjectAppearanceResponse {}))
    }

    async fn create_project_terminal_sessions(
        &self,
        request: Request<CreateProjectTerminalSessionsRequest>,
    ) -> Result<Response<CreateProjectTerminalSessionsResponse>, Status> {
        let request = request.into_inner();
        let session_names = decode_session_names(request.session_names)?;
        let project_id = decode_project_id(request.project_id)?;
        let selection =
            ProjectTerminalSessionSelection::try_new(session_names.clone()).map_err(|_| {
                status(
                    Code::InvalidArgument,
                    "terminal session selection is invalid",
                    error_detail(ErrorReason::InvalidSessionSelection),
                )
            })?;
        if let Some(host) = request.host {
            let host = RemoteHost::try_new(host).map_err(|_| invalid_argument("host"))?;
            let remote_hosts = &self.state.remote_hosts;
            // Decided before the host lock, which a scan of a silent host holds for seconds.
            remote_host_admission::admit(&host, &remote_hosts.snapshot())
                .map_err(|error| unavailable_hosts::admission_refused(remote_hosts, error))?;
            let _host_operation = remote_hosts.lock_host_operation(&host).await;
            let contact_started_at = Instant::now();
            let created = create_remote_project_terminal_sessions::execute(
                create_remote_project_terminal_sessions::CreateRemoteProjectTerminalSessions {
                    project_id,
                    host: host.clone(),
                    session_names: selection,
                },
                &self.state.db,
                &remote_hosts.snapshot(),
                &remote_hosts.client,
            )
            .await;
            if let Err(error) = created {
                return Err(
                    remote_creation_status(remote_hosts, &host, contact_started_at, error).await,
                );
            }
            remote_hosts.record_created(&host, &session_names);
            remote_hosts
                .observe_sign_of_life(&host, RemoteHostSignOfLife::RemoteOperationSucceeded);
            remote_hosts.request_listing();
            return Ok(Response::new(CreateProjectTerminalSessionsResponse {}));
        }
        create_project_terminal_sessions::execute(
            create_project_terminal_sessions::CreateProjectTerminalSessions {
                project_id,
                session_names: selection,
            },
            &self.state.db,
            &self.state.file_system,
            self.state.terminal.clone(),
        )
        .await
        .map_err(|error| {
            create_project_terminal_sessions_status(
                error,
                self.state.local_machine.as_remote_host(),
            )
        })?;
        Ok(Response::new(CreateProjectTerminalSessionsResponse {}))
    }
}

fn decode_update_project(
    request: UpdateProjectRequest,
) -> Result<update_project::UpdateProject, Status> {
    let project_id = decode_project_id(request.project_id)?;
    let changes = request.changes.ok_or_else(|| invalid_argument("changes"))?;
    let changes = ProjectChanges::try_from(changes).map_err(decode_error_status)?;
    let acknowledged_warnings =
        decode_project_update_warnings(&request.acknowledged_warnings, "acknowledged_warnings")
            .map_err(|_| invalid_argument("acknowledged_warnings"))?;

    Ok(update_project::UpdateProject {
        project_id,
        changes,
        acknowledged_warnings,
    })
}

fn decode_error_status(error: DecodeModelError) -> Status {
    invalid_argument(error.field())
}

fn decode_project_id(value: String) -> Result<ProjectId, Status> {
    ProjectId::try_new(value).map_err(|_| invalid_argument("project_id"))
}

fn decode_affiliation(value: i32) -> Result<mimux_models::ProjectAffiliation, Status> {
    mimux_wire::decode_project_affiliation(value, "affiliation").map_err(decode_error_status)
}

fn encode_outcome(outcome: &ProjectOutcome) -> mimux_wire::pb::ProjectStateOutcome {
    mimux_wire::pb::ProjectStateOutcome {
        project_id: outcome.project_id.to_string(),
        outcome: i32::from(match outcome.outcome {
            ProjectStateOutcome::Changed => ProjectStateOutcomeKind::Changed,
            ProjectStateOutcome::Unchanged => ProjectStateOutcomeKind::Unchanged,
            ProjectStateOutcome::Held => ProjectStateOutcomeKind::Held,
        }),
    }
}

fn decode_session_names(values: Vec<String>) -> Result<Vec<SessionName>, Status> {
    values
        .into_iter()
        .map(|value| {
            let session_name =
                SessionName::try_new(value).map_err(|_| invalid_argument("session_names"))?;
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
        CreateProjectError::ProfileNotFound(id) => super::profile_not_found(id),
        CreateProjectError::ProfileProjectLimitReached => status(
            Code::ResourceExhausted,
            "profile project limit reached",
            error_detail(ErrorReason::ProfileProjectLimitReached),
        ),
        CreateProjectError::AlreadyExists => status(
            Code::AlreadyExists,
            "project identity or metadata already exists",
            error_detail(ErrorReason::ProjectMetadataConflict),
        ),
        CreateProjectError::TerminalLayoutNotFound => status(
            Code::NotFound,
            "selected terminal layout was not found",
            error_detail(ErrorReason::NotFound),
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
        UpdateProjectError::NoChanges => invalid_argument("changes"),
        UpdateProjectError::WarningsUnacknowledged { warnings } => status(
            Code::FailedPrecondition,
            "project update warnings must be acknowledged",
            ErrorDetail {
                project_update_warnings: encode_project_update_warnings(&warnings),
                ..error_detail(ErrorReason::ProjectUpdateWarningsUnacknowledged)
            },
        ),
        UpdateProjectError::TerminalLayoutNotFound => status(
            Code::NotFound,
            "selected terminal layout was not found",
            error_detail(ErrorReason::NotFound),
        ),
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

fn set_project_management_status(error: SetProjectManagementError) -> Status {
    match error {
        SetProjectManagementError::NotFound { project_id } => project_not_found(project_id),
        SetProjectManagementError::Unexpected(error) => unexpected(
            "changing project management failed",
            &error,
            "project management could not be changed",
        ),
    }
}

fn pause_project_status(error: PauseProjectError) -> Status {
    match error {
        PauseProjectError::NotFound { project_id } => project_not_found(project_id),
        PauseProjectError::Unexpected(error) => unexpected(
            "pausing project failed",
            &error,
            "project could not be paused",
        ),
    }
}

fn resume_project_status(error: ResumeProjectError) -> Status {
    match error {
        ResumeProjectError::NotFound { project_id } => project_not_found(project_id),
        ResumeProjectError::Unexpected(error) => unexpected(
            "resuming project failed",
            &error,
            "project could not be resumed",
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

/// Answers a failed creation on `host`: one refused or not reached there with the host's state,
/// recording a host `ssh` did not reach, and others as on this machine.
async fn remote_creation_status(
    remote_hosts: &RemoteHosts,
    host: &RemoteHost,
    contact_started_at: Instant,
    error: CreateProjectTerminalSessionsError,
) -> Status {
    match error {
        CreateProjectTerminalSessionsError::HostUnavailable(unavailable) => {
            unavailable_hosts::refused(remote_hosts, *unavailable)
        }
        CreateProjectTerminalSessionsError::Creation {
            project_id,
            session_name,
            created_session_names,
            source:
                ProjectTerminalSessionCreationError::Terminal(TerminalClientError::HostUnreachable {
                    failure,
                    error,
                }),
        } => match unavailable_hosts::record_unreachable(
            remote_hosts,
            host,
            contact_started_at,
            failure,
            &error,
        )
        .await
        {
            Some(unavailable) => host_unavailable_status_with(
                unavailable,
                ErrorDetail {
                    project_id: Some(project_id.into_inner()),
                    session_name: Some(session_name.into()),
                    created_session_names: created_session_names
                        .into_iter()
                        .map(String::from)
                        .collect(),
                    ..ErrorDetail::default()
                },
            ),
            None => create_project_terminal_sessions_status(
                CreateProjectTerminalSessionsError::Creation {
                    project_id,
                    session_name,
                    created_session_names,
                    source: ProjectTerminalSessionCreationError::Terminal(
                        TerminalClientError::HostUnreachable { failure, error },
                    ),
                },
                host,
            ),
        },
        error => create_project_terminal_sessions_status(error, host),
    }
}

/// Answers a failed creation on `machine`, the one the request asked to start the sessions on.
fn create_project_terminal_sessions_status(
    error: CreateProjectTerminalSessionsError,
    machine: &RemoteHost,
) -> Status {
    match error {
        CreateProjectTerminalSessionsError::CheckoutMissing {
            project_id,
            directory,
            host,
        } => project_checkout_missing_status(
            project_id,
            &directory,
            host.as_ref().unwrap_or(machine),
        ),
        error @ CreateProjectTerminalSessionsError::CheckoutUnreadable { .. } => logged_status(
            "reading the project's directory failed",
            &ErrorChain(&error),
            Code::Unavailable,
            "the project's directory could not be read",
            error_detail(ErrorReason::TerminalUnavailable),
        ),
        CreateProjectTerminalSessionsError::ProjectNotFound { project_id } => {
            project_not_found(project_id)
        }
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
        CreateProjectTerminalSessionsError::UnknownHost(_) => invalid_argument("host"),
        CreateProjectTerminalSessionsError::HostUnavailable(unavailable) => {
            host_unavailable_status(*unavailable)
        }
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
                ProjectTerminalSessionCreationError::Terminal(
                    mimux_application::ports::TerminalClientError::AlreadyExists { .. }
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
                    &ErrorChain(&source),
                    Code::Unavailable,
                    "project terminal sessions could not be created",
                    detail,
                )
            }
        }
    }
}
