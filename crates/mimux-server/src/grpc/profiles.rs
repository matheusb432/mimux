use mimux_application::profiles::{
    add_profile_projects::{self, AddProfileProjectsError},
    create_profile::{self, CreateProfileError},
    delete_profile::{self, DeleteProfileError},
    delete_profile_project::{self, DeleteProfileProjectError},
    get_profiles::{self, GetProfilesError},
    move_profile_project::{self, MoveProfileProjectError},
    set_active_profile::{self, SetActiveProfileError},
    set_profile_file_filter::{self, SetProfileFileFilterError},
};
use mimux_models::{ProfileName, ProjectId};
use mimux_wire::{
    decode_profile_file_filter, decode_project_move_direction,
    v1::{
        AddProfileProjectsRequest, AddProfileProjectsResponse, CreateProfileRequest,
        CreateProfileResponse, DeleteProfileProjectRequest, DeleteProfileProjectResponse,
        DeleteProfileRequest, DeleteProfileResponse, ErrorDetail, ErrorReason, ListProfilesRequest,
        ListProfilesResponse, MoveProfileProjectRequest, MoveProfileProjectResponse,
        SetActiveProfileRequest, SetActiveProfileResponse, SetProfileFileFilterRequest,
        SetProfileFileFilterResponse, profile_service_server::ProfileService,
    },
};
use tonic::{Code, Request, Response, Status};

use crate::{
    grpc::{error_detail, invalid_argument, logged_status, status},
    state::AppState,
};

#[derive(Clone)]
pub(super) struct ProfileApi {
    state: AppState,
}

impl ProfileApi {
    pub(super) const fn new(state: AppState) -> Self {
        Self { state }
    }
}

#[tonic::async_trait]
impl ProfileService for ProfileApi {
    async fn list_profiles(
        &self,
        _: Request<ListProfilesRequest>,
    ) -> Result<Response<ListProfilesResponse>, Status> {
        let profiles = get_profiles::execute(get_profiles::GetProfiles, &self.state.database)
            .await
            .map_err(get_profiles_status)?;
        Ok(Response::new(ListProfilesResponse::from(&profiles)))
    }

    async fn create_profile(
        &self,
        request: Request<CreateProfileRequest>,
    ) -> Result<Response<CreateProfileResponse>, Status> {
        let profile_name = decode_profile_name(request.into_inner().profile_name)?;
        create_profile::execute(
            create_profile::CreateProfile { profile_name },
            &self.state.database,
        )
        .await
        .map_err(create_profile_status)?;
        Ok(Response::new(CreateProfileResponse {}))
    }

    async fn move_profile_project(
        &self,
        request: Request<MoveProfileProjectRequest>,
    ) -> Result<Response<MoveProfileProjectResponse>, Status> {
        let request = request.into_inner();
        move_profile_project::execute(
            move_profile_project::MoveProfileProject {
                profile_name: decode_profile_name(request.profile_name)?,
                project_id: decode_project_id(request.project_id, "project_id")?,
                position: request.position,
                direction: decode_project_move_direction(request.direction)
                    .map_err(|_| invalid_argument("direction"))?,
                adjacent_project_id: decode_project_id(
                    request.adjacent_project_id,
                    "adjacent_project_id",
                )?,
            },
            &self.state.database,
        )
        .await
        .map_err(move_profile_project_status)?;
        Ok(Response::new(MoveProfileProjectResponse {}))
    }

    async fn delete_profile(
        &self,
        request: Request<DeleteProfileRequest>,
    ) -> Result<Response<DeleteProfileResponse>, Status> {
        let profile_name = decode_profile_name(request.into_inner().profile_name)?;
        delete_profile::execute(
            delete_profile::DeleteProfile { profile_name },
            &self.state.database,
        )
        .await
        .map_err(delete_profile_status)?;
        Ok(Response::new(DeleteProfileResponse {}))
    }

    async fn set_profile_file_filter(
        &self,
        request: Request<SetProfileFileFilterRequest>,
    ) -> Result<Response<SetProfileFileFilterResponse>, Status> {
        let request = request.into_inner();
        set_profile_file_filter::execute(
            set_profile_file_filter::SetProfileFileFilter {
                profile_name: decode_profile_name(request.profile_name)?,
                file_filter: decode_profile_file_filter(request.file_filter)
                    .map_err(|_| invalid_argument("file_filter"))?,
            },
            &self.state.database,
        )
        .await
        .map_err(set_profile_file_filter_status)?;
        Ok(Response::new(SetProfileFileFilterResponse {}))
    }

    async fn delete_profile_project(
        &self,
        request: Request<DeleteProfileProjectRequest>,
    ) -> Result<Response<DeleteProfileProjectResponse>, Status> {
        let request = request.into_inner();
        delete_profile_project::execute(
            delete_profile_project::DeleteProfileProject {
                profile_name: decode_profile_name(request.profile_name)?,
                project_id: decode_project_id(request.project_id, "project_id")?,
            },
            &self.state.database,
        )
        .await
        .map_err(delete_profile_project_status)?;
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
        add_profile_projects::execute(
            add_profile_projects::AddProfileProjects {
                profile_name: decode_profile_name(request.profile_name)?,
                project_ids,
            },
            &self.state.database,
        )
        .await
        .map_err(add_profile_projects_status)?;
        Ok(Response::new(AddProfileProjectsResponse {}))
    }

    async fn set_active_profile(
        &self,
        request: Request<SetActiveProfileRequest>,
    ) -> Result<Response<SetActiveProfileResponse>, Status> {
        let profile_name = decode_profile_name(request.into_inner().profile_name)?;
        set_active_profile::execute(
            set_active_profile::SetActiveProfile { profile_name },
            &self.state.database,
        )
        .await
        .map_err(set_active_profile_status)?;
        Ok(Response::new(SetActiveProfileResponse {}))
    }
}

fn decode_profile_name(value: String) -> Result<ProfileName, Status> {
    ProfileName::try_new(value).map_err(|_| invalid_argument("profile_name"))
}

fn decode_project_id(value: String, field: &'static str) -> Result<ProjectId, Status> {
    ProjectId::try_new(value).map_err(|_| invalid_argument(field))
}

fn get_profiles_status(error: GetProfilesError) -> Status {
    match error {
        GetProfilesError::Unexpected(error) => logged_status(
            "listing profiles failed",
            &error,
            Code::Internal,
            "profiles could not be loaded",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn create_profile_status(error: CreateProfileError) -> Status {
    match error {
        CreateProfileError::AlreadyExists(profile_name) => status(
            Code::AlreadyExists,
            "profile already exists",
            ErrorDetail {
                profile_name: Some(profile_name.as_str().to_owned()),
                ..error_detail(ErrorReason::ProfileAlreadyExists)
            },
        ),
        CreateProfileError::Unexpected(error) => logged_status(
            "creating profile failed",
            &error,
            Code::Internal,
            "profile could not be created",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn move_profile_project_status(error: MoveProfileProjectError) -> Status {
    match error {
        MoveProfileProjectError::ProjectNotFound {
            profile_name,
            project_id,
        } => status(
            Code::NotFound,
            "profile project was not found",
            ErrorDetail {
                profile_name: Some(profile_name.as_str().to_owned()),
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
        DeleteProfileError::ProfileNotFound(profile_name) => profile_not_found(profile_name),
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
        SetProfileFileFilterError::ProfileNotFound(profile_name) => profile_not_found(profile_name),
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
            profile_name,
            project_id,
        } => status(
            Code::NotFound,
            "profile project was not found",
            ErrorDetail {
                profile_name: Some(profile_name.as_str().to_owned()),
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
        AddProfileProjectsError::ProfileNotFound(profile_name) => profile_not_found(profile_name),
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
        SetActiveProfileError::ProfileNotFound(profile_name) => profile_not_found(profile_name),
        SetActiveProfileError::Unexpected(error) => logged_status(
            "setting active profile failed",
            &error,
            Code::Internal,
            "active profile could not be set",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn profile_not_found(profile_name: ProfileName) -> Status {
    let profile_name = String::from(profile_name);
    status(
        Code::NotFound,
        "profile was not found",
        ErrorDetail {
            profile_name: Some(profile_name),
            ..error_detail(ErrorReason::ProfileNotFound)
        },
    )
}
