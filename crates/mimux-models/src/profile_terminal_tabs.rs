//! A profile view of durable project terminal-tab intent.

use std::collections::HashSet;

use thiserror::Error;

use crate::{ProfileId, ProjectId, SessionName};

/// Maximum number of terminal tabs one profile can keep open.
pub const PROFILE_TERMINAL_TABS_MAX: usize = 16;

/// One project terminal tab that the browser intends to keep open.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileTerminalTab {
    project_id: ProjectId,
    session_name: SessionName,
}

impl ProfileTerminalTab {
    #[must_use]
    pub const fn new(project_id: ProjectId, session_name: SessionName) -> Self {
        Self {
            project_id,
            session_name,
        }
    }

    #[must_use]
    pub fn project_id(&self) -> &ProjectId {
        &self.project_id
    }

    #[must_use]
    pub fn session_name(&self) -> &SessionName {
        &self.session_name
    }
}

/// Open tabs for the projects visible in one profile.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileTerminalTabs {
    profile_id: ProfileId,
    tabs: Vec<ProfileTerminalTab>,
}

impl ProfileTerminalTabs {
    pub fn try_new(
        profile_id: ProfileId,
        tabs: Vec<ProfileTerminalTab>,
    ) -> Result<Self, ProfileTerminalTabsError> {
        if tabs.len() > PROFILE_TERMINAL_TABS_MAX {
            return Err(ProfileTerminalTabsError::Capacity);
        }

        let mut session_names = HashSet::with_capacity(tabs.len());
        if let Some(tab) = tabs
            .iter()
            .find(|tab| !session_names.insert(tab.session_name()))
        {
            return Err(ProfileTerminalTabsError::DuplicateSession(
                tab.session_name().clone(),
            ));
        }

        Ok(Self { profile_id, tabs })
    }

    #[must_use]
    pub const fn profile_id(&self) -> ProfileId {
        self.profile_id
    }

    #[must_use]
    pub fn tabs(&self) -> &[ProfileTerminalTab] {
        &self.tabs
    }

    #[must_use]
    pub fn contains_session(&self, session_name: &SessionName) -> bool {
        self.project_id_for_session(session_name).is_some()
    }

    #[must_use]
    pub fn project_id_for_session(&self, session_name: &SessionName) -> Option<&ProjectId> {
        self.tabs
            .iter()
            .find(|tab| tab.session_name() == session_name)
            .map(ProfileTerminalTab::project_id)
    }

    pub fn session_names(&self) -> impl Iterator<Item = &SessionName> {
        self.tabs.iter().map(ProfileTerminalTab::session_name)
    }

    pub fn remove_session(&mut self, session_name: &SessionName) {
        self.tabs.retain(|tab| tab.session_name() != session_name);
    }

    pub fn tabs_for_project(
        &self,
        project_id: &ProjectId,
    ) -> impl Iterator<Item = &ProfileTerminalTab> {
        self.tabs
            .iter()
            .filter(move |tab| tab.project_id() == project_id)
    }
}

#[derive(Debug, Error)]
pub enum ProfileTerminalTabsError {
    #[error("duplicate session in profile terminal tabs: {0}")]
    DuplicateSession(SessionName),
    #[error("profile terminal tabs exceed their capacity")]
    Capacity,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(project_id: &str, session_name: &str) -> ProfileTerminalTab {
        ProfileTerminalTab::new(
            ProjectId::try_new(project_id.to_owned()).unwrap(),
            SessionName::try_new(session_name.to_owned()).unwrap(),
        )
    }

    #[test]
    fn tabs_preserve_order_and_find_session_ownership() {
        let tabs = ProfileTerminalTabs::try_new(
            ProfileId::try_new(7).unwrap(),
            vec![
                tab("AAA", "alpha"),
                tab("AAA", "alpha-1"),
                tab("BET", "beta"),
            ],
        )
        .unwrap();

        assert_eq!(tabs.profile_id(), ProfileId::try_new(7).unwrap());
        assert_eq!(
            tabs.project_id_for_session(&SessionName::try_new("alpha-1".to_owned()).unwrap()),
            Some(&ProjectId::try_new("AAA".to_owned()).unwrap())
        );
        assert_eq!(
            tabs.session_names()
                .map(SessionName::as_ref)
                .collect::<Vec<_>>(),
            vec!["alpha", "alpha-1", "beta"]
        );
    }

    #[test]
    fn tabs_reject_duplicate_sessions_and_over_capacity() {
        assert!(matches!(
            ProfileTerminalTabs::try_new(
                ProfileId::try_new(1).unwrap(),
                vec![tab("AAA", "alpha"), tab("BET", "alpha")],
            ),
            Err(ProfileTerminalTabsError::DuplicateSession(_))
        ));

        let tabs = (0..=PROFILE_TERMINAL_TABS_MAX)
            .map(|index| tab("AAA", &format!("session-{index}")))
            .collect();
        assert!(matches!(
            ProfileTerminalTabs::try_new(ProfileId::try_new(1).unwrap(), tabs),
            Err(ProfileTerminalTabsError::Capacity)
        ));
    }
}
