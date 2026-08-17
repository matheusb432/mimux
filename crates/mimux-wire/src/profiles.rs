use mimux_models::{
    Profile, ProfileError, ProfileFileFilter, ProfileName, Profiles, ProfilesError,
    ProjectAppearance, ProjectColor, ProjectIcon, ProjectId, ProjectMoveDirection,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Errors returned by `GET /profiles`.
#[derive(Clone, Debug, Deserialize, Eq, Error, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum GetProfilesApiError {
    #[error("unexpected failure while getting profiles")]
    Unexpected,
}

/// Errors returned by `POST /profiles`.
#[derive(Clone, Debug, Deserialize, Eq, Error, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(tag = "code", content = "details", rename_all = "snake_case")]
pub enum CreateProfileApiError {
    #[error("profile already exists: {profile_name}")]
    AlreadyExists { profile_name: ProfileName },
    #[error("unexpected failure while creating a profile")]
    Unexpected,
}

/// Errors returned by `PATCH /profiles/projects`.
#[derive(Clone, Debug, Deserialize, Eq, Error, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(tag = "code", content = "details", rename_all = "snake_case")]
pub enum MoveProfileProjectApiError {
    #[error("profile project does not exist: {profile_name}/{project_id}")]
    ProjectNotFound {
        profile_name: ProfileName,
        project_id: ProjectId,
    },
    #[error("profile project ordering changed")]
    Conflict,
    #[error("unexpected failure while moving a profile project")]
    Unexpected,
}

/// Errors returned by `DELETE /profiles/{profile_name}`.
#[derive(Clone, Debug, Deserialize, Eq, Error, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(tag = "code", content = "details", rename_all = "snake_case")]
pub enum DeleteProfileApiError {
    #[error("profile does not exist: {profile_name}")]
    ProfileNotFound { profile_name: ProfileName },
    #[error("unexpected failure while deleting a profile")]
    Unexpected,
}

/// Errors returned by `PATCH /profiles/{profile_name}/file-filter`.
#[derive(Clone, Debug, Deserialize, Eq, Error, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(tag = "code", content = "details", rename_all = "snake_case")]
pub enum SetProfileFileFilterApiError {
    #[error("profile does not exist: {profile_name}")]
    ProfileNotFound { profile_name: ProfileName },
    #[error("unexpected failure while setting profile file filter")]
    Unexpected,
}

/// Errors returned by `DELETE /profiles/{profile_name}/projects/{project_id}`.
#[derive(Clone, Debug, Deserialize, Eq, Error, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(tag = "code", content = "details", rename_all = "snake_case")]
pub enum DeleteProfileProjectApiError {
    #[error("profile project does not exist: {profile_name}/{project_id}")]
    ProjectNotFound {
        profile_name: ProfileName,
        project_id: ProjectId,
    },
    #[error("unexpected failure while deleting a profile project")]
    Unexpected,
}

/// Errors returned by `PATCH /profiles/{profile_name}/projects/{project_id}/appearance`.
#[derive(Clone, Debug, Deserialize, Eq, Error, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(tag = "code", content = "details", rename_all = "snake_case")]
pub enum SetProfileProjectAppearanceApiError {
    #[error("profile project does not exist: {profile_name}/{project_id}")]
    ProjectNotFound {
        profile_name: ProfileName,
        project_id: ProjectId,
    },
    #[error("unexpected failure while setting profile project appearance")]
    Unexpected,
}

/// Errors returned by `POST /profiles/{profile_name}/projects`.
#[derive(Clone, Debug, Deserialize, Eq, Error, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(tag = "code", content = "details", rename_all = "snake_case")]
pub enum AddProfileProjectsApiError {
    #[error("profile does not exist: {profile_name}")]
    ProfileNotFound { profile_name: ProfileName },
    #[error("unexpected failure while adding profile projects")]
    Unexpected,
}

/// Errors returned by `POST /profiles/active`.
#[derive(Clone, Debug, Deserialize, Eq, Error, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(tag = "code", content = "details", rename_all = "snake_case")]
pub enum SetActiveProfileApiError {
    #[error("profile does not exist: {profile_name}")]
    ProfileNotFound { profile_name: ProfileName },
    #[error("unexpected failure while setting the active profile")]
    Unexpected,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
pub struct ProfileDto {
    pub profile_name: ProfileName,
    pub project_ids: Vec<ProjectId>,
    pub project_appearances: Vec<ProjectAppearanceDto>,
    pub file_filter: ProfileFileFilter,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
pub struct ProjectAppearanceDto {
    pub project_id: ProjectId,
    pub icon: ProjectIcon,
    pub color: ProjectColor,
    pub color_override: Option<ProjectColor>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
pub struct ProfilesDto {
    pub active_profile_name: Option<ProfileName>,
    pub profiles: Vec<ProfileDto>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
pub struct CreateProfileRequest {
    pub profile_name: ProfileName,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
pub struct AddProfileProjectsRequest {
    pub project_ids: Vec<ProjectId>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
pub struct MoveProfileProjectRequest {
    pub profile_name: ProfileName,
    pub project_id: ProjectId,
    pub position: u32,
    pub direction: ProjectMoveDirection,
    pub adjacent_project_id: ProjectId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
pub struct SetActiveProfileRequest {
    pub profile_name: ProfileName,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
pub struct SetProfileFileFilterRequest {
    pub file_filter: ProfileFileFilter,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
pub struct SetProfileProjectAppearanceRequest {
    pub icon: ProjectIcon,
    pub color_override: Option<ProjectColor>,
}

impl ProjectAppearanceDto {
    fn to_model(&self) -> ProjectAppearance {
        match self.color_override {
            Some(color) => ProjectAppearance::with_color_override(self.icon.clone(), color),
            None => ProjectAppearance::with_inherited_color(self.icon.clone(), self.color),
        }
    }
}

impl From<&Profile> for ProfileDto {
    fn from(profile: &Profile) -> Self {
        Self {
            profile_name: profile.name().clone(),
            project_ids: profile
                .projects()
                .iter()
                .map(|project| project.id().clone())
                .collect(),
            project_appearances: profile
                .projects()
                .iter()
                .map(|project| ProjectAppearanceDto {
                    project_id: project.id().clone(),
                    icon: project.appearance().icon().clone(),
                    color: project.appearance().color(),
                    color_override: project.appearance().color_override(),
                })
                .collect(),
            file_filter: profile.file_filter(),
        }
    }
}

impl TryFrom<ProfileDto> for Profile {
    type Error = ProfileError;

    fn try_from(profile: ProfileDto) -> Result<Self, Self::Error> {
        let ProfileDto {
            profile_name,
            project_ids,
            project_appearances,
            file_filter,
        } = profile;
        Self::try_new_with_appearances(
            profile_name,
            project_ids.into_iter().map(|project_id| {
                let appearance = project_appearances
                    .iter()
                    .find(|appearance| appearance.project_id == project_id)
                    .map_or_else(ProjectAppearance::default, ProjectAppearanceDto::to_model);
                (project_id, appearance)
            }),
            file_filter,
        )
    }
}

impl From<&Profiles> for ProfilesDto {
    fn from(profiles: &Profiles) -> Self {
        Self {
            active_profile_name: profiles.active_profile_name().cloned(),
            profiles: profiles.profiles().iter().map(ProfileDto::from).collect(),
        }
    }
}

impl TryFrom<ProfilesDto> for Profiles {
    type Error = ProfilesDtoError;

    fn try_from(value: ProfilesDto) -> Result<Self, Self::Error> {
        let profiles = value
            .profiles
            .into_iter()
            .map(Profile::try_from)
            .collect::<Result<_, _>>()?;

        Ok(Self::try_new(value.active_profile_name, profiles)?)
    }
}

#[derive(Debug, Error)]
pub enum ProfilesDtoError {
    #[error(transparent)]
    Profile(#[from] ProfileError),
    #[error(transparent)]
    Profiles(#[from] ProfilesError),
}

#[cfg(test)]
mod tests {
    use mimux_models::{ProfileName, ProjectColor, ProjectIcon, ProjectId};

    use super::{
        AddProfileProjectsApiError, AddProfileProjectsRequest, CreateProfileApiError,
        CreateProfileRequest, DeleteProfileApiError, DeleteProfileProjectApiError,
        GetProfilesApiError, MoveProfileProjectApiError, MoveProfileProjectRequest, ProfileDto,
        ProfilesDto, ProjectAppearanceDto, ProjectMoveDirection, SetActiveProfileApiError,
        SetActiveProfileRequest, SetProfileFileFilterApiError, SetProfileProjectAppearanceApiError,
        SetProfileProjectAppearanceRequest,
    };

    fn profile_name(value: &str) -> ProfileName {
        ProfileName::try_new(value).unwrap()
    }

    fn project_id(value: &str) -> ProjectId {
        ProjectId::try_new(value).unwrap()
    }

    fn icon(value: &str) -> ProjectIcon {
        ProjectIcon::try_new(value).unwrap()
    }

    fn color(value: &str) -> ProjectColor {
        ProjectColor::try_new(value).unwrap()
    }

    #[test]
    fn profile_response_uses_qualified_field_names() {
        let response = ProfilesDto {
            active_profile_name: Some(profile_name("work")),
            profiles: vec![ProfileDto {
                profile_name: profile_name("work"),
                project_ids: vec![project_id("ONE"), project_id("TWO")],
                project_appearances: vec![
                    ProjectAppearanceDto {
                        project_id: project_id("ONE"),
                        icon: icon("folder-git-2"),
                        color: color("#f47700"),
                        color_override: None,
                    },
                    ProjectAppearanceDto {
                        project_id: project_id("TWO"),
                        icon: icon("database"),
                        color: color("#39a89f"),
                        color_override: Some(color("#39a89f")),
                    },
                ],
                file_filter: mimux_models::ProfileFileFilter::ProfileProjects,
            }],
        };

        assert_eq!(
            serde_json::to_string(&response).unwrap(),
            r##"{"active_profile_name":"work","profiles":[{"profile_name":"work","project_ids":["ONE","TWO"],"project_appearances":[{"project_id":"ONE","icon":"folder-git-2","color":"#f47700","color_override":null},{"project_id":"TWO","icon":"database","color":"#39a89f","color_override":"#39a89f"}],"file_filter":"profile_projects"}]}"##
        );
        let profiles = mimux_models::Profiles::try_from(response).unwrap();
        let work = profile_name("work");
        let profile = profiles.profile(&work).unwrap();
        assert_eq!(
            profile
                .project_appearance(&project_id("ONE"))
                .unwrap()
                .color_override(),
            None
        );
        assert_eq!(
            profile
                .project_appearance(&project_id("TWO"))
                .unwrap()
                .color_override(),
            Some(color("#39a89f"))
        );
        assert_eq!(
            serde_json::to_string(&ProfilesDto::default()).unwrap(),
            r#"{"active_profile_name":null,"profiles":[]}"#
        );
    }

    #[test]
    fn profile_requests_use_qualified_field_names() {
        assert_eq!(
            serde_json::to_string(&CreateProfileRequest {
                profile_name: profile_name("work"),
            })
            .unwrap(),
            r#"{"profile_name":"work"}"#
        );
        assert_eq!(
            serde_json::to_string(&AddProfileProjectsRequest {
                project_ids: vec![project_id("ONE"), project_id("TWO")],
            })
            .unwrap(),
            r#"{"project_ids":["ONE","TWO"]}"#
        );
        assert_eq!(
            serde_json::to_string(&MoveProfileProjectRequest {
                profile_name: profile_name("work"),
                project_id: project_id("TWO"),
                position: 1,
                direction: ProjectMoveDirection::Up,
                adjacent_project_id: project_id("ONE"),
            })
            .unwrap(),
            r#"{"profile_name":"work","project_id":"TWO","position":1,"direction":"Up","adjacent_project_id":"ONE"}"#
        );
        assert_eq!(
            serde_json::to_string(&SetActiveProfileRequest {
                profile_name: profile_name("work"),
            })
            .unwrap(),
            r#"{"profile_name":"work"}"#
        );
        assert_eq!(
            serde_json::to_string(&SetProfileProjectAppearanceRequest {
                icon: icon("database"),
                color_override: Some(color("#39a89f")),
            })
            .unwrap(),
            r##"{"icon":"database","color_override":"#39a89f"}"##
        );
        assert_eq!(
            serde_json::to_string(&SetProfileProjectAppearanceRequest {
                icon: icon("database"),
                color_override: None,
            })
            .unwrap(),
            r#"{"icon":"database","color_override":null}"#
        );
    }

    #[test]
    fn profile_request_deserialization_validates_newtypes() {
        assert!(serde_json::from_str::<CreateProfileRequest>(r#"{"profile_name":"   "}"#).is_err());
        assert!(
            serde_json::from_str::<AddProfileProjectsRequest>(r#"{"project_ids":["INVALID"]}"#)
                .is_err()
        );
        assert!(
            serde_json::from_str::<SetProfileProjectAppearanceRequest>(
                r##"{"icon":"Not Lucide","color_override":"#39a89f"}"##,
            )
            .is_err()
        );
        assert!(
            serde_json::from_str::<SetProfileProjectAppearanceRequest>(
                r#"{"icon":"database","color_override":"teal"}"#,
            )
            .is_err()
        );
    }

    #[test]
    fn profile_api_errors_use_stable_codes_and_optional_details() {
        let get_unexpected = GetProfilesApiError::Unexpected;
        assert_eq!(
            serde_json::to_string(&get_unexpected).unwrap(),
            r#"{"code":"unexpected"}"#,
        );
        assert_eq!(
            serde_json::from_str::<GetProfilesApiError>(r#"{"code":"unexpected"}"#).unwrap(),
            get_unexpected,
        );

        let duplicate = CreateProfileApiError::AlreadyExists {
            profile_name: profile_name("work"),
        };
        assert_eq!(
            serde_json::to_string(&duplicate).unwrap(),
            r#"{"code":"already_exists","details":{"profile_name":"work"}}"#,
        );
        assert_eq!(
            serde_json::from_str::<CreateProfileApiError>(
                r#"{"code":"already_exists","details":{"profile_name":"work"}}"#,
            )
            .unwrap(),
            duplicate,
        );

        let create_unexpected = CreateProfileApiError::Unexpected;
        assert_eq!(
            serde_json::to_string(&create_unexpected).unwrap(),
            r#"{"code":"unexpected"}"#,
        );
        assert_eq!(
            serde_json::from_str::<CreateProfileApiError>(r#"{"code":"unexpected"}"#).unwrap(),
            create_unexpected,
        );

        for json in [
            serde_json::to_string(&AddProfileProjectsApiError::ProfileNotFound {
                profile_name: profile_name("work"),
            })
            .unwrap(),
            serde_json::to_string(&DeleteProfileApiError::ProfileNotFound {
                profile_name: profile_name("work"),
            })
            .unwrap(),
            serde_json::to_string(&SetProfileFileFilterApiError::ProfileNotFound {
                profile_name: profile_name("work"),
            })
            .unwrap(),
            serde_json::to_string(&SetActiveProfileApiError::ProfileNotFound {
                profile_name: profile_name("work"),
            })
            .unwrap(),
        ] {
            assert_eq!(
                json,
                r#"{"code":"profile_not_found","details":{"profile_name":"work"}}"#,
            );
        }

        for json in [
            serde_json::to_string(&MoveProfileProjectApiError::ProjectNotFound {
                profile_name: profile_name("work"),
                project_id: project_id("MUX"),
            })
            .unwrap(),
            serde_json::to_string(&DeleteProfileProjectApiError::ProjectNotFound {
                profile_name: profile_name("work"),
                project_id: project_id("MUX"),
            })
            .unwrap(),
            serde_json::to_string(&SetProfileProjectAppearanceApiError::ProjectNotFound {
                profile_name: profile_name("work"),
                project_id: project_id("MUX"),
            })
            .unwrap(),
        ] {
            assert_eq!(
                json,
                r#"{"code":"project_not_found","details":{"profile_name":"work","project_id":"MUX"}}"#,
            );
        }

        assert_eq!(
            serde_json::to_string(&MoveProfileProjectApiError::Conflict).unwrap(),
            r#"{"code":"conflict"}"#,
        );
    }
}
