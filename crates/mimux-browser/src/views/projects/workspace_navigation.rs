use leptos::prelude::*;
use mimux_models::Project;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ProjectSection {
    #[default]
    Terminal,
    Files,
    Settings,
}

impl ProjectSection {
    pub(crate) const TERMINAL: &str = "terminal";
    pub(crate) const FILES: &str = "files";
    pub(crate) const SETTINGS: &str = "settings";
    const TERMINAL_BYTES: &[u8] = Self::TERMINAL.as_bytes();
    const FILES_BYTES: &[u8] = Self::FILES.as_bytes();
    const SETTINGS_BYTES: &[u8] = Self::SETTINGS.as_bytes();
    pub(crate) const fn parse(value: &str) -> Option<Self> {
        match value.as_bytes() {
            Self::TERMINAL_BYTES => Some(Self::Terminal),
            Self::FILES_BYTES => Some(Self::Files),
            Self::SETTINGS_BYTES => Some(Self::Settings),
            _ => None,
        }
    }
    pub(crate) const fn path(self) -> &'static str {
        match self {
            Self::Terminal => Self::TERMINAL,
            Self::Files => Self::FILES,
            Self::Settings => Self::SETTINGS,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ProjectWorkspaceNavigation {
    pub(crate) section: Memo<ProjectSection>,
    pub(crate) project: Memo<Option<Project>>,
    pub(crate) select: Callback<ProjectSection>,
    pub(crate) section_for: Callback<mimux_models::HostSession, ProjectSection>,
    pub(crate) target: Memo<Option<mimux_models::HostSession>>,
}

#[derive(Clone, Copy)]
pub(crate) struct WorkspacePanelVisible(pub(crate) Memo<bool>);
