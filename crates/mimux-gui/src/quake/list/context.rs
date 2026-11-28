//! What the quake list reads from the window shell: the quake's tabs, the catalog, and the
//! running sessions outside every project, with the machine and project each session belongs to.

use mimux_application::ghostty::ports::NativeTabProject;
use mimux_models::{
    HostSession, ProjectColor, ProjectIcon, ProjectId, RemoteHost, RemoteHostListing,
    agents::SessionMark,
    terminal::AttachedTerminal,
    terminal_catalog::{TerminalCatalog, TerminalCatalogSession},
};

use super::Machine;
use crate::window_shell::{WindowShell, row::TabRowKey, tabs::NativeTabId};

/// What the list reads from the window shell.
pub struct QuakeContext<'a> {
    /// The quake's session tabs in order.
    pub tabs: Vec<QuakeTab>,
    /// The window holds local shell tabs, which the list leaves out.
    pub holds_local_shells: bool,
    pub catalog: Option<&'a TerminalCatalog>,
    /// Running sessions outside every project on every machine, including those the quake shows.
    pub sessions_outside_projects: &'a [HostSession],
    /// The away hosts whose tabs the tab row tucks away, which `tabs` leaves out.
    pub shelves: Vec<AwayHostTabs>,
}

/// An away host and how many of the quake's tabs wait for it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AwayHostTabs {
    pub host: RemoteHost,
    pub tab_count: usize,
}

pub struct QuakeTab {
    pub id: NativeTabId,
    pub session: HostSession,
    pub mark: Option<SessionMark>,
    /// The window shows this session.
    pub selected: bool,
    pub stopped: bool,
    /// Which of its session's terminals the tab shows.
    pub attached: AttachedTerminal,
    /// The project the quake opened the tab in, which the window's catalog can list only later.
    pub project: Option<NativeTabProject>,
}

impl<'a> QuakeContext<'a> {
    #[must_use]
    pub fn from_shell(shell: &'a WindowShell) -> Self {
        let tabs = shell
            .tab_row()
            .into_iter()
            .filter_map(|entry| match entry.key {
                TabRowKey::Session(session) => Some(QuakeTab {
                    id: entry.id,
                    session,
                    mark: entry.mark,
                    selected: entry.selected,
                    stopped: entry.stopped,
                    attached: shell
                        .shown_companion(entry.id)
                        .map_or(AttachedTerminal::Session, AttachedTerminal::Companion),
                    project: entry.project,
                }),
                TabRowKey::LocalShell(_) | TabRowKey::Settings => None,
            })
            .collect();
        Self {
            tabs,
            holds_local_shells: !shell.tabs().local_shells().is_empty(),
            catalog: shell.catalog(),
            sessions_outside_projects: shell.sessions_outside_projects(),
            shelves: shell
                .host_shelves()
                .into_iter()
                .map(|shelf| AwayHostTabs {
                    host: shelf.host().clone(),
                    tab_count: shelf.tabs.len(),
                })
                .collect(),
        }
    }

    /// Whether the list stays open, as while the window holds no tab: no session tab and no local
    /// shell tab.
    pub(super) fn pins_list(&self) -> bool {
        self.tabs.is_empty() && !self.holds_local_shells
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

    /// The project that owns `session`, by the catalog, else by the quake's tab of it, as for a
    /// project shell the quake just started.
    pub(super) fn project(&self, session: &HostSession) -> Option<SessionProject> {
        let listed = self.catalog.and_then(|catalog| {
            catalog
                .sessions
                .iter()
                .find(|entry| &entry.session == session)
        });
        match listed {
            Some(entry) => Some(SessionProject::from_entry(entry)),
            None => self
                .tabs
                .iter()
                .find(|tab| &tab.session == session)?
                .project
                .as_ref()
                .map(SessionProject::from_tab),
        }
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

    fn from_tab(project: &NativeTabProject) -> Self {
        Self {
            id: project.id.clone(),
            name: project.name.to_string(),
            icon: project.appearance.icon().clone(),
            color: project.appearance.color(),
        }
    }
}
