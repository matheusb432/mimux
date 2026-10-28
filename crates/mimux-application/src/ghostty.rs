//! Desktop use cases operate on saved tab intent through remote Mimux capabilities.

use std::{collections::HashMap, time::Instant};

use mimux_models::{
    HostSession, ProfileId, ProfileTerminalTabs, RemoteHost, RemoteHostListing, RemoteHostSessions,
    TerminalTabTitleMode,
    ghostty::{Appearance, InheritedAppearance, PreviewOwner},
    terminal_activity::{TerminalActivitySubscriptions, TerminalTitle},
    terminal_catalog::TerminalCatalog,
};
use mimux_wire::ghostty::{OfflineHost, RemoteSessionEntry, SavedSettings, State};

pub mod apply_desktop_event;
pub mod change_desktop_profile;
pub mod close_desktop_session;
pub mod execute_desktop_action;
pub mod expire_desktop_preview;
pub mod focus_desktop;
pub mod initialize_desktop;
pub mod kill_desktop_session;
pub mod open_available_desktop_session;
pub mod open_desktop_session;
pub mod ports;
pub mod preview_desktop_appearance;
pub mod reconcile_desktop_tabs;
pub mod require_desktop_shader;
pub mod require_tmux;
pub mod restore_desktop_appearance;
pub mod retitle_desktop_tabs;
pub mod revert_desktop_appearance;
pub mod save_desktop_appearance;
pub mod select_desktop_profile;

pub use apply_desktop_event::DesktopEvent;
use ports::NativeTabProject;

pub struct Desktop {
    profile_id: ProfileId,
    generation: u64,
    catalog: TerminalCatalog,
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
    session_titles: HashMap<HostSession, TerminalTitle>,
}

struct DesktopTabs {
    profile_id: ProfileId,
    entries: Vec<DesktopTab>,
}

#[derive(Clone)]
struct DesktopTab {
    session: HostSession,
    /// Retained native tabs keep their keys across subscription generations.
    generation: u64,
    stopped: bool,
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
            catalog: (&self.catalog).into(),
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
                .catalog
                .remote_hosts
                .iter()
                .filter_map(|state| match &state.listing {
                    RemoteHostListing::Unreachable { reason, .. } => Some(OfflineHost {
                        host: state.host.to_string(),
                        reason: reason.clone(),
                    }),
                    RemoteHostListing::Pending | RemoteHostListing::Running(_) => None,
                })
                .collect(),
        }
    }

    /// The selected profile's terminal choices, as the desktop last read them.
    #[must_use]
    pub const fn catalog(&self) -> &TerminalCatalog {
        &self.catalog
    }

    #[must_use]
    pub const fn subscription(&self) -> DesktopSubscription {
        DesktopSubscription {
            profile_id: self.profile_id,
            generation: self.generation,
        }
    }

    /// Names the tabs on this machine and other hosts, so the server observes their output and
    /// publishes their title and attention updates as they happen. `viewed` names the tab the
    /// window shows, which clears its attention on every client; a viewed session outside the
    /// tabs views none.
    #[must_use]
    pub fn activity_subscriptions(
        &self,
        viewed: Option<&HostSession>,
    ) -> TerminalActivitySubscriptions {
        TerminalActivitySubscriptions::from_sessions(
            self.current_tabs().map(|tab| &tab.session),
            viewed,
        )
    }

    pub fn report_error(&mut self, error: &anyhow::Error) {
        self.message = format!("{error:#}");
    }

    /// Takes the values the renderer's own configuration resolves to after that configuration
    /// changed.
    pub fn set_inherited(&mut self, inherited: InheritedAppearance) {
        self.inherited = inherited;
    }

    /// The persisted appearance beneath any live preview.
    #[must_use]
    pub const fn saved_appearance(&self) -> &Appearance {
        &self.saved.appearance
    }

    /// Follows the shared server setting without retitling another controller's tabs.
    pub fn synchronize_tab_title_mode(&mut self, mode: TerminalTabTitleMode) {
        self.tab_title_mode = mode;
    }

    /// Restores the appearance snapshot a native controller read while holding its port's
    /// settings lock. Profile and terminal state remain owned by this desktop.
    pub fn synchronize_appearance(
        &mut self,
        saved: Appearance,
        preview: Option<preview_desktop_appearance::PreviewDesktopAppearance>,
    ) {
        self.saved.appearance = saved;
        match preview {
            Some(preview) if preview.appearance != self.saved.appearance => {
                self.appearance = preview.appearance;
                self.previewing = true;
                self.preview_owner = Some(preview.owner);
                self.preview_deadline = match preview.lease {
                    preview_desktop_appearance::PreviewLease::Renewable { now } => {
                        Some(now + preview_desktop_appearance::PREVIEW_RENEWAL_WINDOW)
                    }
                    preview_desktop_appearance::PreviewLease::Held => None,
                };
            }
            Some(_) | None => {
                self.appearance = self.saved.appearance.clone();
                self.previewing = false;
                self.preview_owner = None;
                self.preview_deadline = None;
            }
        }
    }

    /// Remote tabs keep their host before the title the mode composes; while their host is
    /// offline they name only their session.
    fn tab_title(&self, session: &HostSession) -> String {
        let label = self
            .tab_title_mode
            .label(session.name().as_ref(), self.session_titles.get(session));
        match session.host() {
            None => label,
            Some(host)
                if self.host(host).is_some_and(|state| {
                    matches!(state.listing, RemoteHostListing::Unreachable { .. })
                }) =>
            {
                format!("{session} (offline)")
            }
            Some(host) => format!("{host}: {label}"),
        }
    }

    fn tab_project(&self, session: &HostSession) -> Option<NativeTabProject> {
        self.catalog
            .sessions
            .iter()
            .find(|entry| &entry.session == session)
            .map(|entry| NativeTabProject {
                id: entry.project.clone(),
                name: entry.project_name.clone(),
                appearance: entry.appearance.clone(),
            })
    }

    fn host(&self, host: &RemoteHost) -> Option<&RemoteHostSessions> {
        self.catalog
            .remote_hosts
            .iter()
            .find(|state| &state.host == host)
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
            .map(|tab| self.retained_tab(tab.session().clone()))
            .collect();
        self.tabs = DesktopTabs {
            profile_id: tabs.profile_id(),
            entries,
        };
    }

    fn retained_tab(&self, session: HostSession) -> DesktopTab {
        let retained = self.tabs.entries.iter().find(|tab| tab.session == session);
        DesktopTab {
            generation: retained.map_or(self.generation, |tab| tab.generation),
            stopped: retained.is_some_and(|tab| tab.stopped),
            session,
        }
    }

    fn open_tab(&mut self, session: HostSession) {
        if let Some(tab) = self
            .tabs
            .entries
            .iter_mut()
            .find(|tab| tab.session == session)
        {
            tab.stopped = false;
        } else {
            self.tabs.entries.push(DesktopTab {
                session,
                generation: self.generation,
                stopped: false,
            });
        }
    }

    fn is_stopped(&self, session: &HostSession) -> bool {
        self.tabs
            .entries
            .iter()
            .any(|tab| &tab.session == session && tab.stopped)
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

    fn require_preview_owner(&self, owner: PreviewOwner) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.preview_owner
                .as_ref()
                .is_none_or(|current| *current == owner),
            "another window or settings picker is previewing; save or revert there first"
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
