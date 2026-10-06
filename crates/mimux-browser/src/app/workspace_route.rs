use mimux_models::{Project, ProjectId, SessionName};

use crate::views::projects::workspace_navigation::ProjectSection;

pub(super) const WORKSPACES_SEGMENT: &str = "workspaces";
pub(super) const PROJECTS_SEGMENT: &str = "projects";
pub(super) const PROJECT_PARAMETER: &str = "project";
pub(super) const SLOT_PARAMETER: &str = "slot";
pub(super) const SECTION_PARAMETER: &str = "section";
pub(super) const TERMINAL_QUERY: &str = "term";
pub(super) const SECTION_QUERY: &str = "view";
pub(super) const DIRECTORY_QUERY: &str = "directory";
pub(super) const UPLOADS_QUERY: &str = "uploads";
pub(super) const ENABLED_QUERY_VALUE: &str = "1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WorkspaceSlot {
    First,
    Second,
    Third,
}

impl WorkspaceSlot {
    const FIRST: &str = "1";
    const SECOND: &str = "2";
    const THIRD: &str = "3";
    const FIRST_BYTES: &[u8] = Self::FIRST.as_bytes();
    const SECOND_BYTES: &[u8] = Self::SECOND.as_bytes();
    const THIRD_BYTES: &[u8] = Self::THIRD.as_bytes();
    const fn parse(value: &str) -> Option<Self> {
        match value.as_bytes() {
            Self::FIRST_BYTES => Some(Self::First),
            Self::SECOND_BYTES => Some(Self::Second),
            Self::THIRD_BYTES => Some(Self::Third),
            _ => None,
        }
    }
    const fn index(self) -> usize {
        match self {
            Self::First => 0,
            Self::Second => 1,
            Self::Third => 2,
        }
    }
    const fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(Self::First),
            1 => Some(Self::Second),
            2 => Some(Self::Third),
            _ => None,
        }
    }
    const fn segment(self) -> &'static str {
        match self {
            Self::First => Self::FIRST,
            Self::Second => Self::SECOND,
            Self::Third => Self::THIRD,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WorkspaceRoute {
    pub project: ProjectId,
    slot: WorkspaceSlot,
    pub section: ProjectSection,
    pub directory: Option<String>,
    pub uploads: bool,
}

impl WorkspaceRoute {
    pub fn parse(path: &str, query: &str) -> Option<Self> {
        let mut segments = path.strip_prefix('/')?.split('/');
        if segments.next()? != WORKSPACES_SEGMENT || segments.next()? != PROJECTS_SEGMENT {
            return None;
        }
        let project = ProjectId::try_new(segments.next()?.to_owned()).ok()?;
        let slot = WorkspaceSlot::parse(segments.next()?)?;
        let section = ProjectSection::parse(segments.next()?)?;
        if segments.next().is_some() {
            return None;
        }
        let query = url::form_urlencoded::parse(query.trim_start_matches('?').as_bytes());
        let mut route = Self {
            project,
            slot,
            section,
            directory: None,
            uploads: false,
        };
        for (key, value) in query {
            match key.as_ref() {
                DIRECTORY_QUERY => route.directory = Some(value.into_owned()),
                UPLOADS_QUERY => route.uploads = value == ENABLED_QUERY_VALUE,
                _ => {}
            }
        }
        Some(route)
    }

    pub fn for_session(project: &Project, name: &SessionName) -> Option<Self> {
        let slot = project
            .mux_session_name()
            .allowed_session_names()
            .iter()
            .position(|candidate| candidate == name)?;
        Some(Self {
            project: project.id().clone(),
            slot: WorkspaceSlot::from_index(slot)?,
            section: ProjectSection::Terminal,
            directory: None,
            uploads: false,
        })
    }

    pub fn same_context(&self, other: &Self) -> bool {
        self.project == other.project && self.slot == other.slot
    }

    pub fn session(&self, projects: &[Project]) -> Option<SessionName> {
        let project = projects
            .iter()
            .find(|project| project.id() == &self.project)?;
        let name = project.mux_session_name().allowed_session_names()[self.slot.index()].clone();
        if projects.iter().any(|other| {
            other.id() != project.id()
                && SessionName::from(other.mux_session_name().clone()) == name
        }) {
            return None;
        }
        Some(name)
    }

    pub fn url(&self) -> String {
        let section = self.section.path();
        let path = format!(
            "/{WORKSPACES_SEGMENT}/{PROJECTS_SEGMENT}/{}/{}/{section}",
            self.project.to_string().to_ascii_lowercase(),
            self.slot.segment()
        );
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        if let Some(directory) = &self.directory {
            query.append_pair(DIRECTORY_QUERY, directory);
        }
        if self.uploads {
            query.append_pair(UPLOADS_QUERY, ENABLED_QUERY_VALUE);
        }
        let query = query.finish();
        if query.is_empty() {
            path
        } else {
            format!("{path}?{query}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_routes_preserve_slot_and_file_location() {
        let route = WorkspaceRoute::parse(
            "/workspaces/projects/mux/2/files",
            "directory=%2Fwork%2Fa%20b&uploads=1",
        )
        .unwrap();
        assert_eq!(route.project.as_ref(), "MUX");
        assert_eq!(route.slot, WorkspaceSlot::Second);
        assert_eq!(
            route.url(),
            "/workspaces/projects/mux/2/files?directory=%2Fwork%2Fa+b&uploads=1"
        );
        for path in [
            "/workspaces/projects/mux/0/files",
            "/workspaces/projects/mux/4/files",
            "/workspaces/projects/mux/1/unknown",
            "/workspaces/projects/mux/1/files/extra",
        ] {
            assert!(WorkspaceRoute::parse(path, "").is_none());
        }
    }
}
