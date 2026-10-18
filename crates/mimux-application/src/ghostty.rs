//! Desktop use cases operate on saved tab intent through remote Mimux capabilities.

use std::{collections::HashMap, time::Instant};

use mimux_models::{
    HostSession, PROFILE_TERMINAL_TABS_MAX, ProfileId, ProfileTerminalTabs, ProjectId, RemoteHost,
    SessionName, TerminalTabTitleMode,
    ghostty::{Appearance, InheritedAppearance, PreviewOwner, RemoteTab},
    terminal_activity::{
        TerminalActivitySessionName, TerminalActivitySubscriptions, TerminalTitle,
    },
};
use mimux_wire::ghostty::{OfflineHost, RemoteSessionEntry, SavedSettings, State};

pub mod apply_desktop_event;
pub mod change_desktop_profile;
pub mod clear_desktop_appearance;
pub mod close_desktop_session;
pub mod create_desktop_session;
pub mod execute_desktop_action;
pub mod expire_desktop_preview;
pub mod focus_desktop;
pub mod focus_existing_desktop;
pub mod get_desktop_catalog;
pub mod initialize_desktop;
pub mod kill_desktop_session;
pub mod open_desktop_session;
pub mod ports;
pub mod preview_desktop_appearance;
pub mod reconcile_desktop_tabs;
pub mod require_desktop_shader;
pub mod require_tmux;
pub mod restore_desktop_appearance;
pub mod retitle_desktop_tabs;
pub mod save_desktop_appearance;
pub mod save_desktop_draft;
pub mod save_desktop_shaders;
pub mod select_desktop_profile;

pub use apply_desktop_event::DesktopEvent;

pub struct Desktop {
    profile_id: ProfileId,
    generation: u64,
    catalog: get_desktop_catalog::DesktopCatalog,
    tabs: DesktopTabs,
    connected: bool,
    message: String,
    appearance: Appearance,
    inherited: InheritedAppearance,
    previewing: bool,
    preview_owner: Option<PreviewOwner>,
    tab_title_mode: TerminalTabTitleMode,
    saved: SavedSettings,
    preview_deadline: Option<Instant>,
    /// The renderer opens on a picker tab; the first snapshot replaces it with restored tabs.
    restoring_tabs: bool,
    session_titles: HashMap<SessionName, TerminalTitle>,
    /// Configured SSH hosts in configuration order.
    hosts: Vec<RemoteHostState>,
}

struct DesktopTabs {
    profile_id: ProfileId,
    entries: Vec<DesktopTab>,
}

#[derive(Clone)]
struct DesktopTab {
    project: ProjectId,
    session: HostSession,
    /// Retained native tabs keep their keys across subscription generations.
    generation: u64,
    stopped: bool,
}

/// What the desktop knows about a configured host's tmux sessions.
struct RemoteHostState {
    host: RemoteHost,
    /// The sessions of the latest successful listing.
    sessions: Vec<SessionName>,
    status: RemoteHostStatus,
}

enum RemoteHostStatus {
    Pending,
    Online,
    Offline { reason: String },
}

impl RemoteHostState {
    const fn is_offline(&self) -> bool {
        matches!(self.status, RemoteHostStatus::Offline { .. })
    }

    /// Only a current listing proves that a session is not running.
    fn lists_as_ended(&self, session: &SessionName) -> bool {
        matches!(self.status, RemoteHostStatus::Online) && !self.sessions.contains(session)
    }
}

impl Desktop {
    /// Projects validated desktop state into the controller's wire response.
    #[must_use]
    pub fn state(&self) -> State {
        let remote_entry = |tab: &DesktopTab| {
            tab.session.host().map(|host| RemoteSessionEntry {
                host: host.to_string(),
                session: tab.session.name().to_string(),
            })
        };
        State {
            schema_version: 1,
            profile: *self.profile_id.as_ref(),
            catalog: self
                .catalog
                .to_wire(self.profile_id, &self.hosts, &self.remote_tabs()),
            tabs: self
                .current_tabs()
                .filter(|tab| tab.session.host().is_none())
                .map(|tab| tab.session.name().to_string())
                .collect(),
            stopped: self
                .current_tabs()
                .filter(|tab| tab.stopped && tab.session.host().is_none())
                .map(|tab| tab.session.name().to_string())
                .collect(),
            connected: self.connected,
            message: self.message.clone(),
            appearance: self.appearance.clone(),
            inherited: self.inherited.clone(),
            previewing: self.previewing,
            preview_owner: self.preview_owner.as_ref().map(|owner| *owner.as_ref()),
            tab_title_mode: self.tab_title_mode,
            remote_tabs: self.current_tabs().filter_map(remote_entry).collect(),
            remote_stopped: self
                .current_tabs()
                .filter(|tab| tab.stopped)
                .filter_map(remote_entry)
                .collect(),
            offline_hosts: self
                .hosts
                .iter()
                .filter_map(|state| match &state.status {
                    RemoteHostStatus::Offline { reason } => Some(OfflineHost {
                        host: state.host.to_string(),
                        reason: reason.clone(),
                    }),
                    RemoteHostStatus::Pending | RemoteHostStatus::Online => None,
                })
                .collect(),
        }
    }

    #[must_use]
    pub const fn subscription(&self) -> DesktopSubscription {
        DesktopSubscription {
            profile_id: self.profile_id,
            generation: self.generation,
        }
    }

    /// Names this machine's tabs, so the server observes their output and publishes their title
    /// updates as they happen. The desktop shows no attention, so it views none of them.
    #[must_use]
    pub fn activity_subscriptions(&self) -> TerminalActivitySubscriptions {
        let mut names = Vec::new();
        for tab in self
            .current_tabs()
            .filter(|tab| tab.session.host().is_none())
        {
            let Ok(name) = TerminalActivitySessionName::try_from(tab.session.name().clone()) else {
                continue;
            };
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names.truncate(PROFILE_TERMINAL_TABS_MAX);
        TerminalActivitySubscriptions::try_new(names, None).unwrap_or_default()
    }

    pub fn report_error(&mut self, error: &anyhow::Error) {
        self.message = format!("{error:#}");
    }

    /// Remote tabs carry their host, which tab title modes cannot replace.
    fn tab_title(&self, session: &HostSession) -> String {
        match session.host() {
            None => self.tab_title_mode.label(
                session.name().as_ref(),
                self.session_titles.get(session.name()),
            ),
            Some(host) if self.host(host).is_some_and(RemoteHostState::is_offline) => {
                format!("{session} (offline)")
            }
            Some(_) => session.to_string(),
        }
    }

    fn host(&self, host: &RemoteHost) -> Option<&RemoteHostState> {
        self.hosts.iter().find(|state| &state.host == host)
    }

    fn current_tabs(&self) -> impl Iterator<Item = &DesktopTab> {
        self.tabs
            .entries
            .iter()
            .filter(|_| self.tabs.profile_id == self.profile_id)
    }

    fn has_tab(&self, session: &HostSession) -> bool {
        self.tabs.entries.iter().any(|tab| &tab.session == session)
    }

    /// Takes the profile's saved tabs in the server's order, keeping the native identity of every
    /// tab that remains. Remote tabs of hosts this desktop does not list stay closed.
    fn replace_tabs(&mut self, tabs: &ProfileTerminalTabs) {
        let entries = tabs
            .tabs()
            .iter()
            .filter(|tab| {
                tab.session()
                    .host()
                    .is_none_or(|host| self.host(host).is_some())
            })
            .map(|tab| self.retained_tab(tab.project_id().clone(), tab.session().clone()))
            .collect();
        self.tabs = DesktopTabs {
            profile_id: tabs.profile_id(),
            entries,
        };
    }

    fn remote_tabs(&self) -> Vec<RemoteTab> {
        self.current_tabs()
            .filter_map(|tab| {
                Some(RemoteTab {
                    host: tab.session.host()?.clone(),
                    project: tab.project.clone(),
                    session: tab.session.name().clone(),
                })
            })
            .collect()
    }

    fn retained_tab(&self, project: ProjectId, session: HostSession) -> DesktopTab {
        let retained = self.tabs.entries.iter().find(|tab| tab.session == session);
        DesktopTab {
            generation: retained.map_or(self.generation, |tab| tab.generation),
            stopped: retained.is_some_and(|tab| tab.stopped),
            project,
            session,
        }
    }

    fn open_tab(&mut self, project: ProjectId, session: HostSession) {
        if let Some(tab) = self
            .tabs
            .entries
            .iter_mut()
            .find(|tab| tab.session == session)
        {
            tab.stopped = false;
        } else {
            self.tabs.entries.push(DesktopTab {
                project,
                session,
                generation: self.generation,
                stopped: false,
            });
        }
    }

    fn remove_tab(&mut self, session: &HostSession) {
        self.tabs.entries.retain(|tab| &tab.session != session);
    }

    fn tab_generation(&self, session: &HostSession) -> u64 {
        self.tabs
            .entries
            .iter()
            .find(|tab| &tab.session == session)
            .map_or(self.generation, |tab| tab.generation)
    }

    /// `<generation>:<session key>`, so a native tab names its session and subscription.
    fn session_key(&self, session: &HostSession) -> String {
        format!("{}:{}", self.tab_generation(session), session.key())
    }

    fn session_for_key(&self, key: &str) -> Option<HostSession> {
        let (prefix, identity) = key.split_once(':')?;
        let session = HostSession::from_key(identity)?;
        self.tabs
            .entries
            .iter()
            .find(|tab| tab.session == session && Some(tab.generation) == prefix.parse().ok())
            .map(|tab| tab.session.clone())
    }

    fn require_preview_owner(&self, owner: &PreviewOwner) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.preview_owner
                .as_ref()
                .is_none_or(|current| current == owner),
            "another settings picker is previewing; finish there or wait for its preview to expire"
        );
        Ok(())
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct DesktopSubscription {
    pub profile_id: ProfileId,
    pub generation: u64,
}

fn is_picker_key(key: &str) -> bool {
    key.is_empty() || key == "settings"
}

#[cfg(test)]
mod test_support;
