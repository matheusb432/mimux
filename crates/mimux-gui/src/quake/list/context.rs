//! What the quake list reads from the window shell: the quake's tabs, the catalog, and the
//! running sessions outside every project, with the machine and project each session belongs to.

use mimux_models::{
    HostSession, ProjectColor, ProjectIcon, ProjectId, RemoteHost, RemoteHostListing,
    agents::SessionMark,
    terminal_catalog::{TerminalCatalog, TerminalCatalogSession},
};

use super::Machine;
use crate::window_shell::{WindowShell, tabs::NativeTabId};

/// What the list reads from the window shell.
pub struct QuakeContext<'a> {
    /// The quake's session tabs in order.
    pub tabs: Vec<QuakeTab<'a>>,
    pub catalog: Option<&'a TerminalCatalog>,
    /// Running sessions outside every project on every machine, including those the quake shows.
    pub sessions_outside_projects: &'a [HostSession],
}

pub struct QuakeTab<'a> {
    pub id: NativeTabId,
    pub session: &'a HostSession,
    pub mark: Option<SessionMark>,
    /// The window shows this session.
    pub selected: bool,
    pub stopped: bool,
}

impl<'a> QuakeContext<'a> {
    #[must_use]
    pub fn from_shell(shell: &'a WindowShell) -> Self {
        let tabs = shell
            .tabs()
            .sessions()
            .iter()
            .zip(shell.tab_row())
            .map(|(tab, entry)| QuakeTab {
                id: tab.id(),
                session: tab.session(),
                mark: entry.mark,
                selected: entry.selected,
                stopped: entry.stopped,
            })
            .collect();
        Self {
            tabs,
            catalog: shell.catalog(),
            sessions_outside_projects: shell.sessions_outside_projects(),
        }
    }

    pub(super) fn machine(&self, session: &HostSession) -> Machine {
        match session.host() {
            None => Machine::Local,
            Some(host) => Machine::Remote {
                host: host.clone(),
                offline: self.offline(host),
            },
        }
    }

    /// Whether the host's latest listing failed.
    fn offline(&self, host: &RemoteHost) -> bool {
        self.catalog.is_some_and(|catalog| {
            catalog.remote_hosts.iter().any(|state| {
                &state.host == host
                    && matches!(state.listing, RemoteHostListing::Unreachable { .. })
            })
        })
    }

    /// The project that owns `session`, by the catalog.
    pub(super) fn project(&self, session: &HostSession) -> Option<SessionProject> {
        self.catalog?
            .sessions
            .iter()
            .find(|entry| &entry.session == session)
            .map(SessionProject::from_entry)
    }

    /// The quake's profile's projects in profile order, by the catalog.
    pub(super) fn profile_projects(&self) -> Vec<SessionProject> {
        let mut projects: Vec<SessionProject> = Vec::new();
        let members = self
            .catalog
            .into_iter()
            .flat_map(|catalog| &catalog.sessions)
            .filter(|entry| entry.in_profile);
        for entry in members {
            if projects.iter().all(|project| project.id != entry.project) {
                projects.push(SessionProject::from_entry(entry));
            }
        }
        projects
    }

    /// The configured hosts whose latest listing answered, in configuration order.
    pub(super) fn reachable_hosts(&self) -> Vec<&RemoteHost> {
        self.catalog
            .into_iter()
            .flat_map(|catalog| &catalog.remote_hosts)
            .filter(|state| matches!(state.listing, RemoteHostListing::Running(_)))
            .map(|state| &state.host)
            .collect()
    }
}

pub(super) struct SessionProject {
    pub(super) id: ProjectId,
    pub(super) name: String,
    pub(super) icon: ProjectIcon,
    pub(super) color: ProjectColor,
}

impl SessionProject {
    fn from_entry(entry: &TerminalCatalogSession) -> Self {
        Self {
            id: entry.project.clone(),
            name: entry.project_name.to_string(),
            icon: entry.appearance.icon().clone(),
            color: entry.appearance.color(),
        }
    }
}
