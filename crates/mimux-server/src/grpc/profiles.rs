use mimux_application::profiles::{
    add_profile_projects::{self, AddProfileProjectsError},
    create_profile::{self, CreateProfileError},
    delete_profile::{self, DeleteProfileError},
    delete_profile_project::{self, DeleteProfileProjectError},
    get_active_profile::{self, GetActiveProfileError},
    get_profile::{self, GetProfileError},
    list_profiles::{self, ListProfilesError},
    move_profile_project::{self, MoveProfileProjectError},
    set_active_profile::{self, SetActiveProfileError},
    set_profile_file_filter::{self, SetProfileFileFilterError},
    update_profile::{self, UpdateProfileError},
    update_profile_appearance::{self, UpdateProfileAppearanceError},
    update_profile_terminal_layout::{self, UpdateProfileTerminalLayoutError},
};
use mimux_models::{ProfileName, ProjectId, profiles::update::ObservedChange};
use mimux_wire::{
    PROFILE_NAME_PATH, PROFILE_PROJECTS_PATH, decode_profile_file_filter,
    decode_project_move_direction,
    pb::{
        AddProfileProjectsRequest, AddProfileProjectsResponse, CreateProfileRequest,
        CreateProfileResponse, DeleteProfileProjectRequest, DeleteProfileProjectResponse,
        DeleteProfileRequest, DeleteProfileResponse, ErrorDetail, ErrorReason,
        GetActiveProfileRequest, GetActiveProfileResponse, GetProfileRequest, GetProfileResponse,
        ListProfilesRequest, ListProfilesResponse, MoveProfileProjectRequest,
        MoveProfileProjectResponse, ProfileChanges, ProfilePreconditions, SetActiveProfileRequest,
        SetActiveProfileResponse, SetProfileFileFilterRequest, SetProfileFileFilterResponse,
        UpdateProfileAppearanceRequest, UpdateProfileAppearanceResponse, UpdateProfileRequest,
        UpdateProfileResponse, profile_service_server::ProfileService,
    },
};
use tonic::{Code, Request, Response, Status};

use crate::{
    grpc::{
        acquire_database_connection, decode_profile_id, error_detail, invalid_argument,
        logged_status, profile_not_found, status,
    },
    state::{AppState, CommittedChange},
};

#[derive(Clone)]
pub(super) struct ProfileApi {
    state: AppState,
}

impl ProfileApi {
    pub(super) const fn new(state: AppState) -> Self {
        Self { state }
    }

    fn publish_profile_settings_change(&self) {
        self.state
            .committed_changes
            .publish(CommittedChange::ProfileSettings);
    }
}

#[tonic::async_trait]
impl ProfileService for ProfileApi {
    async fn ensure_active_profile(
        &self,
        _request: Request<mimux_wire::pb::EnsureActiveProfileRequest>,
    ) -> Result<Response<mimux_wire::pb::EnsureActiveProfileResponse>, Status> {
        use mimux_application::profiles::ensure_active_profile::{self, EnsureActiveProfile};
        let mut connection = acquire_database_connection(&self.state.database).await?;
        let profile_id = ensure_active_profile::execute(EnsureActiveProfile, &mut connection)
            .await
            .map_err(|error| {
                logged_status(
                    "initializing workspace failed",
                    &error,
                    Code::Internal,
                    "workspace could not be initialized",
                    error_detail(ErrorReason::Unexpected),
                )
            })?;
        self.publish_profile_settings_change();
        Ok(Response::new(mimux_wire::pb::EnsureActiveProfileResponse {
            profile_id: *profile_id.as_ref(),
        }))
    }

    async fn update_profile_terminal_layout(
        &self,
        request: Request<mimux_wire::pb::UpdateProfileTerminalLayoutRequest>,
    ) -> Result<Response<mimux_wire::pb::UpdateProfileTerminalLayoutResponse>, Status> {
        let request = request.into_inner();
        let decode = |value: Option<mimux_wire::pb::ProfileTerminalLayout>, field| {
            value
                .ok_or_else(|| invalid_argument(field))?
                .terminal_layout_id
                .map(mimux_models::terminal_layout::TerminalLayoutId::try_new)
                .transpose()
                .map_err(|_| invalid_argument(field))
        };
        let command = update_profile_terminal_layout::UpdateProfileTerminalLayout {
            profile_id: decode_profile_id(request.profile_id)?,
            layout: decode(request.terminal_layout, "terminal_layout")?,
            observed: decode(request.terminal_layout_observed, "terminal_layout_observed")?,
        };
        let mut connection = acquire_database_connection(&self.state.database).await?;
        update_profile_terminal_layout::execute(command, &mut connection)
            .await
            .map_err(update_profile_terminal_layout_status)?;
        self.publish_profile_settings_change();
        Ok(Response::new(
            mimux_wire::pb::UpdateProfileTerminalLayoutResponse {},
        ))
    }

    async fn update_profile_appearance(
        &self,
        request: Request<UpdateProfileAppearanceRequest>,
    ) -> Result<Response<UpdateProfileAppearanceResponse>, Status> {
        let request = request.into_inner();
        let command = update_profile_appearance::UpdateProfileAppearance {
            profile_id: decode_profile_id(request.profile_id)?,
            appearance: request
                .appearance
                .ok_or_else(|| invalid_argument("appearance"))?
                .try_into()
                .map_err(|_| invalid_argument("appearance"))?,
            appearance_observed: request
                .appearance_observed
                .ok_or_else(|| invalid_argument("appearance_observed"))?
                .try_into()
                .map_err(|_| invalid_argument("appearance_observed"))?,
        };
        let mut connection = acquire_database_connection(&self.state.database).await?;
        update_profile_appearance::execute(command, &mut connection)
            .await
            .map_err(update_profile_appearance_status)?;
        self.publish_profile_settings_change();
        Ok(Response::new(UpdateProfileAppearanceResponse {}))
    }

    async fn list_profiles(
        &self,
        _: Request<ListProfilesRequest>,
    ) -> Result<Response<ListProfilesResponse>, Status> {
        let mut connection = acquire_database_connection(&self.state.database).await?;
        let profiles = list_profiles::execute(list_profiles::ListProfiles, &mut connection)
            .await
            .map_err(list_profiles_status)?;
        Ok(Response::new(ListProfilesResponse::from(
            profiles.as_slice(),
        )))
    }

    async fn get_active_profile(
        &self,
        _: Request<GetActiveProfileRequest>,
    ) -> Result<Response<GetActiveProfileResponse>, Status> {
        let mut connection = acquire_database_connection(&self.state.database).await?;
        let profile =
            get_active_profile::execute(get_active_profile::GetActiveProfile, &mut connection)
                .await
                .map_err(get_active_profile_status)?;
        Ok(Response::new(GetActiveProfileResponse {
            profile: Some((&profile).into()),
        }))
    }

    async fn get_profile(
        &self,
        request: Request<GetProfileRequest>,
    ) -> Result<Response<GetProfileResponse>, Status> {
        let profile_id = decode_profile_id(request.into_inner().profile_id)?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        let profile = get_profile::execute(get_profile::GetProfile { profile_id }, &mut connection)
            .await
            .map_err(get_profile_status)?;
        Ok(Response::new(GetProfileResponse {
            profile: Some((&profile).into()),
        }))
    }

    async fn create_profile(
        &self,
        request: Request<CreateProfileRequest>,
    ) -> Result<Response<CreateProfileResponse>, Status> {
        let profile_name = decode_profile_name(request.into_inner().profile_name)?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        let profile_id = create_profile::execute(
            create_profile::CreateProfile { profile_name },
            &mut connection,
        )
        .await
        .map_err(create_profile_status)?;
        self.publish_profile_settings_change();
        Ok(Response::new(CreateProfileResponse {
            profile_id: *profile_id.as_ref(),
        }))
    }

    async fn update_profile(
        &self,
        request: Request<UpdateProfileRequest>,
    ) -> Result<Response<UpdateProfileResponse>, Status> {
        let command = decode_update_profile(request.into_inner())?;
        let change = if command.projects.is_some() {
            CommittedChange::ProfileMembership(command.profile_id)
        } else {
            CommittedChange::ProfileSettings
        };
        let mut connection = acquire_database_connection(&self.state.database).await?;
        update_profile::execute(command, &mut connection)
            .await
            .map_err(update_profile_status)?;
        self.state.committed_changes.publish(change);
        Ok(Response::new(UpdateProfileResponse {}))
    }

    async fn move_profile_project(
        &self,
        request: Request<MoveProfileProjectRequest>,
    ) -> Result<Response<MoveProfileProjectResponse>, Status> {
        let request = request.into_inner();
        let profile_id = decode_profile_id(request.profile_id)?;
        let command = move_profile_project::MoveProfileProject {
            profile_id,
            project_id: decode_project_id(request.project_id, "project_id")?,
            position: request.position,
            direction: decode_project_move_direction(request.direction)
                .map_err(|_| invalid_argument("direction"))?,
            adjacent_project_id: decode_project_id(
                request.adjacent_project_id,
                "adjacent_project_id",
            )?,
        };
        let mut connection = acquire_database_connection(&self.state.database).await?;
        move_profile_project::execute(command, &mut connection)
            .await
            .map_err(move_profile_project_status)?;
        self.state
            .committed_changes
            .publish(CommittedChange::ProfileMembership(profile_id));
        Ok(Response::new(MoveProfileProjectResponse {}))
    }

    async fn delete_profile(
        &self,
        request: Request<DeleteProfileRequest>,
    ) -> Result<Response<DeleteProfileResponse>, Status> {
        let profile_id = decode_profile_id(request.into_inner().profile_id)?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        delete_profile::execute(
            delete_profile::DeleteProfile { profile_id },
            &mut connection,
        )
        .await
        .map_err(delete_profile_status)?;
        self.state
            .committed_changes
            .publish(CommittedChange::ProfileMembership(profile_id));
        Ok(Response::new(DeleteProfileResponse {}))
    }

    async fn set_profile_file_filter(
        &self,
        request: Request<SetProfileFileFilterRequest>,
    ) -> Result<Response<SetProfileFileFilterResponse>, Status> {
        let request = request.into_inner();
        let command = set_profile_file_filter::SetProfileFileFilter {
            profile_id: decode_profile_id(request.profile_id)?,
            file_filter: decode_profile_file_filter(request.file_filter)
                .map_err(|_| invalid_argument("file_filter"))?,
        };
        let mut connection = acquire_database_connection(&self.state.database).await?;
        set_profile_file_filter::execute(command, &mut connection)
            .await
            .map_err(set_profile_file_filter_status)?;
        self.publish_profile_settings_change();
        Ok(Response::new(SetProfileFileFilterResponse {}))
    }

    async fn delete_profile_project(
        &self,
        request: Request<DeleteProfileProjectRequest>,
    ) -> Result<Response<DeleteProfileProjectResponse>, Status> {
        let request = request.into_inner();
        let profile_id = decode_profile_id(request.profile_id)?;
        let command = delete_profile_project::DeleteProfileProject {
            profile_id,
            project_id: decode_project_id(request.project_id, "project_id")?,
        };
        let mut connection = acquire_database_connection(&self.state.database).await?;
        delete_profile_project::execute(command, &mut connection)
            .await
            .map_err(delete_profile_project_status)?;
        self.state
            .committed_changes
            .publish(CommittedChange::ProfileMembership(profile_id));
        Ok(Response::new(DeleteProfileProjectResponse {}))
    }

    async fn add_profile_projects(
        &self,
        request: Request<AddProfileProjectsRequest>,
    ) -> Result<Response<AddProfileProjectsResponse>, Status> {
        let request = request.into_inner();
        let project_ids = request
            .project_ids
            .into_iter()
            .map(|project_id| decode_project_id(project_id, "project_ids"))
            .collect::<Result<Vec<_>, _>>()?;
        let profile_id = decode_profile_id(request.profile_id)?;
        let command = add_profile_projects::AddProfileProjects {
            profile_id,
            project_ids,
        };
        let mut connection = acquire_database_connection(&self.state.database).await?;
        add_profile_projects::execute(command, &mut connection)
            .await
            .map_err(add_profile_projects_status)?;
        self.state
            .committed_changes
            .publish(CommittedChange::ProfileMembership(profile_id));
        Ok(Response::new(AddProfileProjectsResponse {}))
    }

    async fn set_active_profile(
        &self,
        request: Request<SetActiveProfileRequest>,
    ) -> Result<Response<SetActiveProfileResponse>, Status> {
        let profile_id = decode_profile_id(request.into_inner().profile_id)?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        set_active_profile::execute(
            set_active_profile::SetActiveProfile { profile_id },
            &mut connection,
        )
        .await
        .map_err(set_active_profile_status)?;
        self.publish_profile_settings_change();
        Ok(Response::new(SetActiveProfileResponse {}))
    }
}

fn decode_profile_name(value: String) -> Result<ProfileName, Status> {
    ProfileName::try_new(value).map_err(|_| invalid_argument("profile_name"))
}

fn decode_project_id(value: String, field: &'static str) -> Result<ProjectId, Status> {
    ProjectId::try_new(value).map_err(|_| invalid_argument(field))
}

fn decode_update_profile(
    request: UpdateProfileRequest,
) -> Result<update_profile::UpdateProfile, Status> {
    let paths = request
        .update_mask
        .ok_or_else(|| invalid_argument("update_mask"))?
        .paths;
    let mut changes = request.changes.unwrap_or_default();
    let mut preconditions = request.preconditions.unwrap_or_default();
    let mut name = None;
    let mut projects = None;
    for path in &paths {
        match path.as_str() {
            PROFILE_NAME_PATH if name.is_none() => {
                name = Some(decode_name_change(&mut changes, &mut preconditions)?);
            }
            PROFILE_PROJECTS_PATH if projects.is_none() => {
                projects = Some(decode_projects_change(&mut changes, &mut preconditions)?);
            }
            _ => return Err(invalid_argument("update_mask")),
        }
    }
    if paths.is_empty() {
        return Err(invalid_argument("update_mask"));
    }

    Ok(update_profile::UpdateProfile {
        profile_id: decode_profile_id(request.profile_id)?,
        name,
        projects,
    })
}

fn decode_name_change(
    changes: &mut ProfileChanges,
    preconditions: &mut ProfilePreconditions,
) -> Result<ObservedChange<ProfileName>, Status> {
    let decode = |name: Option<String>, field| {
        name.and_then(|name| ProfileName::try_new(name).ok())
            .ok_or_else(|| invalid_argument(field))
    };
    Ok(ObservedChange {
        observed: decode(preconditions.name.take(), "preconditions.name")?,
        replacement: decode(changes.name.take(), "changes.name")?,
    })
}

fn decode_projects_change(
    changes: &mut ProfileChanges,
    preconditions: &mut ProfilePreconditions,
) -> Result<update_profile::ProfileProjectsUpdate, Status> {
    let project_ids_replacement = changes
        .projects
        .take()
        .ok_or_else(|| invalid_argument("changes.projects"))?
        .project_ids
        .into_iter()
        .map(|project_id| decode_project_id(project_id, "changes.projects.project_ids"))
        .collect::<Result<Vec<_>, _>>()?;
    let project_ids_observed = preconditions
        .projects
        .take()
        .ok_or_else(|| invalid_argument("preconditions.projects"))?
        .project_ids
        .into_iter()
        .map(|project_id| decode_project_id(project_id, "preconditions.projects.project_ids"))
        .collect::<Result<Vec<_>, _>>()?;
    update_profile::ProfileProjectsUpdate::try_new(project_ids_observed, project_ids_replacement)
        .map_err(|_| invalid_argument("projects"))
}

fn list_profiles_status(error: ListProfilesError) -> Status {
    match error {
        ListProfilesError::Unexpected(error) => logged_status(
            "listing profiles failed",
            &error,
            Code::Internal,
            "profiles could not be loaded",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn get_active_profile_status(error: GetActiveProfileError) -> Status {
    match error {
        GetActiveProfileError::NoActiveProfile => status(
            Code::NotFound,
            "no active profile",
            error_detail(ErrorReason::NotFound),
        ),
        GetActiveProfileError::Unexpected(error) => logged_status(
            "loading active profile failed",
            &error,
            Code::Internal,
            "active profile could not be loaded",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn get_profile_status(error: GetProfileError) -> Status {
    match error {
        GetProfileError::NotFound(profile_id) => profile_not_found(profile_id),
        GetProfileError::Unexpected(error) => logged_status(
            "loading profile failed",
            &error,
            Code::Internal,
            "profile could not be loaded",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn profile_already_exists(profile_name: &ProfileName) -> Status {
    status(
        Code::AlreadyExists,
        "profile already exists",
        ErrorDetail {
            profile_name: Some(profile_name.to_string()),
            ..error_detail(ErrorReason::ProfileAlreadyExists)
        },
    )
}

fn create_profile_status(error: CreateProfileError) -> Status {
    match error {
        CreateProfileError::AppearancesExhausted => status(
            Code::ResourceExhausted,
            "all profile appearances are in use",
            error_detail(ErrorReason::ProfileAppearancesExhausted),
        ),
        CreateProfileError::AlreadyExists(profile_name) => profile_already_exists(&profile_name),
        CreateProfileError::Unexpected(error) => logged_status(
            "creating profile failed",
            &error,
            Code::Internal,
            "profile could not be created",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn update_profile_appearance_status(error: UpdateProfileAppearanceError) -> Status {
    match error {
        UpdateProfileAppearanceError::NotFound(profile_id) => profile_not_found(profile_id),
        UpdateProfileAppearanceError::Conflict => status(
            Code::Aborted,
            "profile appearance changed",
            error_detail(ErrorReason::ProfileAppearanceConflict),
        ),
        UpdateProfileAppearanceError::InUse(profile_name) => status(
            Code::AlreadyExists,
            "profile appearance is in use",
            ErrorDetail {
                profile_name: Some(profile_name.to_string()),
                ..error_detail(ErrorReason::ProfileAppearanceInUse)
            },
        ),
        UpdateProfileAppearanceError::Unexpected(error) => logged_status(
            "updating profile appearance failed",
            &error,
            Code::Internal,
            "profile appearance could not be updated",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn update_profile_terminal_layout_status(error: UpdateProfileTerminalLayoutError) -> Status {
    match error {
        UpdateProfileTerminalLayoutError::ProfileNotFound(id) => profile_not_found(id),
        UpdateProfileTerminalLayoutError::LayoutNotFound => status(
            Code::NotFound,
            "terminal layout was not found",
            error_detail(ErrorReason::NotFound),
        ),
        UpdateProfileTerminalLayoutError::Conflict => status(
            Code::Aborted,
            "profile layout changed",
            error_detail(ErrorReason::ProfileLayoutConflict),
        ),
        UpdateProfileTerminalLayoutError::Unexpected(error) => logged_status(
            "updating profile layout failed",
            &error,
            Code::Internal,
            "profile layout could not be updated",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn update_profile_status(error: UpdateProfileError) -> Status {
    match error {
        UpdateProfileError::ProfileNotFound(profile_id) => profile_not_found(profile_id),
        UpdateProfileError::ProjectNotFound(project_id) => status(
            Code::NotFound,
            "project was not found",
            ErrorDetail {
                project_id: Some(project_id.to_string()),
                ..error_detail(ErrorReason::ProjectNotFound)
            },
        ),
        UpdateProfileError::NameConflict => status(
            Code::Aborted,
            "profile name changed",
            error_detail(ErrorReason::ProfileNameConflict),
        ),
        UpdateProfileError::NameInUse(profile_name) => profile_already_exists(&profile_name),
        UpdateProfileError::ProjectsConflict => status(
            Code::Aborted,
            "profile projects changed",
            error_detail(ErrorReason::ProjectOrderConflict),
        ),
        UpdateProfileError::ProjectLimitReached => status(
            Code::ResourceExhausted,
            "profile project limit reached",
            error_detail(ErrorReason::ProfileProjectLimitReached),
        ),
        UpdateProfileError::TerminalTabLimitReached => status(
            Code::ResourceExhausted,
            "profile terminal tab limit reached",
            error_detail(ErrorReason::ProfileTerminalCapacityReached),
        ),
        UpdateProfileError::Unexpected(error) => logged_status(
            "updating profile failed",
            &error,
            Code::Internal,
            "profile could not be updated",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn move_profile_project_status(error: MoveProfileProjectError) -> Status {
    match error {
        MoveProfileProjectError::ProjectNotFound {
            profile_id,
            project_id,
        } => status(
            Code::NotFound,
            "profile project was not found",
            ErrorDetail {
                profile_id: Some(*profile_id.as_ref()),
                project_id: Some(project_id.to_string()),
                ..error_detail(ErrorReason::ProfileProjectNotFound)
            },
        ),
        MoveProfileProjectError::Conflict => status(
            Code::Aborted,
            "profile project order changed",
            error_detail(ErrorReason::ProjectOrderConflict),
        ),
        MoveProfileProjectError::Unexpected(error) => logged_status(
            "moving profile project failed",
            &error,
            Code::Internal,
            "profile project could not be moved",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn delete_profile_status(error: DeleteProfileError) -> Status {
    match error {
        DeleteProfileError::ProfileNotFound(profile_id) => profile_not_found(profile_id),
        DeleteProfileError::Unexpected(error) => logged_status(
            "deleting profile failed",
            &error,
            Code::Internal,
            "profile could not be deleted",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn set_profile_file_filter_status(error: SetProfileFileFilterError) -> Status {
    match error {
        SetProfileFileFilterError::ProfileNotFound(profile_id) => profile_not_found(profile_id),
        SetProfileFileFilterError::Unexpected(error) => logged_status(
            "setting profile file filter failed",
            &error,
            Code::Internal,
            "profile file filter could not be set",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn delete_profile_project_status(error: DeleteProfileProjectError) -> Status {
    match error {
        DeleteProfileProjectError::ProjectNotFound {
            profile_id,
            project_id,
        } => status(
            Code::NotFound,
            "profile project was not found",
            ErrorDetail {
                profile_id: Some(*profile_id.as_ref()),
                project_id: Some(project_id.to_string()),
                ..error_detail(ErrorReason::ProfileProjectNotFound)
            },
        ),
        DeleteProfileProjectError::Unexpected(error) => logged_status(
            "deleting profile project failed",
            &error,
            Code::Internal,
            "profile project could not be deleted",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn add_profile_projects_status(error: AddProfileProjectsError) -> Status {
    match error {
        AddProfileProjectsError::ProfileNotFound(profile_id) => profile_not_found(profile_id),
        AddProfileProjectsError::ProjectLimitReached => status(
            Code::ResourceExhausted,
            "profile project limit reached",
            error_detail(ErrorReason::ProfileProjectLimitReached),
        ),
        AddProfileProjectsError::TerminalTabLimitReached => status(
            Code::ResourceExhausted,
            "profile terminal tab limit reached",
            error_detail(ErrorReason::ProfileTerminalCapacityReached),
        ),
        AddProfileProjectsError::Unexpected(error) => logged_status(
            "adding profile projects failed",
            &error,
            Code::Internal,
            "profile projects could not be added",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn set_active_profile_status(error: SetActiveProfileError) -> Status {
    match error {
        SetActiveProfileError::ProfileNotFound(profile_id) => profile_not_found(profile_id),
        SetActiveProfileError::Unexpected(error) => logged_status(
            "setting active profile failed",
            &error,
            Code::Internal,
            "active profile could not be set",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}
