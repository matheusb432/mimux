use mimux_models::{
    CmdPaletteAction, CmdPaletteActionConfiguration, CmdPaletteActionDefinition,
    CmdPaletteActionId, CmdPaletteActionText, CmdPaletteBuiltInAction, CmdPaletteIcon,
    CmdPaletteItemLabel, CmdPaletteKeypress, CmdPaletteKeypressError, CmdPaletteKeypressKey,
    CmdPaletteKeypressModifier, CmdPaletteMenu, CmdPaletteMenuDraftId, CmdPaletteMenuGraph,
    CmdPaletteMenuGraphError, CmdPaletteMenuId, CmdPaletteMenuTarget, ProfileCmdPalette,
    ProfileName,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CmdPaletteActionDefinitionDto {
    Keypress {
        key: CmdPaletteKeypressKey,
        modifier: Option<CmdPaletteKeypressModifier>,
    },
    Text {
        text: CmdPaletteActionText,
    },
}

impl TryFrom<CmdPaletteActionDefinitionDto> for CmdPaletteActionDefinition {
    type Error = CmdPaletteKeypressError;

    fn try_from(value: CmdPaletteActionDefinitionDto) -> Result<Self, Self::Error> {
        match value {
            CmdPaletteActionDefinitionDto::Keypress { key, modifier } => {
                Ok(Self::Keypress(CmdPaletteKeypress::try_new(key, modifier)?))
            }
            CmdPaletteActionDefinitionDto::Text { text } => Ok(Self::Text(text)),
        }
    }
}

impl From<&CmdPaletteActionDefinition> for CmdPaletteActionDefinitionDto {
    fn from(value: &CmdPaletteActionDefinition) -> Self {
        match value {
            CmdPaletteActionDefinition::Keypress(keypress) => Self::Keypress {
                key: keypress.key().clone(),
                modifier: keypress.modifier(),
            },
            CmdPaletteActionDefinition::Text(text) => Self::Text { text: text.clone() },
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
pub struct CmdPaletteActionRequest {
    pub label: CmdPaletteItemLabel,
    pub icon: CmdPaletteIcon,
    pub definition: CmdPaletteActionDefinitionDto,
}

impl CmdPaletteActionRequest {
    #[must_use]
    pub fn from_configuration(configuration: &CmdPaletteActionConfiguration) -> Self {
        Self {
            label: configuration.label().clone(),
            icon: configuration.icon().clone(),
            definition: configuration.definition().into(),
        }
    }
}

impl TryFrom<CmdPaletteActionRequest> for CmdPaletteActionConfiguration {
    type Error = CmdPaletteKeypressError;

    fn try_from(value: CmdPaletteActionRequest) -> Result<Self, Self::Error> {
        Ok(Self::new(
            value.label,
            value.icon,
            value.definition.try_into()?,
        ))
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
pub struct CmdPaletteActionDto {
    pub cmd_palette_action_id: CmdPaletteActionId,
    pub label: CmdPaletteItemLabel,
    pub icon: CmdPaletteIcon,
    pub definition: CmdPaletteActionDefinitionDto,
}

impl From<&CmdPaletteAction> for CmdPaletteActionDto {
    fn from(value: &CmdPaletteAction) -> Self {
        Self {
            cmd_palette_action_id: value.id(),
            label: value.label().clone(),
            icon: value.icon().clone(),
            definition: value.definition().into(),
        }
    }
}

impl TryFrom<CmdPaletteActionDto> for CmdPaletteAction {
    type Error = CmdPaletteKeypressError;

    fn try_from(value: CmdPaletteActionDto) -> Result<Self, Self::Error> {
        let configuration = CmdPaletteActionConfiguration::try_from(CmdPaletteActionRequest {
            label: value.label,
            icon: value.icon,
            definition: value.definition,
        })?;
        Ok(Self::new(value.cmd_palette_action_id, configuration))
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
pub struct CmdPaletteActionsDto {
    pub actions: Vec<CmdPaletteActionDto>,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(tag = "target", rename_all = "snake_case")]
pub enum CmdPaletteMenuTargetDto {
    CmdPaletteAction {
        cmd_palette_action_id: CmdPaletteActionId,
    },
    BuiltIn {
        built_in_action: CmdPaletteBuiltInAction,
    },
    Menu {
        cmd_palette_menu_id: CmdPaletteMenuId,
    },
}

impl From<&CmdPaletteMenuTarget<CmdPaletteMenuId>> for CmdPaletteMenuTargetDto {
    fn from(value: &CmdPaletteMenuTarget<CmdPaletteMenuId>) -> Self {
        match value {
            CmdPaletteMenuTarget::CmdPaletteAction(cmd_palette_action_id) => {
                Self::CmdPaletteAction {
                    cmd_palette_action_id: *cmd_palette_action_id,
                }
            }
            CmdPaletteMenuTarget::BuiltIn(built_in_action) => Self::BuiltIn {
                built_in_action: *built_in_action,
            },
            CmdPaletteMenuTarget::Menu(cmd_palette_menu_id) => Self::Menu {
                cmd_palette_menu_id: *cmd_palette_menu_id,
            },
        }
    }
}

impl From<CmdPaletteMenuTargetDto> for CmdPaletteMenuTarget<CmdPaletteMenuId> {
    fn from(value: CmdPaletteMenuTargetDto) -> Self {
        match value {
            CmdPaletteMenuTargetDto::CmdPaletteAction {
                cmd_palette_action_id,
            } => Self::CmdPaletteAction(cmd_palette_action_id),
            CmdPaletteMenuTargetDto::BuiltIn { built_in_action } => Self::BuiltIn(built_in_action),
            CmdPaletteMenuTargetDto::Menu {
                cmd_palette_menu_id,
            } => Self::Menu(cmd_palette_menu_id),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
pub struct CmdPaletteMenuDto {
    pub cmd_palette_menu_id: CmdPaletteMenuId,
    pub label: CmdPaletteItemLabel,
    pub icon: CmdPaletteIcon,
    pub entries: Vec<CmdPaletteMenuTargetDto>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
pub struct ProfileCmdPaletteDto {
    pub profile_name: ProfileName,
    pub root_cmd_palette_menu_id: CmdPaletteMenuId,
    pub menus: Vec<CmdPaletteMenuDto>,
}

impl ProfileCmdPaletteDto {
    #[must_use]
    pub fn from_graph(
        profile_name: ProfileName,
        graph: &CmdPaletteMenuGraph<CmdPaletteMenuId>,
    ) -> Self {
        Self {
            profile_name,
            root_cmd_palette_menu_id: *graph.root_menu_id(),
            menus: graph
                .menus()
                .iter()
                .map(|menu| CmdPaletteMenuDto {
                    cmd_palette_menu_id: *menu.id(),
                    label: menu.label().clone(),
                    icon: menu.icon().clone(),
                    entries: menu
                        .entries()
                        .iter()
                        .map(CmdPaletteMenuTargetDto::from)
                        .collect(),
                })
                .collect(),
        }
    }
}

impl From<&ProfileCmdPalette> for ProfileCmdPaletteDto {
    fn from(value: &ProfileCmdPalette) -> Self {
        Self::from_graph(value.profile_name().clone(), value.graph())
    }
}

impl TryFrom<ProfileCmdPaletteDto> for ProfileCmdPalette {
    type Error = ProfileCmdPaletteDtoError;

    fn try_from(value: ProfileCmdPaletteDto) -> Result<Self, Self::Error> {
        let menus = value
            .menus
            .into_iter()
            .map(|menu| {
                CmdPaletteMenu::new(
                    menu.cmd_palette_menu_id,
                    menu.label,
                    menu.icon,
                    menu.entries.into_iter().map(Into::into).collect(),
                )
            })
            .collect();
        let graph = CmdPaletteMenuGraph::try_new(value.root_cmd_palette_menu_id, menus)?;
        Ok(Self::new(value.profile_name, graph))
    }
}

#[derive(Debug, Error)]
pub enum ProfileCmdPaletteDtoError {
    #[error(transparent)]
    Graph(#[from] CmdPaletteMenuGraphError<CmdPaletteMenuId>),
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(tag = "target", rename_all = "snake_case")]
pub enum CmdPaletteMenuDraftTargetDto {
    CmdPaletteAction {
        cmd_palette_action_id: CmdPaletteActionId,
    },
    BuiltIn {
        built_in_action: CmdPaletteBuiltInAction,
    },
    Menu {
        cmd_palette_menu_id: CmdPaletteMenuDraftId,
    },
}

impl From<CmdPaletteMenuDraftTargetDto> for CmdPaletteMenuTarget<CmdPaletteMenuDraftId> {
    fn from(value: CmdPaletteMenuDraftTargetDto) -> Self {
        match value {
            CmdPaletteMenuDraftTargetDto::CmdPaletteAction {
                cmd_palette_action_id,
            } => Self::CmdPaletteAction(cmd_palette_action_id),
            CmdPaletteMenuDraftTargetDto::BuiltIn { built_in_action } => {
                Self::BuiltIn(built_in_action)
            }
            CmdPaletteMenuDraftTargetDto::Menu {
                cmd_palette_menu_id,
            } => Self::Menu(cmd_palette_menu_id),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
pub struct CmdPaletteMenuDraftDto {
    pub cmd_palette_menu_id: CmdPaletteMenuDraftId,
    pub label: CmdPaletteItemLabel,
    pub icon: CmdPaletteIcon,
    pub entries: Vec<CmdPaletteMenuDraftTargetDto>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
pub struct ReplaceProfileCmdPaletteRequest {
    pub root_cmd_palette_menu_id: CmdPaletteMenuDraftId,
    pub menus: Vec<CmdPaletteMenuDraftDto>,
}

impl ReplaceProfileCmdPaletteRequest {
    pub fn try_into_graph(
        self,
    ) -> Result<CmdPaletteMenuGraph<CmdPaletteMenuDraftId>, ReplaceProfileCmdPaletteRequestError>
    {
        let menus = self
            .menus
            .into_iter()
            .map(|menu| {
                CmdPaletteMenu::new(
                    menu.cmd_palette_menu_id,
                    menu.label,
                    menu.icon,
                    menu.entries.into_iter().map(Into::into).collect(),
                )
            })
            .collect();
        Ok(CmdPaletteMenuGraph::try_new(
            self.root_cmd_palette_menu_id,
            menus,
        )?)
    }
}

#[derive(Debug, Error)]
pub enum ReplaceProfileCmdPaletteRequestError {
    #[error(transparent)]
    Graph(#[from] CmdPaletteMenuGraphError<CmdPaletteMenuDraftId>),
}

#[derive(Clone, Debug, Deserialize, Eq, Error, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum GetCmdPaletteActionsApiError {
    #[error("unexpected failure while getting command palette actions")]
    Unexpected,
}

#[derive(Clone, Debug, Deserialize, Eq, Error, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(tag = "code", content = "details", rename_all = "snake_case")]
pub enum CreateCmdPaletteActionApiError {
    #[error("invalid command palette action definition")]
    InvalidDefinition,
    #[error("command palette action already exists: {label}")]
    AlreadyExists { label: CmdPaletteItemLabel },
    #[error("command palette action limit reached")]
    LimitReached,
    #[error("unexpected failure while creating a command palette action")]
    Unexpected,
}

#[derive(Clone, Debug, Deserialize, Eq, Error, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(tag = "code", content = "details", rename_all = "snake_case")]
pub enum UpdateCmdPaletteActionApiError {
    #[error("invalid command palette action definition")]
    InvalidDefinition,
    #[error("command palette action does not exist: {cmd_palette_action_id}")]
    NotFound {
        cmd_palette_action_id: CmdPaletteActionId,
    },
    #[error("command palette action already exists: {label}")]
    AlreadyExists { label: CmdPaletteItemLabel },
    #[error("unexpected failure while updating a command palette action")]
    Unexpected,
}

#[derive(Clone, Debug, Deserialize, Eq, Error, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(tag = "code", content = "details", rename_all = "snake_case")]
pub enum DeleteCmdPaletteActionApiError {
    #[error("command palette action does not exist: {cmd_palette_action_id}")]
    NotFound {
        cmd_palette_action_id: CmdPaletteActionId,
    },
    #[error("command palette action is used by a profile menu: {cmd_palette_action_id}")]
    InUse {
        cmd_palette_action_id: CmdPaletteActionId,
    },
    #[error("unexpected failure while deleting a command palette action")]
    Unexpected,
}

#[derive(Clone, Debug, Deserialize, Eq, Error, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(tag = "code", content = "details", rename_all = "snake_case")]
pub enum GetProfileCmdPaletteApiError {
    #[error("profile does not exist: {profile_name}")]
    ProfileNotFound { profile_name: ProfileName },
    #[error("unexpected failure while getting a profile command palette")]
    Unexpected,
}

#[derive(Clone, Debug, Deserialize, Eq, Error, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(tag = "code", content = "details", rename_all = "snake_case")]
pub enum ReplaceProfileCmdPaletteApiError {
    #[error("profile does not exist: {profile_name}")]
    ProfileNotFound { profile_name: ProfileName },
    #[error("command palette action does not exist: {cmd_palette_action_id}")]
    CmdPaletteActionNotFound {
        cmd_palette_action_id: CmdPaletteActionId,
    },
    #[error("invalid profile command palette configuration")]
    InvalidConfiguration,
    #[error("unexpected failure while replacing a profile command palette")]
    Unexpected,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action_id(value: i64) -> CmdPaletteActionId {
        CmdPaletteActionId::try_new(value).unwrap()
    }

    fn draft_id(value: u32) -> CmdPaletteMenuDraftId {
        CmdPaletteMenuDraftId::try_new(value).unwrap()
    }

    fn label(value: &str) -> CmdPaletteItemLabel {
        CmdPaletteItemLabel::try_new(value).unwrap()
    }

    fn icon(value: &str) -> CmdPaletteIcon {
        CmdPaletteIcon::try_new(value).unwrap()
    }

    #[test]
    fn action_definition_uses_a_tagged_typed_contract() {
        let definition = CmdPaletteActionDefinitionDto::Keypress {
            key: CmdPaletteKeypressKey::try_new("w").unwrap(),
            modifier: Some(CmdPaletteKeypressModifier::Alt),
        };

        assert_eq!(
            serde_json::to_value(&definition).unwrap(),
            serde_json::json!({"kind": "keypress", "key": "w", "modifier": "alt"})
        );
        assert!(CmdPaletteActionDefinition::try_from(definition).is_ok());
    }

    #[test]
    fn action_definition_rejects_modified_special_keys() {
        let definition = CmdPaletteActionDefinitionDto::Keypress {
            key: CmdPaletteKeypressKey::try_new("enter").unwrap(),
            modifier: Some(CmdPaletteKeypressModifier::Alt),
        };

        assert!(matches!(
            CmdPaletteActionDefinition::try_from(definition),
            Err(CmdPaletteKeypressError::ModifiedSpecialKey { .. })
        ));
    }

    #[test]
    fn action_response_round_trip_revalidates_the_definition() {
        let dto = CmdPaletteActionDto {
            cmd_palette_action_id: action_id(1),
            label: label("Search"),
            icon: icon("search"),
            definition: CmdPaletteActionDefinitionDto::Keypress {
                key: CmdPaletteKeypressKey::try_new("r").unwrap(),
                modifier: Some(CmdPaletteKeypressModifier::Control),
            },
        };

        let action = CmdPaletteAction::try_from(dto.clone()).unwrap();

        assert_eq!(CmdPaletteActionDto::from(&action), dto);
    }

    #[test]
    fn replacement_request_builds_a_validated_dag() {
        let request = ReplaceProfileCmdPaletteRequest {
            root_cmd_palette_menu_id: draft_id(1),
            menus: vec![
                CmdPaletteMenuDraftDto {
                    cmd_palette_menu_id: draft_id(1),
                    label: label("Main"),
                    icon: icon("circle-dot"),
                    entries: vec![CmdPaletteMenuDraftTargetDto::Menu {
                        cmd_palette_menu_id: draft_id(2),
                    }],
                },
                CmdPaletteMenuDraftDto {
                    cmd_palette_menu_id: draft_id(2),
                    label: label("Tools"),
                    icon: icon("wrench"),
                    entries: vec![CmdPaletteMenuDraftTargetDto::CmdPaletteAction {
                        cmd_palette_action_id: action_id(1),
                    }],
                },
            ],
        };

        assert!(request.try_into_graph().is_ok());
    }

    #[test]
    fn profile_cmd_palette_response_round_trip_revalidates_the_graph() {
        let dto = ProfileCmdPaletteDto {
            profile_name: ProfileName::try_new("work").unwrap(),
            root_cmd_palette_menu_id: CmdPaletteMenuId::try_new(1).unwrap(),
            menus: vec![CmdPaletteMenuDto {
                cmd_palette_menu_id: CmdPaletteMenuId::try_new(1).unwrap(),
                label: label("Main"),
                icon: icon("circle-dot"),
                entries: vec![CmdPaletteMenuTargetDto::BuiltIn {
                    built_in_action: CmdPaletteBuiltInAction::OpenSettings,
                }],
            }],
        };

        let cmd_palette = ProfileCmdPalette::try_from(dto.clone()).unwrap();

        assert_eq!(ProfileCmdPaletteDto::from(&cmd_palette), dto);
    }
}
