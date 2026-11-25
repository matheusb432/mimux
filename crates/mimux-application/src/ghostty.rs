//! Desktop use cases operate on saved tab intent through remote Mimux capabilities.

use std::collections::HashMap;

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
pub mod focus_desktop;
pub mod initialize_desktop;
pub mod kill_desktop_session;
pub mod move_desktop_tabs;
pub mod open_available_desktop_session;
pub mod open_desktop_session;
pub mod ports;
pub mod preview_desktop_appearance;
pub mod quake_sessions;
pub mod read_available_catalog;
pub mod reconcile_desktop_tabs;
pub mod refresh_desktop_catalog;
pub mod require_desktop_shader;
pub mod require_persistent_sessions;
pub mod resolve_quake_startup_projects;
pub mod restore_desktop_appearance;
pub mod retitle_desktop_tabs;
pub mod revert_desktop_appearance;
pub mod save_desktop_appearance;
pub mod select_desktop_profile;
pub mod start_catalog_session;

pub use apply_desktop_event::DesktopEvent;
use ports::NativeTabProject;

const SYNCED_MESSAGE: &str = "Synced";

/// The title a native session tab shows: the label `mode` composes from the session's name and
/// its program's `title`. A tab on another host leads with its host, and while that host is
/// offline names only its session.
#[must_use]
pub fn session_tab_title(
    mode: TerminalTabTitleMode,
    session: &HostSession,
    title: Option<&TerminalTitle>,
    remote_hosts: &[RemoteHostSessions],
) -> String {
    let label = mode.label(session.name().as_ref(), title);
    match session.host() {
        None => label,
        Some(host)
            if remote_hosts.iter().any(|state| {
                &state.host == host
                    && matches!(state.listing, RemoteHostListing::Unreachable { .. })
            }) =>
        {
            format!("{session} (offline)")
        }
        Some(host) => format!("{host}: {label}"),
    }
}

pub struct Desktop {
    profile_id: ProfileId,
    generation: u64,
    catalog: TerminalCatalog,
    tabs: DesktopTabs,
    /// The profile's saved tabs as the stream last delivered them, tabs this desktop hides among
    /// them, which a tab move must name as observed.
    saved_tabs: Option<ProfileTerminalTabs>,
    connected: bool,
    message: String,
    appearance: Appearance,
    inherited: InheritedAppearance,
    previewing: bool,
    preview_owner: Option<PreviewOwner>,
    tab_title_mode: TerminalTabTitleMode,
    saved: SavedSettings,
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

    /// Whether the saved tab stream delivered since the server was last lost.
    #[must_use]
    pub const fn connected(&self) -> bool {
        self.connected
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

    /// Withdraws the failure `message` once what failed worked; a later message stays.
    pub fn withdraw_error(&mut self, message: &str) {
        if self.connected && self.message == message {
            SYNCED_MESSAGE.clone_into(&mut self.message);
        }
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
            }
            Some(_) | None => {
                self.appearance = self.saved.appearance.clone();
                self.previewing = false;
                self.preview_owner = None;
            }
        }
    }

    fn tab_title(&self, session: &HostSession) -> String {
        session_tab_title(
            self.tab_title_mode,
            session,
            self.session_titles.get(session),
            &self.catalog.remote_hosts,
        )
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
        self.saved_tabs = Some(tabs.clone());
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

    /// Opens `session`'s tab where it stands, or a new one right after `insert_after`'s tab, or
    /// last without one.
    fn open_tab(&mut self, session: HostSession, insert_after: Option<&HostSession>) {
        if let Some(tab) = self
            .tabs
            .entries
            .iter_mut()
            .find(|tab| tab.session == session)
        {
            tab.stopped = false;
            return;
        }
        let index = insert_after
            .and_then(|anchor| {
                self.tabs
                    .entries
                    .iter()
                    .position(|tab| &tab.session == anchor)
            })
            .map_or(self.tabs.entries.len(), |anchor_index| anchor_index + 1);
        self.tabs.entries.insert(
            index,
            DesktopTab {
                session,
                generation: self.generation,
                stopped: false,
            },
        );
    }

    /// The profile's saved tabs as the stream last delivered them, none before the first or after
    /// a profile change.
    fn current_saved_tabs(&self) -> Option<&ProfileTerminalTabs> {
        self.saved_tabs
            .as_ref()
            .filter(|tabs| tabs.profile_id() == self.profile_id)
    }

    /// Orders the tabs as `order` lists them; tabs it leaves out follow in their order.
    fn arrange_tabs(&mut self, order: &[HostSession]) {
        let rank = |tab: &DesktopTab| {
            order
                .iter()
                .position(|session| *session == tab.session)
                .unwrap_or(order.len())
        };
        self.tabs.entries.sort_by_key(rank);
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
