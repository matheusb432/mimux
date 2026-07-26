use models::{TabProfile, TabProfileError, TabProfiles, TabProfilesError};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct TabProfileDto {
    pub name: String,
    pub tabs: Vec<String>,
    #[serde(default)]
    pub all_files_enabled: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct TabProfilesDto {
    pub active_profile: Option<String>,
    pub profiles: Vec<TabProfileDto>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CreateTabProfileRequest {
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AddProfileTabsRequest {
    pub tabs: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct MoveTabProfileTabRequest {
    pub profile: String,
    pub tab: String,
    pub position: u32,
    #[serde(rename = "move")]
    pub direction: TabMoveDirection,
    pub adjacent_tab: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SetActiveTabProfileRequest {
    pub profile: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SetTabProfileFileAccessRequest {
    pub all_files_enabled: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TabMoveDirection {
    Up,
    Down,
}

impl From<&TabProfile> for TabProfileDto {
    fn from(profile: &TabProfile) -> Self {
        Self {
            name: profile.name().as_str().to_string(),
            tabs: profile
                .tabs()
                .iter()
                .map(|tab| tab.as_ref().to_string())
                .collect(),
            all_files_enabled: profile.all_files_enabled(),
        }
    }
}

impl From<&TabProfiles> for TabProfilesDto {
    fn from(profiles: &TabProfiles) -> Self {
        Self {
            active_profile: profiles.active().map(|name| name.as_str().to_string()),
            profiles: profiles
                .profiles()
                .iter()
                .map(TabProfileDto::from)
                .collect(),
        }
    }
}

impl TryFrom<TabProfilesDto> for TabProfiles {
    type Error = TabProfilesDtoError;

    fn try_from(value: TabProfilesDto) -> Result<Self, Self::Error> {
        let profiles = value
            .profiles
            .into_iter()
            .map(|profile| {
                TabProfile::try_new(profile.name, profile.tabs, profile.all_files_enabled)
            })
            .collect::<Result<_, _>>()?;

        Ok(TabProfiles::try_new(value.active_profile, profiles)?)
    }
}

#[derive(Debug, Error)]
pub enum TabProfilesDtoError {
    #[error(transparent)]
    TabProfile(#[from] TabProfileError),
    #[error(transparent)]
    TabProfiles(#[from] TabProfilesError),
}

#[cfg(test)]
mod tests {
    use super::{
        AddProfileTabsRequest, CreateTabProfileRequest, MoveTabProfileTabRequest,
        SetActiveTabProfileRequest, TabMoveDirection, TabProfileDto, TabProfilesDto,
    };

    #[test]
    fn tab_profile_response_preserves_its_json_contract() {
        let response = TabProfilesDto {
            active_profile: Some("work".into()),
            profiles: vec![TabProfileDto {
                name: "work".into(),
                tabs: vec!["one".into(), "two".into()],
                all_files_enabled: false,
            }],
        };

        assert_eq!(
            serde_json::to_string(&response).unwrap(),
            r#"{"active_profile":"work","profiles":[{"name":"work","tabs":["one","two"],"all_files_enabled":false}]}"#
        );
        assert_eq!(
            serde_json::to_string(&TabProfilesDto::default()).unwrap(),
            r#"{"active_profile":null,"profiles":[]}"#
        );
        assert_eq!(
            serde_json::from_str::<TabProfilesDto>(r#"{"profiles":[]}"#).unwrap(),
            TabProfilesDto::default()
        );
        assert!(
            !serde_json::from_str::<TabProfilesDto>(
                r#"{"active_profile":"work","profiles":[{"name":"work","tabs":[]}]}"#,
            )
            .unwrap()
            .profiles[0]
                .all_files_enabled
        );
    }

    #[test]
    fn tab_profile_requests_preserve_field_and_enum_encoding() {
        assert_eq!(
            serde_json::to_string(&CreateTabProfileRequest {
                name: "work".into(),
            })
            .unwrap(),
            r#"{"name":"work"}"#
        );
        assert_eq!(
            serde_json::to_string(&AddProfileTabsRequest {
                tabs: vec!["one".into(), "two".into()],
            })
            .unwrap(),
            r#"{"tabs":["one","two"]}"#
        );
        assert_eq!(
            serde_json::to_string(&MoveTabProfileTabRequest {
                profile: "work".into(),
                tab: "two".into(),
                position: 1,
                direction: TabMoveDirection::Up,
                adjacent_tab: "one".into(),
            })
            .unwrap(),
            r#"{"profile":"work","tab":"two","position":1,"move":"up","adjacent_tab":"one"}"#
        );
        assert_eq!(
            serde_json::to_string(&SetActiveTabProfileRequest {
                profile: "work".into(),
            })
            .unwrap(),
            r#"{"profile":"work"}"#
        );
    }
}
