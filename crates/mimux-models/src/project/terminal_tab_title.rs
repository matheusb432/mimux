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

    #[must_use]
    pub const fn shows_icon(self) -> bool {
        matches!(
            self,
            Self::IconSessionName | Self::IconProjectName | Self::Icon
        )
    }

    #[must_use]
    pub const fn shows_name(self) -> bool {
        !matches!(self, Self::Icon)
    }

    /// The name a project's tab shows, or `None` for an icon-only tab.
    #[must_use]
    pub const fn name<'a>(self, project_name: &'a str, session_name: &'a str) -> Option<&'a str> {
        match self {
            Self::IconSessionName | Self::SessionName => Some(session_name),
            Self::IconProjectName | Self::ProjectName => Some(project_name),
            Self::Icon => None,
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
