use models::{
    Profile, ProfileError, Profiles, ProfilesError, ProjectAppearance, ProjectAppearanceError,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProfileDto {
    #[serde(rename = "name")]
    pub profile_name: String,
    #[serde(rename = "projects")]
    pub project_session_names: Vec<String>,
    #[serde(default)]
    pub project_appearances: Vec<ProjectAppearanceDto>,
    #[serde(default)]
    pub all_files_enabled: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProjectAppearanceDto {
    #[serde(rename = "project")]
    pub project_session_name: String,
    pub icon: String,
    pub color: String,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProfilesDto {
    #[serde(rename = "active_profile")]
    pub active_profile_name: Option<String>,
    pub profiles: Vec<ProfileDto>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CreateProfileRequest {
    #[serde(rename = "name")]
    pub profile_name: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AddProfileProjectsRequest {
    #[serde(rename = "projects")]
    pub project_session_names: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct MoveProfileProjectRequest {
    #[serde(rename = "profile")]
    pub profile_name: String,
    #[serde(rename = "project")]
    pub project_session_name: String,
    pub position: u32,
    #[serde(rename = "move")]
    pub direction: ProjectMoveDirection,
    #[serde(rename = "adjacent_project")]
    pub adjacent_project_session_name: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SetActiveProfileRequest {
    #[serde(rename = "profile")]
    pub profile_name: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SetProfileFileAccessRequest {
    pub all_files_enabled: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SetProfileProjectAppearanceRequest {
    pub icon: String,
    pub color: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectMoveDirection {
    Up,
    Down,
}

impl From<&Profile> for ProfileDto {
    fn from(profile: &Profile) -> Self {
        Self {
            profile_name: profile.name().as_str().to_string(),
            project_session_names: profile
                .projects()
                .iter()
                .map(|project_session_name| project_session_name.as_ref().to_string())
                .collect(),
            project_appearances: profile
                .projects()
                .iter()
                .map(|project_session_name| {
                    let appearance = profile
                        .project_appearance(project_session_name)
                        .expect("every profile project has an appearance");
                    ProjectAppearanceDto {
                        project_session_name: project_session_name.as_ref().to_string(),
                        icon: appearance.icon().as_str().to_string(),
                        color: appearance.color().as_str().to_string(),
                    }
                })
                .collect(),
            all_files_enabled: profile.all_files_enabled(),
        }
    }
}

impl From<&Profiles> for ProfilesDto {
    fn from(profiles: &Profiles) -> Self {
        Self {
            active_profile_name: profiles
                .active_profile_name()
                .map(|profile_name| profile_name.as_str().to_string()),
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
            .map(|profile| -> Result<Profile, ProfilesDtoError> {
                let project_session_names = profile
                    .project_session_names
                    .into_iter()
                    .map(|project_session_name| {
                        let appearance = profile
                            .project_appearances
                            .iter()
                            .find(|appearance| {
                                appearance.project_session_name == project_session_name
                            })
                            .map(|appearance| {
                                ProjectAppearance::try_new(
                                    appearance.icon.clone(),
                                    appearance.color.clone(),
                                )
                            })
                            .transpose()?
                            .unwrap_or_default();
                        Ok((project_session_name, appearance))
                    })
                    .collect::<Result<Vec<_>, ProjectAppearanceError>>()?;
                Ok(Profile::try_new_with_appearances(
                    profile.profile_name,
                    project_session_names,
                    profile.all_files_enabled,
                )?)
            })
            .collect::<Result<_, _>>()?;

        Ok(Profiles::try_new(value.active_profile_name, profiles)?)
    }
}

#[derive(Debug, Error)]
pub enum ProfilesDtoError {
    #[error(transparent)]
    Appearance(#[from] ProjectAppearanceError),
    #[error(transparent)]
    Profile(#[from] ProfileError),
    #[error(transparent)]
    Profiles(#[from] ProfilesError),
}

#[cfg(test)]
mod tests {
    use super::{
        AddProfileProjectsRequest, CreateProfileRequest, MoveProfileProjectRequest, ProfileDto,
        ProfilesDto, ProjectAppearanceDto, ProjectMoveDirection, SetActiveProfileRequest,
        SetProfileProjectAppearanceRequest,
    };

    #[test]
    fn profile_response_preserves_its_json_contract() {
        let response = ProfilesDto {
            active_profile_name: Some("work".into()),
            profiles: vec![ProfileDto {
                profile_name: "work".into(),
                project_session_names: vec!["one".into(), "two".into()],
                project_appearances: vec![
                    ProjectAppearanceDto {
                        project_session_name: "one".into(),
                        icon: "folder-git-2".into(),
                        color: "orange".into(),
                    },
                    ProjectAppearanceDto {
                        project_session_name: "two".into(),
                        icon: "database".into(),
                        color: "teal".into(),
                    },
                ],
                all_files_enabled: false,
            }],
        };

        assert_eq!(
            serde_json::to_string(&response).unwrap(),
            r#"{"active_profile":"work","profiles":[{"name":"work","projects":["one","two"],"project_appearances":[{"project":"one","icon":"folder-git-2","color":"orange"},{"project":"two","icon":"database","color":"teal"}],"all_files_enabled":false}]}"#
        );
        assert_eq!(
            serde_json::to_string(&ProfilesDto::default()).unwrap(),
            r#"{"active_profile":null,"profiles":[]}"#
        );
        assert_eq!(
            serde_json::from_str::<ProfilesDto>(r#"{"profiles":[]}"#).unwrap(),
            ProfilesDto::default()
        );
        assert!(
            !serde_json::from_str::<ProfilesDto>(
                r#"{"active_profile":"work","profiles":[{"name":"work","projects":[]}]}"#,
            )
            .unwrap()
            .profiles[0]
                .all_files_enabled
        );
        assert!(
            serde_json::from_str::<ProfilesDto>(
                r#"{"active_profile":"work","profiles":[{"name":"work","projects":["one"]}]}"#,
            )
            .unwrap()
            .profiles[0]
                .project_appearances
                .is_empty()
        );
    }

    #[test]
    fn profile_requests_preserve_field_and_enum_encoding() {
        assert_eq!(
            serde_json::to_string(&CreateProfileRequest {
                profile_name: "work".into(),
            })
            .unwrap(),
            r#"{"name":"work"}"#
        );
        assert_eq!(
            serde_json::to_string(&AddProfileProjectsRequest {
                project_session_names: vec!["one".into(), "two".into()],
            })
            .unwrap(),
            r#"{"projects":["one","two"]}"#
        );
        assert_eq!(
            serde_json::to_string(&MoveProfileProjectRequest {
                profile_name: "work".into(),
                project_session_name: "two".into(),
                position: 1,
                direction: ProjectMoveDirection::Up,
                adjacent_project_session_name: "one".into(),
            })
            .unwrap(),
            r#"{"profile":"work","project":"two","position":1,"move":"up","adjacent_project":"one"}"#
        );
        assert_eq!(
            serde_json::to_string(&SetActiveProfileRequest {
                profile_name: "work".into(),
            })
            .unwrap(),
            r#"{"profile":"work"}"#
        );
        assert_eq!(
            serde_json::to_string(&SetProfileProjectAppearanceRequest {
                icon: "database".into(),
                color: "teal".into(),
            })
            .unwrap(),
            r#"{"icon":"database","color":"teal"}"#
        );
    }
}
