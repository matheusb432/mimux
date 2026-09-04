use mimux_models::{
    CmdPaletteAction, CmdPaletteActionConfiguration, CmdPaletteActionDefinition,
    CmdPaletteActionId, CmdPaletteActionPlacement, CmdPaletteActionProfilePlacement,
    CmdPaletteActionText, CmdPaletteIcon, CmdPaletteItemLabel, CmdPaletteKeypress,
    CmdPaletteKeypressKey, CmdPaletteKeypressModifier, CmdPaletteMenu, CmdPaletteMenuGraph,
    CmdPaletteMenuId, CmdPaletteMenuPlacementOption, CmdPaletteMenuTarget, CmdPaletteTextAction,
    FileIconTheme, Profile, ProfileFileFilter, ProfileId, ProfileKeybarConfiguration, ProfileName,
    ProfileTerminalTab, ProfileTerminalTabs, Project, ProjectAppearance, ProjectColor,
    ProjectFileIgnoreMode, ProjectIcon, ProjectId, ProjectMoveDirection, ProjectMuxSessionName,
    ProjectName, ProjectPath, ProjectStatus, SessionName, TerminalActionTarget,
    TerminalBuiltInAction, TerminalShellLifecycle, ViewableFileExtensions, rgb_color::RgbColor,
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
            viewable_extensions: project
                .viewable_extensions()
                .as_slice()
                .iter()
                .map(ToString::to_string)
                .collect(),
            file_ignore_mode: i32::from(v1::ProjectFileIgnoreMode::from(
                project.file_ignore_mode(),
            )),
        }
    }
}

impl TryFrom<v1::Project> for Project {
    type Error = DecodeModelError;

    fn try_from(project: v1::Project) -> Result<Self, Self::Error> {
        let viewable_extensions = ViewableFileExtensions::try_new(project.viewable_extensions)
            .map_err(|_| DecodeModelError::InvalidField("project.viewable_extensions"))?;
        let file_ignore_mode = decode_project_file_ignore_mode(project.file_ignore_mode)?;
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
        )
        .with_viewable_extensions(viewable_extensions)
        .with_file_ignore_mode(file_ignore_mode))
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

impl From<ProjectFileIgnoreMode> for v1::ProjectFileIgnoreMode {
    fn from(mode: ProjectFileIgnoreMode) -> Self {
        match mode {
            ProjectFileIgnoreMode::ShowAll => Self::ShowAll,
            ProjectFileIgnoreMode::GitIgnore => Self::GitIgnore,
        }
    }
}

pub fn decode_project_file_ignore_mode(
    value: i32,
) -> Result<ProjectFileIgnoreMode, DecodeModelError> {
    match v1::ProjectFileIgnoreMode::try_from(value)
        .map_err(|_| DecodeModelError::UnknownEnum("project.file_ignore_mode"))?
    {
        v1::ProjectFileIgnoreMode::Unspecified => {
            Err(DecodeModelError::UnknownEnum("project.file_ignore_mode"))
        }
        v1::ProjectFileIgnoreMode::ShowAll => Ok(ProjectFileIgnoreMode::ShowAll),
        v1::ProjectFileIgnoreMode::GitIgnore => Ok(ProjectFileIgnoreMode::GitIgnore),
    }
}

impl From<TerminalShellLifecycle> for v1::TerminalShellLifecycle {
    fn from(lifecycle: TerminalShellLifecycle) -> Self {
        match lifecycle {
            TerminalShellLifecycle::Tmux => Self::Tmux,
            TerminalShellLifecycle::Shell => Self::Shell,
        }
    }
}

pub fn decode_terminal_shell_lifecycle(
    value: i32,
) -> Result<TerminalShellLifecycle, DecodeModelError> {
    match v1::TerminalShellLifecycle::try_from(value)
        .map_err(|_| DecodeModelError::UnknownEnum("terminal_shell_lifecycle"))?
    {
        v1::TerminalShellLifecycle::Unspecified => {
            Err(DecodeModelError::UnknownEnum("terminal_shell_lifecycle"))
        }
        v1::TerminalShellLifecycle::Tmux => Ok(TerminalShellLifecycle::Tmux),
        v1::TerminalShellLifecycle::Shell => Ok(TerminalShellLifecycle::Shell),
    }
}

impl From<FileIconTheme> for v1::FileIconTheme {
    fn from(theme: FileIconTheme) -> Self {
        match theme {
            FileIconTheme::CatppuccinLatte => Self::CatppuccinLatte,
            FileIconTheme::CatppuccinMacchiato => Self::CatppuccinMacchiato,
            FileIconTheme::Material => Self::Material,
        }
    }
}

pub fn decode_file_icon_theme(value: i32) -> Result<FileIconTheme, DecodeModelError> {
    match v1::FileIconTheme::try_from(value)
        .map_err(|_| DecodeModelError::UnknownEnum("file_icon_theme"))?
    {
        v1::FileIconTheme::Unspecified => Err(DecodeModelError::UnknownEnum("file_icon_theme")),
        v1::FileIconTheme::CatppuccinLatte => Ok(FileIconTheme::CatppuccinLatte),
        v1::FileIconTheme::CatppuccinMacchiato => Ok(FileIconTheme::CatppuccinMacchiato),
        v1::FileIconTheme::Material => Ok(FileIconTheme::Material),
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
            profile_id: *profile.id().as_ref(),
            name: profile.name().as_str().to_owned(),
            projects: profile
                .projects()
                .iter()
                .map(|project| v1::ProfileProject {
                    project_id: project.id().to_string(),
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
                ProjectId::try_new(project.project_id)
                    .map_err(|_| DecodeModelError::InvalidField("profile.projects.project_id"))
            })
            .collect::<Result<Vec<_>, DecodeModelError>>()?;
        Self::try_new(
            ProfileId::try_new(profile.profile_id)
                .map_err(|_| DecodeModelError::InvalidField("profile.profile_id"))?,
            ProfileName::try_new(profile.name)
                .map_err(|_| DecodeModelError::InvalidField("profile.name"))?,
            projects,
            decode_profile_file_filter(profile.file_filter)?,
        )
        .map_err(|_| DecodeModelError::InvalidField("profile.projects"))
    }
}

impl From<&ProfileTerminalTab> for v1::ProfileTerminalTab {
    fn from(tab: &ProfileTerminalTab) -> Self {
        Self {
            project_id: tab.project_id().to_string(),
            session_name: tab.session_name().to_string(),
        }
    }
}

impl TryFrom<v1::ProfileTerminalTab> for ProfileTerminalTab {
    type Error = DecodeModelError;

    fn try_from(tab: v1::ProfileTerminalTab) -> Result<Self, Self::Error> {
        let project_id = ProjectId::try_new(tab.project_id)
            .map_err(|_| DecodeModelError::InvalidField("profile_terminal_tab.project_id"))?;
        let session_name = SessionName::try_new(tab.session_name)
            .map_err(|_| DecodeModelError::InvalidField("profile_terminal_tab.session_name"))?;
        Ok(Self::new(project_id, session_name))
    }
}

impl From<&ProfileTerminalTabs> for v1::ProfileTerminalTabs {
    fn from(tabs: &ProfileTerminalTabs) -> Self {
        Self {
            profile_id: *tabs.profile_id().as_ref(),
            tabs: tabs
                .tabs()
                .iter()
                .map(v1::ProfileTerminalTab::from)
                .collect(),
        }
    }
}

impl TryFrom<v1::ProfileTerminalTabs> for ProfileTerminalTabs {
    type Error = DecodeModelError;

    fn try_from(tabs: v1::ProfileTerminalTabs) -> Result<Self, Self::Error> {
        let profile_id = ProfileId::try_new(tabs.profile_id)
            .map_err(|_| DecodeModelError::InvalidField("profile_terminal_tabs.profile_id"))?;
        let tabs = tabs
            .tabs
            .into_iter()
            .map(ProfileTerminalTab::try_from)
            .collect::<Result<Vec<_>, _>>()?;
        Self::try_new(profile_id, tabs)
            .map_err(|_| DecodeModelError::InvalidField("profile_terminal_tabs"))
    }
}

impl From<&[Profile]> for v1::ListProfilesResponse {
    fn from(profiles: &[Profile]) -> Self {
        Self {
            profiles: profiles.iter().map(v1::Profile::from).collect(),
        }
    }
}

impl TryFrom<v1::ListProfilesResponse> for Vec<Profile> {
    type Error = DecodeModelError;

    fn try_from(profiles: v1::ListProfilesResponse) -> Result<Self, Self::Error> {
        profiles
            .profiles
            .into_iter()
            .map(Profile::try_from)
            .collect()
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

fn encode_keypress_modifier(modifier: CmdPaletteKeypressModifier) -> i32 {
    i32::from(v1::CommandPaletteKeypressModifier::from(modifier))
}

impl From<&CmdPaletteActionDefinition> for v1::CommandPaletteActionDefinition {
    fn from(definition: &CmdPaletteActionDefinition) -> Self {
        use v1::command_palette_action_definition::Value;

        let (value, submit) = match definition {
            CmdPaletteActionDefinition::Keypress(keypress) => (
                Value::Keypress(v1::CommandPaletteKeypress {
                    key: keypress.key().to_string(),
                    modifier: keypress.modifier().map(encode_keypress_modifier),
                }),
                false,
            ),
            CmdPaletteActionDefinition::Text(action) => {
                (Value::Text(action.text().to_string()), action.submit())
            }
        };
        Self {
            value: Some(value),
            submit,
        }
    }
}

impl TryFrom<v1::CommandPaletteActionDefinition> for CmdPaletteActionDefinition {
    type Error = DecodeModelError;

    fn try_from(definition: v1::CommandPaletteActionDefinition) -> Result<Self, Self::Error> {
        use v1::command_palette_action_definition::Value;

        let value = definition.value.ok_or(DecodeModelError::MissingField(
            "command_palette_action_definition.value",
        ))?;
        match (value, definition.submit) {
            (Value::Keypress(keypress), false) => Ok(Self::Keypress(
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
            (Value::Text(text), submit) => Ok(Self::Text(CmdPaletteTextAction::new(
                CmdPaletteActionText::try_new(text).map_err(|_| {
                    DecodeModelError::InvalidField("command_palette_action_definition.text")
                })?,
                submit,
            ))),
            (Value::Keypress(_), true) => Err(DecodeModelError::InvalidField(
                "command_palette_action_definition.submit",
            )),
        }
    }
}

impl From<&CmdPaletteActionConfiguration> for v1::CommandPaletteActionConfiguration {
    fn from(configuration: &CmdPaletteActionConfiguration) -> Self {
        Self {
            label: configuration.label().map(ToString::to_string),
            icon: configuration.icon().to_string(),
            color_override: configuration
                .color_override()
                .map(|color| color.to_string()),
            definition: Some(configuration.definition().into()),
        }
    }
}

impl TryFrom<v1::CommandPaletteActionConfiguration> for CmdPaletteActionConfiguration {
    type Error = DecodeModelError;

    fn try_from(configuration: v1::CommandPaletteActionConfiguration) -> Result<Self, Self::Error> {
        let color_override = configuration
            .color_override
            .map(RgbColor::try_new)
            .transpose()
            .map_err(|_| DecodeModelError::InvalidField("command_palette_action.color_override"))?;
        Ok(Self::new(
            configuration
                .label
                .map(CmdPaletteItemLabel::try_new)
                .transpose()
                .map_err(|_| DecodeModelError::InvalidField("command_palette_action.label"))?,
            CmdPaletteIcon::try_new(configuration.icon)
                .map_err(|_| DecodeModelError::InvalidField("command_palette_action.icon"))?,
            configuration
                .definition
                .ok_or(DecodeModelError::MissingField(
                    "command_palette_action.definition",
                ))?
                .try_into()?,
        )
        .with_color_override(color_override))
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
            decode_action_id(
                action.command_palette_action_id,
                "command_palette_action.command_palette_action_id",
            )?,
            action
                .configuration
                .ok_or(DecodeModelError::MissingField(
                    "command_palette_action.configuration",
                ))?
                .try_into()?,
        ))
    }
}

impl From<&CmdPaletteMenuPlacementOption> for v1::CommandPaletteMenuPlacementOption {
    fn from(option: &CmdPaletteMenuPlacementOption) -> Self {
        Self {
            command_palette_menu_id: *option.menu_id().as_ref(),
            label: option.label().to_string(),
            root: option.root(),
        }
    }
}

impl TryFrom<v1::CommandPaletteMenuPlacementOption> for CmdPaletteMenuPlacementOption {
    type Error = DecodeModelError;

    fn try_from(option: v1::CommandPaletteMenuPlacementOption) -> Result<Self, Self::Error> {
        Ok(Self::new(
            CmdPaletteMenuId::try_new(option.command_palette_menu_id).map_err(|_| {
                DecodeModelError::InvalidField(
                    "command_palette_menu_placement_option.command_palette_menu_id",
                )
            })?,
            CmdPaletteItemLabel::try_new(option.label).map_err(|_| {
                DecodeModelError::InvalidField("command_palette_menu_placement_option.label")
            })?,
            option.root,
        ))
    }
}

impl From<&CmdPaletteActionPlacement> for v1::CommandPaletteActionPlacement {
    fn from(placement: &CmdPaletteActionPlacement) -> Self {
        Self {
            profile_id: *placement.profile_id().as_ref(),
            command_palette_menu_ids: placement
                .command_palette_menu_ids()
                .iter()
                .map(|menu_id| *menu_id.as_ref())
                .collect(),
            keybar: placement.keybar(),
        }
    }
}

fn decode_action_placement_menu_id(menu_id: i64) -> Result<CmdPaletteMenuId, DecodeModelError> {
    CmdPaletteMenuId::try_new(menu_id).map_err(|_| {
        DecodeModelError::InvalidField("command_palette_action_placement.command_palette_menu_ids")
    })
}

impl TryFrom<v1::CommandPaletteActionPlacement> for CmdPaletteActionPlacement {
    type Error = DecodeModelError;

    fn try_from(placement: v1::CommandPaletteActionPlacement) -> Result<Self, Self::Error> {
        let profile_id = ProfileId::try_new(placement.profile_id).map_err(|_| {
            DecodeModelError::InvalidField("command_palette_action_placement.profile_id")
        })?;
        let menu_ids = placement
            .command_palette_menu_ids
            .into_iter()
            .map(decode_action_placement_menu_id)
            .collect::<Result<Vec<_>, _>>()?;
        Self::try_new(profile_id, menu_ids, placement.keybar)
            .map_err(|_| DecodeModelError::InvalidField("command_palette_action_placement"))
    }
}

impl From<&CmdPaletteActionProfilePlacement> for v1::CommandPaletteActionProfilePlacement {
    fn from(profile: &CmdPaletteActionProfilePlacement) -> Self {
        Self {
            profile_name: profile.profile_name().to_string(),
            command_palette_menus: profile.menu_options().iter().map(Into::into).collect(),
            placement: Some(profile.placement().into()),
        }
    }
}

impl TryFrom<v1::CommandPaletteActionProfilePlacement> for CmdPaletteActionProfilePlacement {
    type Error = DecodeModelError;

    fn try_from(profile: v1::CommandPaletteActionProfilePlacement) -> Result<Self, Self::Error> {
        let profile_name = ProfileName::try_new(profile.profile_name).map_err(|_| {
            DecodeModelError::InvalidField("command_palette_action_profile_placement.profile_name")
        })?;
        let menu_options = profile
            .command_palette_menus
            .into_iter()
            .map(TryInto::try_into)
            .collect::<Result<Vec<_>, _>>()?;
        let placement = profile
            .placement
            .ok_or(DecodeModelError::MissingField(
                "command_palette_action_profile_placement.placement",
            ))?
            .try_into()?;
        Self::try_new(profile_name, menu_options, placement)
            .map_err(|_| DecodeModelError::InvalidField("command_palette_action_profile_placement"))
    }
}

fn decode_action_id(
    value: i64,
    field: &'static str,
) -> Result<CmdPaletteActionId, DecodeModelError> {
    CmdPaletteActionId::try_new(value).map_err(|_| DecodeModelError::InvalidField(field))
}

impl From<TerminalBuiltInAction> for v1::TerminalBuiltInAction {
    fn from(action: TerminalBuiltInAction) -> Self {
        match action {
            TerminalBuiltInAction::Escape => Self::Escape,
            TerminalBuiltInAction::Tab => Self::Tab,
            TerminalBuiltInAction::Control => Self::Control,
            TerminalBuiltInAction::Alt => Self::Alt,
            TerminalBuiltInAction::Interrupt => Self::Interrupt,
            TerminalBuiltInAction::Backspace => Self::Backspace,
            TerminalBuiltInAction::Left => Self::Left,
            TerminalBuiltInAction::Up => Self::Up,
            TerminalBuiltInAction::Down => Self::Down,
            TerminalBuiltInAction::Right => Self::Right,
            TerminalBuiltInAction::Home => Self::Home,
            TerminalBuiltInAction::End => Self::End,
            TerminalBuiltInAction::OpenTerminalPicker => Self::OpenTerminalPicker,
            TerminalBuiltInAction::CreateProjectSession => Self::CreateProjectSession,
            TerminalBuiltInAction::PasteClipboard => Self::PasteClipboard,
            TerminalBuiltInAction::BeginSelection => Self::BeginSelection,
            TerminalBuiltInAction::OpenSettings => Self::OpenSettings,
            TerminalBuiltInAction::CycleTheme => Self::CycleTheme,
        }
    }
}

fn decode_built_in_action(
    value: i32,
    field: &'static str,
) -> Result<TerminalBuiltInAction, DecodeModelError> {
    match v1::TerminalBuiltInAction::try_from(value)
        .map_err(|_| DecodeModelError::UnknownEnum(field))?
    {
        v1::TerminalBuiltInAction::Unspecified => Err(DecodeModelError::UnknownEnum(field)),
        v1::TerminalBuiltInAction::Escape => Ok(TerminalBuiltInAction::Escape),
        v1::TerminalBuiltInAction::Tab => Ok(TerminalBuiltInAction::Tab),
        v1::TerminalBuiltInAction::Control => Ok(TerminalBuiltInAction::Control),
        v1::TerminalBuiltInAction::Alt => Ok(TerminalBuiltInAction::Alt),
        v1::TerminalBuiltInAction::Interrupt => Ok(TerminalBuiltInAction::Interrupt),
        v1::TerminalBuiltInAction::Backspace => Ok(TerminalBuiltInAction::Backspace),
        v1::TerminalBuiltInAction::Left => Ok(TerminalBuiltInAction::Left),
        v1::TerminalBuiltInAction::Up => Ok(TerminalBuiltInAction::Up),
        v1::TerminalBuiltInAction::Down => Ok(TerminalBuiltInAction::Down),
        v1::TerminalBuiltInAction::Right => Ok(TerminalBuiltInAction::Right),
        v1::TerminalBuiltInAction::Home => Ok(TerminalBuiltInAction::Home),
        v1::TerminalBuiltInAction::End => Ok(TerminalBuiltInAction::End),
        v1::TerminalBuiltInAction::OpenTerminalPicker => {
            Ok(TerminalBuiltInAction::OpenTerminalPicker)
        }
        v1::TerminalBuiltInAction::CreateProjectSession => {
            Ok(TerminalBuiltInAction::CreateProjectSession)
        }
        v1::TerminalBuiltInAction::PasteClipboard => Ok(TerminalBuiltInAction::PasteClipboard),
        v1::TerminalBuiltInAction::BeginSelection => Ok(TerminalBuiltInAction::BeginSelection),
        v1::TerminalBuiltInAction::OpenSettings => Ok(TerminalBuiltInAction::OpenSettings),
        v1::TerminalBuiltInAction::CycleTheme => Ok(TerminalBuiltInAction::CycleTheme),
    }
}

impl From<&TerminalActionTarget> for v1::TerminalActionTarget {
    fn from(target: &TerminalActionTarget) -> Self {
        use v1::terminal_action_target::Value;

        let value = match target {
            TerminalActionTarget::Custom(action_id) => {
                Value::CommandPaletteActionId(*action_id.as_ref())
            }
            TerminalActionTarget::BuiltIn(action) => {
                Value::BuiltInAction(i32::from(v1::TerminalBuiltInAction::from(*action)))
            }
        };
        Self { value: Some(value) }
    }
}

impl TryFrom<v1::TerminalActionTarget> for TerminalActionTarget {
    type Error = DecodeModelError;

    fn try_from(target: v1::TerminalActionTarget) -> Result<Self, Self::Error> {
        use v1::terminal_action_target::Value;

        match target.value.ok_or(DecodeModelError::MissingField(
            "terminal_action_target.value",
        ))? {
            Value::CommandPaletteActionId(action_id) => Ok(Self::Custom(decode_action_id(
                action_id,
                "terminal_action_target.command_palette_action_id",
            )?)),
            Value::BuiltInAction(action) => Ok(Self::BuiltIn(decode_built_in_action(
                action,
                "terminal_action_target.built_in_action",
            )?)),
        }
    }
}

#[allow(clippy::missing_errors_doc)]
pub fn decode_profile_keybar_configuration(
    actions: Vec<v1::TerminalActionTarget>,
) -> Result<ProfileKeybarConfiguration, DecodeModelError> {
    let placements = actions
        .into_iter()
        .map(TerminalActionTarget::try_from)
        .collect::<Result<Vec<_>, _>>()?;
    ProfileKeybarConfiguration::try_new(placements)
        .map_err(|_| DecodeModelError::InvalidField("profile_keybar.actions"))
}

impl From<&CmdPaletteMenuTarget> for v1::CommandPaletteMenuTarget {
    fn from(target: &CmdPaletteMenuTarget) -> Self {
        use v1::command_palette_menu_target::Value;

        let value = match target {
            CmdPaletteMenuTarget::Action(TerminalActionTarget::Custom(action_id)) => {
                Value::CommandPaletteActionId(*action_id.as_ref())
            }
            CmdPaletteMenuTarget::Action(TerminalActionTarget::BuiltIn(action)) => {
                Value::BuiltInAction(i32::from(v1::TerminalBuiltInAction::from(*action)))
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
            Value::CommandPaletteActionId(action_id) => Ok(Self::Action(
                TerminalActionTarget::Custom(decode_action_id(
                    action_id,
                    "command_palette_menu.entries.command_palette_action_id",
                )?),
            )),
            Value::BuiltInAction(action) => Ok(Self::Action(TerminalActionTarget::BuiltIn(
                decode_built_in_action(action, "command_palette_menu.entries.built_in_action")?,
            ))),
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

impl From<&CmdPaletteMenuGraph> for v1::CommandPaletteMenuGraph {
    fn from(graph: &CmdPaletteMenuGraph) -> Self {
        Self {
            root_command_palette_menu_id: *graph.root_menu_id().as_ref(),
            menus: graph
                .menus()
                .iter()
                .map(v1::CommandPaletteMenu::from)
                .collect(),
        }
    }
}

impl TryFrom<v1::CommandPaletteMenuGraph> for CmdPaletteMenuGraph {
    type Error = DecodeModelError;

    fn try_from(graph: v1::CommandPaletteMenuGraph) -> Result<Self, Self::Error> {
        decode_command_palette_graph(graph.root_command_palette_menu_id, graph.menus)
    }
}

impl From<&ProfileKeybarConfiguration> for v1::ProfileKeybarConfiguration {
    fn from(configuration: &ProfileKeybarConfiguration) -> Self {
        Self {
            actions: configuration
                .placements()
                .iter()
                .map(v1::TerminalActionTarget::from)
                .collect(),
        }
    }
}

impl TryFrom<v1::ProfileKeybarConfiguration> for ProfileKeybarConfiguration {
    type Error = DecodeModelError;

    fn try_from(configuration: v1::ProfileKeybarConfiguration) -> Result<Self, Self::Error> {
        decode_profile_keybar_configuration(configuration.actions)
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
        )
        .with_file_ignore_mode(ProjectFileIgnoreMode::ShowAll);

        let decoded = Project::try_from(v1::Project::from(&project)).unwrap();

        assert_eq!(decoded, project);
    }

    #[test]
    fn profile_response_rejects_an_unspecified_file_filter() {
        let profile = v1::Profile {
            profile_id: 1,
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
    fn profile_terminal_tabs_round_trip_preserves_tab_ownership() {
        let tabs = ProfileTerminalTabs::try_new(
            ProfileId::try_new(9).unwrap(),
            vec![
                ProfileTerminalTab::new(
                    ProjectId::try_new("MUX").unwrap(),
                    SessionName::try_new("mimux").unwrap(),
                ),
                ProfileTerminalTab::new(
                    ProjectId::try_new("MUX").unwrap(),
                    SessionName::try_new("mimux-1").unwrap(),
                ),
            ],
        )
        .unwrap();

        let decoded = ProfileTerminalTabs::try_from(v1::ProfileTerminalTabs::from(&tabs)).unwrap();

        assert_eq!(decoded, tabs);
    }

    #[test]
    fn terminal_shell_lifecycle_round_trips_and_rejects_unspecified() {
        for lifecycle in [TerminalShellLifecycle::Tmux, TerminalShellLifecycle::Shell] {
            let encoded = i32::from(v1::TerminalShellLifecycle::from(lifecycle));
            assert_eq!(decode_terminal_shell_lifecycle(encoded).unwrap(), lifecycle);
        }
        assert_eq!(
            decode_terminal_shell_lifecycle(v1::TerminalShellLifecycle::Unspecified.into()),
            Err(DecodeModelError::UnknownEnum("terminal_shell_lifecycle"))
        );
    }

    #[test]
    fn file_icon_theme_round_trips_and_rejects_unspecified() {
        for theme in FileIconTheme::ALL {
            let encoded = i32::from(v1::FileIconTheme::from(theme));
            assert_eq!(decode_file_icon_theme(encoded).unwrap(), theme);
        }
        assert_eq!(
            decode_file_icon_theme(v1::FileIconTheme::Unspecified.into()),
            Err(DecodeModelError::UnknownEnum("file_icon_theme"))
        );
    }

    #[test]
    fn command_palette_action_rejects_a_missing_definition() {
        let action = v1::CommandPaletteAction {
            command_palette_action_id: 1,
            configuration: Some(v1::CommandPaletteActionConfiguration {
                label: Some("Search".to_owned()),
                icon: "search".to_owned(),
                color_override: None,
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

    #[test]
    fn command_palette_text_action_round_trip_retains_submit() {
        let definition = CmdPaletteActionDefinition::Text(CmdPaletteTextAction::new(
            CmdPaletteActionText::try_new("git status --short").unwrap(),
            true,
        ));

        let encoded = v1::CommandPaletteActionDefinition::from(&definition);
        let decoded = CmdPaletteActionDefinition::try_from(encoded).unwrap();

        assert_eq!(decoded, definition);
    }

    #[test]
    fn command_palette_action_round_trip_retains_an_absent_label() {
        let configuration = CmdPaletteActionConfiguration::new(
            None,
            CmdPaletteIcon::try_new("terminal").unwrap(),
            CmdPaletteActionDefinition::Text(CmdPaletteTextAction::new(
                CmdPaletteActionText::try_new("hx").unwrap(),
                true,
            )),
        );

        let encoded = v1::CommandPaletteActionConfiguration::from(&configuration);
        assert_eq!(encoded.label, None);
        assert_eq!(
            CmdPaletteActionConfiguration::try_from(encoded).unwrap(),
            configuration
        );
    }

    #[test]
    fn command_palette_action_profile_placement_round_trip_keeps_all_destinations() {
        let profile_id = ProfileId::try_new(4).unwrap();
        let root_menu_id = CmdPaletteMenuId::try_new(8).unwrap();
        let submenu_id = CmdPaletteMenuId::try_new(9).unwrap();
        let placement =
            CmdPaletteActionPlacement::try_new(profile_id, vec![root_menu_id, submenu_id], true)
                .unwrap();
        let profile = CmdPaletteActionProfilePlacement::try_new(
            ProfileName::try_new("work").unwrap(),
            vec![
                CmdPaletteMenuPlacementOption::new(
                    root_menu_id,
                    CmdPaletteItemLabel::try_new("Main").unwrap(),
                    true,
                ),
                CmdPaletteMenuPlacementOption::new(
                    submenu_id,
                    CmdPaletteItemLabel::try_new("Tools").unwrap(),
                    false,
                ),
            ],
            placement,
        )
        .unwrap();

        let wire = v1::CommandPaletteActionProfilePlacement::from(&profile);
        let decoded = CmdPaletteActionProfilePlacement::try_from(wire).unwrap();

        assert_eq!(decoded, profile);
    }

    #[test]
    fn command_palette_action_placement_rejects_duplicate_menu_destinations() {
        let wire = v1::CommandPaletteActionPlacement {
            profile_id: 4,
            command_palette_menu_ids: vec![8, 8],
            keybar: false,
        };

        assert_eq!(
            CmdPaletteActionPlacement::try_from(wire),
            Err(DecodeModelError::InvalidField(
                "command_palette_action_placement"
            ))
        );
    }

    #[test]
    fn command_palette_keypress_rejects_submit() {
        let definition = v1::CommandPaletteActionDefinition {
            value: Some(v1::command_palette_action_definition::Value::Keypress(
                v1::CommandPaletteKeypress {
                    key: "g".to_owned(),
                    modifier: Some(v1::CommandPaletteKeypressModifier::Control.into()),
                },
            )),
            submit: true,
        };

        assert_eq!(
            CmdPaletteActionDefinition::try_from(definition),
            Err(DecodeModelError::InvalidField(
                "command_palette_action_definition.submit"
            ))
        );
    }
}
