#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ProjectTerminalTabTitle {
    #[default]
    IconSessionName,
    IconProjectName,
    SessionName,
    ProjectName,
    Icon,
}

impl ProjectTerminalTabTitle {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::IconSessionName => "icon_session_name",
            Self::IconProjectName => "icon_project_name",
            Self::SessionName => "session_name",
            Self::ProjectName => "project_name",
            Self::Icon => "icon",
        }
    }
}

impl TryFrom<&str> for ProjectTerminalTabTitle {
    type Error = ProjectTerminalTabTitleError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "icon_session_name" => Ok(Self::IconSessionName),
            "icon_project_name" => Ok(Self::IconProjectName),
            "session_name" => Ok(Self::SessionName),
            "project_name" => Ok(Self::ProjectName),
            "icon" => Ok(Self::Icon),
            _ => Err(ProjectTerminalTabTitleError),
        }
    }
}

#[derive(Clone, Copy, Debug, thiserror::Error)]
#[error("invalid project terminal tab title")]
pub struct ProjectTerminalTabTitleError;
