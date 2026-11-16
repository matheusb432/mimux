//! A profile view of durable project terminal-tab intent.

use std::collections::HashSet;

use thiserror::Error;

use crate::{HostSession, ProfileId, ProjectId};

/// Maximum number of terminal tabs one profile can keep open.
pub const PROFILE_TERMINAL_TABS_MAX: usize = 32;

/// One project terminal tab that clients intend to keep open, on this machine or on the host
/// that runs its session.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileTerminalTab {
    project_id: ProjectId,
    session: HostSession,
}

impl ProfileTerminalTab {
    #[must_use]
    pub const fn new(project_id: ProjectId, session: HostSession) -> Self {
        Self {
            project_id,
            session,
        }
    }

    #[must_use]
    pub fn project_id(&self) -> &ProjectId {
        &self.project_id
    }

    #[must_use]
    pub fn session(&self) -> &HostSession {
        &self.session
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

        let mut sessions = HashSet::with_capacity(tabs.len());
        if let Some(tab) = tabs.iter().find(|tab| !sessions.insert(tab.session())) {
            return Err(ProfileTerminalTabsError::DuplicateSession(
                tab.session().clone(),
            ));
        }

        Ok(Self { profile_id, tabs })
    }

    /// The tabs as `gateway` names them, with its own sessions named by its name.
    #[must_use]
    pub fn named_from(mut self, gateway: &crate::GatewayMachine) -> Self {
        let mut sessions = HashSet::with_capacity(self.tabs.len());
        self.tabs = self
            .tabs
            .into_iter()
            .map(|tab| ProfileTerminalTab {
                session: gateway.absolute_session(tab.session),
                project_id: tab.project_id,
            })
            .filter(|tab| sessions.insert(tab.session.clone()))
            .collect();
        self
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
    pub fn contains_session(&self, session: &HostSession) -> bool {
        self.project_id_for_session(session).is_some()
    }

    #[must_use]
    pub fn project_id_for_session(&self, session: &HostSession) -> Option<&ProjectId> {
        self.tabs
            .iter()
            .find(|tab| tab.session() == session)
            .map(ProfileTerminalTab::project_id)
    }

    pub fn sessions(&self) -> impl Iterator<Item = &HostSession> {
        self.tabs.iter().map(ProfileTerminalTab::session)
    }

    pub fn remove_session(&mut self, session: &HostSession) {
        self.tabs.retain(|tab| tab.session() != session);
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

/// `sessions` with the members `reordered` names in the places they hold among `sessions`, in
/// `reordered`'s order, while every other session keeps its place, as a client that shows only some
/// of a project's tabs reorders them; none unless `reordered` names distinct members of `sessions`.
#[must_use]
pub fn reorder_sessions_in_place(
    sessions: &[HostSession],
    reordered: &[HostSession],
) -> Option<Vec<HostSession>> {
    let distinct_members = reordered.iter().enumerate().all(|(index, session)| {
        sessions.contains(session) && !reordered[..index].contains(session)
    });
    if !distinct_members {
        return None;
    }
    let mut next = reordered.iter();
    sessions
        .iter()
        .map(|session| {
            if reordered.contains(session) {
                next.next().cloned()
            } else {
                Some(session.clone())
            }
        })
        .collect()
}

#[derive(Debug, Error)]
pub enum ProfileTerminalTabsError {
    #[error("duplicate session in profile terminal tabs: {0}")]
    DuplicateSession(HostSession),
    #[error("profile terminal tabs exceed their capacity")]
    Capacity,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RemoteHost, SessionName};

    fn session(name: &str) -> SessionName {
        SessionName::try_new(name.to_owned()).unwrap()
    }

    fn tab(project_id: &str, session_name: &str) -> ProfileTerminalTab {
        ProfileTerminalTab::new(
            ProjectId::try_new(project_id.to_owned()).unwrap(),
            HostSession::local(session(session_name)),
        )
    }

    fn remote_tab(project_id: &str, host: &str, session_name: &str) -> ProfileTerminalTab {
        ProfileTerminalTab::new(
            ProjectId::try_new(project_id.to_owned()).unwrap(),
            HostSession::remote(
                RemoteHost::try_new(host.to_owned()).unwrap(),
                session(session_name),
            ),
        )
    }

    #[test]
    fn tabs_preserve_order_and_find_session_ownership() {
        let tabs = ProfileTerminalTabs::try_new(
            ProfileId::try_new(7).unwrap(),
            vec![
                tab("AAA", "alpha"),
                tab("AAA", "alpha-1"),
                remote_tab("AAA", "rig", "alpha-1"),
                tab("BET", "beta"),
            ],
        )
        .unwrap();

        assert_eq!(tabs.profile_id(), ProfileId::try_new(7).unwrap());
        assert_eq!(
            tabs.project_id_for_session(&HostSession::local(session("alpha-1"))),
            Some(&ProjectId::try_new("AAA".to_owned()).unwrap())
        );
        assert_eq!(
            tabs.sessions().map(ToString::to_string).collect::<Vec<_>>(),
            vec!["alpha", "alpha-1", "rig: alpha-1", "beta"]
        );
    }

    #[test]
    fn reordering_some_sessions_keeps_the_others_in_their_places() {
        let local = |name: &str| HostSession::local(session(name));
        let hidden = HostSession::remote(
            RemoteHost::try_new("rig".to_owned()).unwrap(),
            session("a-1"),
        );
        let sessions = [local("a"), hidden.clone(), local("a-2"), local("a-3")];
        assert_eq!(
            reorder_sessions_in_place(&sessions, &[local("a-3"), local("a"), local("a-2")]),
            Some(vec![local("a-3"), hidden.clone(), local("a"), local("a-2")])
        );
        assert_eq!(
            reorder_sessions_in_place(&sessions, &[local("a-2"), local("a")]),
            Some(vec![local("a-2"), hidden, local("a"), local("a-3")])
        );
        assert_eq!(
            reorder_sessions_in_place(&sessions, &[]),
            Some(sessions.to_vec())
        );
        assert_eq!(reorder_sessions_in_place(&sessions, &[local("b")]), None);
        assert_eq!(
            reorder_sessions_in_place(&sessions, &[local("a"), local("a")]),
            None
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
