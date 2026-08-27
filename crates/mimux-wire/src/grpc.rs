use mimux_models::{
    CmdPaletteAction, CmdPaletteActionConfiguration, CmdPaletteActionDefinition,
    CmdPaletteActionId, CmdPaletteActionText, CmdPaletteBuiltInAction, CmdPaletteIcon,
    CmdPaletteItemLabel, CmdPaletteKeypress, CmdPaletteKeypressKey, CmdPaletteKeypressModifier,
    CmdPaletteMenu, CmdPaletteMenuGraph, CmdPaletteMenuId, CmdPaletteMenuTarget, Profile,
    ProfileCmdPalette, ProfileFileFilter, ProfileName, Profiles, Project, ProjectAppearance,
    ProjectColor, ProjectIcon, ProjectId, ProjectMoveDirection, ProjectMuxSessionName,
    ProjectMuxSessions, ProjectName, ProjectPath, ProjectStatus, SessionName,
};
use thiserror::Error;

use crate::v1;

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum DecodeModelError {
    #[error("missing protobuf field: {0}")]
    MissingField(&'static str),
    #[error("invalid protobuf field: {0}")]
    InvalidField(&'static str),
    #[error("unknown protobuf enum value for field: {0}")]
    UnknownEnum(&'static str),
}

impl From<&Project> for v1::Project {
    fn from(project: &Project) -> Self {
        Self {
            id: project.id().to_string(),
            display_name: project.display_name().to_string(),
            directory: project.path().to_string(),
            mux_session_name: project.mux_session_name().to_string(),
            color: project.configured_color().map(|color| color.to_string()),
            status: i32::from(v1::ProjectStatus::from(project.status())),
            appearance: Some(project.appearance().into()),
        }
    }
}

impl TryFrom<v1::Project> for Project {
    type Error = DecodeModelError;

    fn try_from(project: v1::Project) -> Result<Self, Self::Error> {
        Ok(Self::new_with_appearance(
            ProjectId::try_new(project.id)
                .map_err(|_| DecodeModelError::InvalidField("project.id"))?,
            ProjectName::try_new(project.display_name)
                .map_err(|_| DecodeModelError::InvalidField("project.display_name"))?,
            ProjectMuxSessionName::try_new(project.mux_session_name)
                .map_err(|_| DecodeModelError::InvalidField("project.mux_session_name"))?,
            ProjectPath::try_new(project.directory)
                .map_err(|_| DecodeModelError::InvalidField("project.directory"))?,
            project
                .color
                .map(ProjectColor::try_new)
                .transpose()
                .map_err(|_| DecodeModelError::InvalidField("project.color"))?,
            ProjectAppearance::try_from(
                project
                    .appearance
                    .ok_or(DecodeModelError::MissingField("project.appearance"))?,
            )?,
            decode_project_status(project.status)?,
        ))
    }
}

impl From<ProjectStatus> for v1::ProjectStatus {
    fn from(status: ProjectStatus) -> Self {
        match status {
            ProjectStatus::Enabled => Self::Enabled,
            ProjectStatus::Disabled => Self::Disabled,
        }
    }
}

fn decode_project_status(value: i32) -> Result<ProjectStatus, DecodeModelError> {
    match v1::ProjectStatus::try_from(value)
        .map_err(|_| DecodeModelError::UnknownEnum("project.status"))?
    {
        v1::ProjectStatus::Unspecified => Err(DecodeModelError::UnknownEnum("project.status")),
        v1::ProjectStatus::Enabled => Ok(ProjectStatus::Enabled),
        v1::ProjectStatus::Disabled => Ok(ProjectStatus::Disabled),
    }
}

impl From<&ProjectMuxSessions> for v1::ProjectMuxSessions {
    fn from(project: &ProjectMuxSessions) -> Self {
        Self {
            project_id: project.project_id().to_string(),
            project_mux_session_name: project.canonical_session_name().to_string(),
            session_names: project
                .session_names()
                .iter()
                .map(ToString::to_string)
                .collect(),
        }
    }
}

impl TryFrom<v1::ProjectMuxSessions> for ProjectMuxSessions {
    type Error = DecodeModelError;

    fn try_from(project: v1::ProjectMuxSessions) -> Result<Self, Self::Error> {
        let session_names = project
            .session_names
            .into_iter()
            .map(SessionName::try_new)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| DecodeModelError::InvalidField("project_mux_sessions.session_names"))?;
        Self::try_new(
            ProjectId::try_new(project.project_id)
                .map_err(|_| DecodeModelError::InvalidField("project_mux_sessions.project_id"))?,
            ProjectMuxSessionName::try_new(project.project_mux_session_name).map_err(|_| {
                DecodeModelError::InvalidField("project_mux_sessions.project_mux_session_name")
            })?,
            session_names,
        )
        .map_err(|_| DecodeModelError::InvalidField("project_mux_sessions"))
    }
}

impl From<ProfileFileFilter> for v1::ProfileFileFilter {
    fn from(filter: ProfileFileFilter) -> Self {
        match filter {
            ProfileFileFilter::ProfileProjects => Self::ProfileProjects,
            ProfileFileFilter::AllFiles => Self::AllFiles,
        }
    }
}

pub fn decode_profile_file_filter(value: i32) -> Result<ProfileFileFilter, DecodeModelError> {
    match v1::ProfileFileFilter::try_from(value)
        .map_err(|_| DecodeModelError::UnknownEnum("profile_file_filter"))?
    {
        v1::ProfileFileFilter::Unspecified => {
            Err(DecodeModelError::UnknownEnum("profile_file_filter"))
        }
        v1::ProfileFileFilter::ProfileProjects => Ok(ProfileFileFilter::ProfileProjects),
        v1::ProfileFileFilter::AllFiles => Ok(ProfileFileFilter::AllFiles),
    }
}

impl From<ProjectMoveDirection> for v1::ProjectMoveDirection {
    fn from(direction: ProjectMoveDirection) -> Self {
        match direction {
            ProjectMoveDirection::Up => Self::Up,
            ProjectMoveDirection::Down => Self::Down,
        }
    }
}

pub fn decode_project_move_direction(value: i32) -> Result<ProjectMoveDirection, DecodeModelError> {
    match v1::ProjectMoveDirection::try_from(value)
        .map_err(|_| DecodeModelError::UnknownEnum("project_move_direction"))?
    {
        v1::ProjectMoveDirection::Unspecified => {
            Err(DecodeModelError::UnknownEnum("project_move_direction"))
        }
        v1::ProjectMoveDirection::Up => Ok(ProjectMoveDirection::Up),
        v1::ProjectMoveDirection::Down => Ok(ProjectMoveDirection::Down),
    }
}

impl From<&ProjectAppearance> for v1::ProjectAppearance {
    fn from(appearance: &ProjectAppearance) -> Self {
        Self {
            icon: appearance.icon().as_str().to_owned(),
            color: appearance.color().to_string(),
            color_override: appearance.color_override().map(|color| color.to_string()),
        }
    }
}

impl TryFrom<v1::ProjectAppearance> for ProjectAppearance {
    type Error = DecodeModelError;

    fn try_from(appearance: v1::ProjectAppearance) -> Result<Self, Self::Error> {
        let icon = ProjectIcon::try_new(appearance.icon)
            .map_err(|_| DecodeModelError::InvalidField("project_appearance.icon"))?;
        let color = ProjectColor::try_new(appearance.color)
            .map_err(|_| DecodeModelError::InvalidField("project_appearance.color"))?;
        let color_override = appearance
            .color_override
            .map(ProjectColor::try_new)
            .transpose()
            .map_err(|_| DecodeModelError::InvalidField("project_appearance.color_override"))?;
        Ok(match color_override {
            Some(color) => Self::with_color_override(icon, color),
            None => Self::with_inherited_color(icon, color),
        })
    }
}

impl From<&Profile> for v1::Profile {
    fn from(profile: &Profile) -> Self {
        Self {
            name: profile.name().as_str().to_owned(),
            projects: profile
                .projects()
                .iter()
                .map(|project| v1::ProfileProject {
                    project_id: project.id().to_string(),
                    appearance: Some(project.appearance().into()),
                })
                .collect(),
            file_filter: v1::ProfileFileFilter::from(profile.file_filter()).into(),
        }
    }
}

impl TryFrom<v1::Profile> for Profile {
    type Error = DecodeModelError;

    fn try_from(profile: v1::Profile) -> Result<Self, Self::Error> {
        let projects = profile
            .projects
            .into_iter()
            .map(|project| {
                let appearance = project
                    .appearance
                    .ok_or(DecodeModelError::MissingField(
                        "profile.projects.appearance",
                    ))?
                    .try_into()?;
                let project_id = ProjectId::try_new(project.project_id)
                    .map_err(|_| DecodeModelError::InvalidField("profile.projects.project_id"))?;
                Ok((project_id, appearance))
            })
            .collect::<Result<Vec<_>, DecodeModelError>>()?;
        Self::try_new_with_appearances(
            ProfileName::try_new(profile.name)
                .map_err(|_| DecodeModelError::InvalidField("profile.name"))?,
            projects,
            decode_profile_file_filter(profile.file_filter)?,
        )
        .map_err(|_| DecodeModelError::InvalidField("profile.projects"))
    }
}

impl From<&Profiles> for v1::ListProfilesResponse {
    fn from(profiles: &Profiles) -> Self {
        Self {
            active_profile_name: profiles
                .active_profile_name()
                .map(|name| name.as_str().to_owned()),
            profiles: profiles.profiles().iter().map(v1::Profile::from).collect(),
        }
    }
}

impl TryFrom<v1::ListProfilesResponse> for Profiles {
    type Error = DecodeModelError;

    fn try_from(profiles: v1::ListProfilesResponse) -> Result<Self, Self::Error> {
        let active_profile_name = profiles
            .active_profile_name
            .map(ProfileName::try_new)
            .transpose()
            .map_err(|_| DecodeModelError::InvalidField("active_profile_name"))?;
        let profiles = profiles
            .profiles
            .into_iter()
            .map(Profile::try_from)
            .collect::<Result<Vec<_>, _>>()?;
        Self::try_new(active_profile_name, profiles)
            .map_err(|_| DecodeModelError::InvalidField("profiles"))
    }
}

impl From<CmdPaletteKeypressModifier> for v1::CommandPaletteKeypressModifier {
    fn from(modifier: CmdPaletteKeypressModifier) -> Self {
        match modifier {
            CmdPaletteKeypressModifier::Control => Self::Control,
            CmdPaletteKeypressModifier::Alt => Self::Alt,
        }
    }
}

fn decode_keypress_modifier(value: i32) -> Result<CmdPaletteKeypressModifier, DecodeModelError> {
    match v1::CommandPaletteKeypressModifier::try_from(value)
        .map_err(|_| DecodeModelError::UnknownEnum("command_palette_keypress.modifier"))?
    {
        v1::CommandPaletteKeypressModifier::Unspecified => Err(DecodeModelError::UnknownEnum(
            "command_palette_keypress.modifier",
        )),
        v1::CommandPaletteKeypressModifier::Control => Ok(CmdPaletteKeypressModifier::Control),
        v1::CommandPaletteKeypressModifier::Alt => Ok(CmdPaletteKeypressModifier::Alt),
    }
}

impl From<&CmdPaletteActionDefinition> for v1::CommandPaletteActionDefinition {
    fn from(definition: &CmdPaletteActionDefinition) -> Self {
        use v1::command_palette_action_definition::Value;

        let value = match definition {
            CmdPaletteActionDefinition::Keypress(keypress) => {
                Value::Keypress(v1::CommandPaletteKeypress {
                    key: keypress.key().to_string(),
                    modifier: keypress.modifier().map(|modifier| {
                        i32::from(v1::CommandPaletteKeypressModifier::from(modifier))
                    }),
                })
            }
            CmdPaletteActionDefinition::Text(text) => Value::Text(text.to_string()),
        };
        Self { value: Some(value) }
    }
}

impl TryFrom<v1::CommandPaletteActionDefinition> for CmdPaletteActionDefinition {
    type Error = DecodeModelError;

    fn try_from(definition: v1::CommandPaletteActionDefinition) -> Result<Self, Self::Error> {
        use v1::command_palette_action_definition::Value;

        match definition.value.ok_or(DecodeModelError::MissingField(
            "command_palette_action_definition.value",
        ))? {
            Value::Keypress(keypress) => Ok(Self::Keypress(
                CmdPaletteKeypress::try_new(
                    CmdPaletteKeypressKey::try_new(keypress.key).map_err(|_| {
                        DecodeModelError::InvalidField("command_palette_keypress.key")
                    })?,
                    keypress
                        .modifier
                        .map(decode_keypress_modifier)
                        .transpose()?,
                )
                .map_err(|_| DecodeModelError::InvalidField("command_palette_keypress"))?,
            )),
            Value::Text(text) => Ok(Self::Text(CmdPaletteActionText::try_new(text).map_err(
                |_| DecodeModelError::InvalidField("command_palette_action_definition.text"),
            )?)),
        }
    }
}

impl From<&CmdPaletteActionConfiguration> for v1::CommandPaletteActionConfiguration {
    fn from(configuration: &CmdPaletteActionConfiguration) -> Self {
        Self {
            label: configuration.label().to_string(),
            icon: configuration.icon().to_string(),
            definition: Some(configuration.definition().into()),
        }
    }
}

impl TryFrom<v1::CommandPaletteActionConfiguration> for CmdPaletteActionConfiguration {
    type Error = DecodeModelError;

    fn try_from(configuration: v1::CommandPaletteActionConfiguration) -> Result<Self, Self::Error> {
        Ok(Self::new(
            CmdPaletteItemLabel::try_new(configuration.label)
                .map_err(|_| DecodeModelError::InvalidField("command_palette_action.label"))?,
            CmdPaletteIcon::try_new(configuration.icon)
                .map_err(|_| DecodeModelError::InvalidField("command_palette_action.icon"))?,
            configuration
                .definition
                .ok_or(DecodeModelError::MissingField(
                    "command_palette_action.definition",
                ))?
                .try_into()?,
        ))
    }
}

impl From<&CmdPaletteAction> for v1::CommandPaletteAction {
    fn from(action: &CmdPaletteAction) -> Self {
        Self {
            command_palette_action_id: *action.id().as_ref(),
            configuration: Some(action.configuration().into()),
        }
    }
}

impl TryFrom<v1::CommandPaletteAction> for CmdPaletteAction {
    type Error = DecodeModelError;

    fn try_from(action: v1::CommandPaletteAction) -> Result<Self, Self::Error> {
        Ok(Self::new(
            CmdPaletteActionId::try_new(action.command_palette_action_id).map_err(|_| {
                DecodeModelError::InvalidField("command_palette_action.command_palette_action_id")
            })?,
            action
                .configuration
                .ok_or(DecodeModelError::MissingField(
                    "command_palette_action.configuration",
                ))?
                .try_into()?,
        ))
    }
}

impl From<CmdPaletteBuiltInAction> for v1::CommandPaletteBuiltInAction {
    fn from(action: CmdPaletteBuiltInAction) -> Self {
        match action {
            CmdPaletteBuiltInAction::OpenTerminalPicker => Self::OpenTerminalPicker,
            CmdPaletteBuiltInAction::CreateProjectSession => Self::CreateProjectSession,
            CmdPaletteBuiltInAction::PasteClipboard => Self::PasteClipboard,
            CmdPaletteBuiltInAction::BeginSelection => Self::BeginSelection,
            CmdPaletteBuiltInAction::OpenSettings => Self::OpenSettings,
            CmdPaletteBuiltInAction::CycleTheme => Self::CycleTheme,
            CmdPaletteBuiltInAction::Reconnect => Self::Reconnect,
        }
    }
}

fn decode_built_in_action(value: i32) -> Result<CmdPaletteBuiltInAction, DecodeModelError> {
    match v1::CommandPaletteBuiltInAction::try_from(value)
        .map_err(|_| DecodeModelError::UnknownEnum("command_palette_menu.built_in_action"))?
    {
        v1::CommandPaletteBuiltInAction::Unspecified => Err(DecodeModelError::UnknownEnum(
            "command_palette_menu.built_in_action",
        )),
        v1::CommandPaletteBuiltInAction::OpenTerminalPicker => {
            Ok(CmdPaletteBuiltInAction::OpenTerminalPicker)
        }
        v1::CommandPaletteBuiltInAction::CreateProjectSession => {
            Ok(CmdPaletteBuiltInAction::CreateProjectSession)
        }
        v1::CommandPaletteBuiltInAction::PasteClipboard => {
            Ok(CmdPaletteBuiltInAction::PasteClipboard)
        }
        v1::CommandPaletteBuiltInAction::BeginSelection => {
            Ok(CmdPaletteBuiltInAction::BeginSelection)
        }
        v1::CommandPaletteBuiltInAction::OpenSettings => Ok(CmdPaletteBuiltInAction::OpenSettings),
        v1::CommandPaletteBuiltInAction::CycleTheme => Ok(CmdPaletteBuiltInAction::CycleTheme),
        v1::CommandPaletteBuiltInAction::Reconnect => Ok(CmdPaletteBuiltInAction::Reconnect),
    }
}

impl From<&CmdPaletteMenuTarget> for v1::CommandPaletteMenuTarget {
    fn from(target: &CmdPaletteMenuTarget) -> Self {
        use v1::command_palette_menu_target::Value;

        let value = match target {
            CmdPaletteMenuTarget::CmdPaletteAction(action_id) => {
                Value::CommandPaletteActionId(*action_id.as_ref())
            }
            CmdPaletteMenuTarget::BuiltIn(action) => {
                Value::BuiltInAction(i32::from(v1::CommandPaletteBuiltInAction::from(*action)))
            }
            CmdPaletteMenuTarget::Menu(menu_id) => Value::CommandPaletteMenuId(*menu_id.as_ref()),
        };
        Self { value: Some(value) }
    }
}

impl TryFrom<v1::CommandPaletteMenuTarget> for CmdPaletteMenuTarget {
    type Error = DecodeModelError;

    fn try_from(target: v1::CommandPaletteMenuTarget) -> Result<Self, Self::Error> {
        use v1::command_palette_menu_target::Value;

        match target.value.ok_or(DecodeModelError::MissingField(
            "command_palette_menu.entries.value",
        ))? {
            Value::CommandPaletteActionId(action_id) => Ok(Self::CmdPaletteAction(
                CmdPaletteActionId::try_new(action_id).map_err(|_| {
                    DecodeModelError::InvalidField(
                        "command_palette_menu.entries.command_palette_action_id",
                    )
                })?,
            )),
            Value::BuiltInAction(action) => Ok(Self::BuiltIn(decode_built_in_action(action)?)),
            Value::CommandPaletteMenuId(menu_id) => Ok(Self::Menu(
                CmdPaletteMenuId::try_new(menu_id).map_err(|_| {
                    DecodeModelError::InvalidField(
                        "command_palette_menu.entries.command_palette_menu_id",
                    )
                })?,
            )),
        }
    }
}

impl From<&CmdPaletteMenu> for v1::CommandPaletteMenu {
    fn from(menu: &CmdPaletteMenu) -> Self {
        Self {
            command_palette_menu_id: *menu.id().as_ref(),
            label: menu.label().to_string(),
            icon: menu.icon().to_string(),
            entries: menu.entries().iter().map(Self::entry_from).collect(),
        }
    }
}

impl v1::CommandPaletteMenu {
    fn entry_from(target: &CmdPaletteMenuTarget) -> v1::CommandPaletteMenuTarget {
        target.into()
    }
}

impl TryFrom<v1::CommandPaletteMenu> for CmdPaletteMenu {
    type Error = DecodeModelError;

    fn try_from(menu: v1::CommandPaletteMenu) -> Result<Self, Self::Error> {
        Ok(Self::new(
            CmdPaletteMenuId::try_new(menu.command_palette_menu_id).map_err(|_| {
                DecodeModelError::InvalidField("command_palette_menu.command_palette_menu_id")
            })?,
            CmdPaletteItemLabel::try_new(menu.label)
                .map_err(|_| DecodeModelError::InvalidField("command_palette_menu.label"))?,
            CmdPaletteIcon::try_new(menu.icon)
                .map_err(|_| DecodeModelError::InvalidField("command_palette_menu.icon"))?,
            menu.entries
                .into_iter()
                .map(CmdPaletteMenuTarget::try_from)
                .collect::<Result<Vec<_>, _>>()?,
        ))
    }
}

#[allow(clippy::missing_errors_doc)]
pub fn decode_command_palette_graph(
    root_menu_id: i64,
    menus: Vec<v1::CommandPaletteMenu>,
) -> Result<CmdPaletteMenuGraph, DecodeModelError> {
    let root_menu_id = CmdPaletteMenuId::try_new(root_menu_id).map_err(|_| {
        DecodeModelError::InvalidField("profile_command_palette.root_command_palette_menu_id")
    })?;
    let menus = menus
        .into_iter()
        .map(CmdPaletteMenu::try_from)
        .collect::<Result<Vec<_>, _>>()?;
    CmdPaletteMenuGraph::try_new(root_menu_id, menus)
        .map_err(|_| DecodeModelError::InvalidField("profile_command_palette.menus"))
}

impl From<&ProfileCmdPalette> for v1::ProfileCommandPalette {
    fn from(command_palette: &ProfileCmdPalette) -> Self {
        Self {
            profile_name: command_palette.profile_name().as_str().to_owned(),
            root_command_palette_menu_id: *command_palette.graph().root_menu_id().as_ref(),
            menus: command_palette
                .graph()
                .menus()
                .iter()
                .map(v1::CommandPaletteMenu::from)
                .collect(),
            actions: command_palette
                .actions()
                .iter()
                .map(v1::CommandPaletteAction::from)
                .collect(),
        }
    }
}

impl TryFrom<v1::ProfileCommandPalette> for ProfileCmdPalette {
    type Error = DecodeModelError;

    fn try_from(command_palette: v1::ProfileCommandPalette) -> Result<Self, Self::Error> {
        let graph = decode_command_palette_graph(
            command_palette.root_command_palette_menu_id,
            command_palette.menus,
        )?;
        let actions = command_palette
            .actions
            .into_iter()
            .map(CmdPaletteAction::try_from)
            .collect::<Result<Vec<_>, _>>()?;
        Self::try_new(
            ProfileName::try_new(command_palette.profile_name).map_err(|_| {
                DecodeModelError::InvalidField("profile_command_palette.profile_name")
            })?,
            graph,
            actions,
        )
        .map_err(|_| DecodeModelError::InvalidField("profile_command_palette"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_response_round_trip_revalidates_the_model() {
        let project = Project::new_with_appearance(
            ProjectId::try_new("MUX").unwrap(),
            ProjectName::try_new("mimux").unwrap(),
            ProjectMuxSessionName::try_new("mimux").unwrap(),
            ProjectPath::try_new("/srv/mimux").unwrap(),
            Some(ProjectColor::try_new("#f47700").unwrap()),
            ProjectAppearance::with_color_override(
                ProjectIcon::try_new("gamepad-2").unwrap(),
                ProjectColor::try_new("#39a89f").unwrap(),
            ),
            ProjectStatus::Enabled,
        );

        let decoded = Project::try_from(v1::Project::from(&project)).unwrap();

        assert_eq!(decoded, project);
    }

    #[test]
    fn profile_response_rejects_an_unspecified_file_filter() {
        let profile = v1::Profile {
            name: "work".to_owned(),
            projects: Vec::new(),
            file_filter: v1::ProfileFileFilter::Unspecified.into(),
        };

        assert_eq!(
            Profile::try_from(profile),
            Err(DecodeModelError::UnknownEnum("profile_file_filter"))
        );
    }

    #[test]
    fn command_palette_action_rejects_a_missing_definition() {
        let action = v1::CommandPaletteAction {
            command_palette_action_id: 1,
            configuration: Some(v1::CommandPaletteActionConfiguration {
                label: "Search".to_owned(),
                icon: "search".to_owned(),
                definition: None,
            }),
        };

        assert_eq!(
            CmdPaletteAction::try_from(action),
            Err(DecodeModelError::MissingField(
                "command_palette_action.definition"
            ))
        );
    }
}
