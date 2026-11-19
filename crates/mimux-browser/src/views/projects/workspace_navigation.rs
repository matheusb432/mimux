use std::fmt::{self, Display, Formatter};

use leptos::prelude::*;
use mimux_models::{Project, apps::AppId};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum ProjectSection {
    #[default]
    Terminal,
    Files,
    /// The project's open pwf tasks.
    Tasks,
    /// Project settings, which the workspace's gear opens rather than its drawer.
    Settings,
    /// A configured local app, framed for the workspace's project.
    App(AppId),
}

impl ProjectSection {
    pub(crate) const TERMINAL: &str = "terminal";
    pub(crate) const FILES: &str = "files";
    pub(crate) const TASKS: &str = "tasks";
    pub(crate) const SETTINGS: &str = "settings";
    /// The path segment app sections start with, followed by the app's ID.
    pub(crate) const APPS: &str = "apps";
    const TERMINAL_BYTES: &[u8] = Self::TERMINAL.as_bytes();
    const FILES_BYTES: &[u8] = Self::FILES.as_bytes();
    const TASKS_BYTES: &[u8] = Self::TASKS.as_bytes();
    const SETTINGS_BYTES: &[u8] = Self::SETTINGS.as_bytes();

    /// Parses the sections whose path is one fixed segment.
    pub(crate) const fn parse_fixed(value: &str) -> Option<Self> {
        match value.as_bytes() {
            Self::TERMINAL_BYTES => Some(Self::Terminal),
            Self::FILES_BYTES => Some(Self::Files),
            Self::TASKS_BYTES => Some(Self::Tasks),
            Self::SETTINGS_BYTES => Some(Self::Settings),
            _ => None,
        }
    }

    /// Parses a section's path: a fixed segment, or `apps/<id>`.
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value.split_once('/') {
            Some((Self::APPS, id)) => AppId::try_new(id.to_owned()).ok().map(Self::App),
            Some(_) => None,
            None => Self::parse_fixed(value),
        }
    }

    pub(crate) const fn app(&self) -> Option<&AppId> {
        match self {
            Self::App(app) => Some(app),
            Self::Terminal | Self::Files | Self::Tasks | Self::Settings => None,
        }
    }
}

/// Writes the section's path, which [`ProjectSection::parse`] reads back.
impl Display for ProjectSection {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Terminal => formatter.write_str(Self::TERMINAL),
            Self::Files => formatter.write_str(Self::FILES),
            Self::Tasks => formatter.write_str(Self::TASKS),
            Self::Settings => formatter.write_str(Self::SETTINGS),
            Self::App(app) => write!(formatter, "{}/{app}", Self::APPS),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ProjectWorkspaceNavigation {
    pub(crate) section: Memo<ProjectSection>,
    pub(crate) project: Memo<Option<Project>>,
    /// Shows a section of the current context, an app's at the link its frame last reported;
    /// settings open through [`Self::open_settings`].
    pub(crate) select: Callback<ProjectSection>,
    /// Opens the current context's project settings as a new history entry, remembering the
    /// section it leaves.
    pub(crate) open_settings: Callback<()>,
    /// Leaves the current context's project settings for the section they opened from, or
    /// Terminal when that is unknown.
    pub(crate) leave_settings: Callback<()>,
    pub(crate) section_for: Callback<mimux_models::HostSession, ProjectSection>,
    pub(crate) target: Memo<Option<mimux_models::HostSession>>,
}

#[derive(Clone, Copy)]
pub(crate) struct WorkspacePanelVisible(pub(crate) Memo<bool>);
