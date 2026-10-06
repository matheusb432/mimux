//! Desktop use cases operate on saved tab intent through remote Mimux capabilities.

use std::{collections::HashMap, time::Instant};

use mimux_models::{
    ProfileId, ProfileTerminalTabs, SessionName, ghostty::PreviewOwner,
    terminal_activity::TerminalTitle,
};
use mimux_wire::ghostty::{SavedSettings, State};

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
pub mod select_desktop_profile;

pub use apply_desktop_event::DesktopEvent;

pub struct Desktop {
    profile_id: ProfileId,
    generation: u64,
    state: State,
    saved: SavedSettings,
    preview_deadline: Option<Instant>,
    /// The renderer opens on a picker tab; the first snapshot replaces it with restored tabs.
    restoring_tabs: bool,
    session_titles: HashMap<SessionName, TerminalTitle>,
    /// Retained native tabs keep their keys across subscription generations.
    tab_generations: HashMap<SessionName, u64>,
}

impl Desktop {
    #[must_use]
    pub const fn state(&self) -> &State {
        &self.state
    }

    #[must_use]
    pub const fn subscription(&self) -> DesktopSubscription {
        DesktopSubscription {
            profile_id: self.profile_id,
            generation: self.generation,
        }
    }

    pub fn report_error(&mut self, error: &anyhow::Error) {
        self.state.message = format!("{error:#}");
    }

    fn tab_title(&self, session: &SessionName) -> String {
        self.state
            .tab_title_mode
            .label(session.as_ref(), self.session_titles.get(session))
    }

    fn replace_tabs(&mut self, tabs: &ProfileTerminalTabs) {
        self.tab_generations = tabs
            .session_names()
            .map(|session| {
                let generation = self.tab_generation(session);
                (session.clone(), generation)
            })
            .collect();
        self.state.tabs = tabs.session_names().map(ToString::to_string).collect();
        self.state
            .stopped
            .retain(|session| self.state.tabs.contains(session));
    }

    fn remove_tab(&mut self, session: &SessionName) {
        self.state.tabs.retain(|tab| tab != session.as_ref());
        self.state.stopped.retain(|tab| tab != session.as_ref());
        self.tab_generations.remove(session);
    }

    fn tab_generation(&self, session: &SessionName) -> u64 {
        self.tab_generations
            .get(session)
            .copied()
            .unwrap_or(self.generation)
    }

    fn session_key(&self, session: &SessionName) -> String {
        format!("{}:{session}", self.tab_generation(session))
    }

    fn session_for_key(&self, key: &str) -> Option<SessionName> {
        let (prefix, session) = key.split_once(':')?;
        let session = SessionName::try_new(session.to_owned()).ok()?;
        (prefix.parse::<u64>().ok()? == self.tab_generation(&session)).then_some(session)
    }

    fn require_preview_owner(&self, owner: &PreviewOwner) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.state
                .preview_owner
                .is_none_or(|current| current == *owner.as_ref()),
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
