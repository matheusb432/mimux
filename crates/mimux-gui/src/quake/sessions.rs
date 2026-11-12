//! The quake window's own sessions: a bounded list grouped by machine, this machine's first, then
//! each configured host's in configuration order. A session joins its group right after another of
//! the group's when asked to, and otherwise at the group's end. The list also marks the sessions
//! whose terminal stopped while their machine still runs them.

use std::collections::HashSet;

use mimux_models::{HostSession, RemoteHost};

/// Sessions one quake window holds at once.
pub const QUAKE_SESSIONS_MAX: usize = 16;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct QuakeSessions {
    held: Vec<HostSession>,
    /// Held sessions whose terminal stopped; each tab shows why and offers Reopen.
    stopped: HashSet<HostSession>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[error("the quake holds at most {QUAKE_SESSIONS_MAX} sessions; close one first")]
pub struct QuakeSessionsFull;

impl QuakeSessions {
    /// Keeps the first [`QUAKE_SESSIONS_MAX`] distinct sessions of `saved`, grouped by machine
    /// along `hosts`.
    #[must_use]
    pub fn from_saved(saved: impl IntoIterator<Item = HostSession>, hosts: &[RemoteHost]) -> Self {
        let mut held = Vec::new();
        for session in saved {
            if held.len() == QUAKE_SESSIONS_MAX {
                break;
            }
            if !held.contains(&session) {
                held.push(session);
            }
        }
        held.sort_by_key(|session| machine_rank(session, hosts));
        Self {
            held,
            stopped: HashSet::new(),
        }
    }

    #[must_use]
    pub fn as_slice(&self) -> &[HostSession] {
        &self.held
    }

    #[must_use]
    pub fn contains(&self, session: &HostSession) -> bool {
        self.held.contains(session)
    }

    /// Fails while the quake could not add a session it does not hold yet, so a caller can check
    /// before starting one on its machine.
    pub fn ensure_room(&self) -> Result<(), QuakeSessionsFull> {
        if self.held.len() < QUAKE_SESSIONS_MAX {
            Ok(())
        } else {
            Err(QuakeSessionsFull)
        }
    }

    /// Fails while [`Self::add`] would refuse `session`.
    pub fn ensure_room_for(&self, session: &HostSession) -> Result<(), QuakeSessionsFull> {
        if self.contains(session) {
            Ok(())
        } else {
            self.ensure_room()
        }
    }

    /// Adds `session` right after `insert_after` when the quake holds that session on the same
    /// machine, and otherwise after the last one on its machine; false when the quake already
    /// holds `session`.
    pub fn add(
        &mut self,
        session: HostSession,
        insert_after: Option<&HostSession>,
        hosts: &[RemoteHost],
    ) -> Result<bool, QuakeSessionsFull> {
        if self.contains(&session) {
            return Ok(false);
        }
        self.ensure_room()?;
        let rank = machine_rank(&session, hosts);
        let beside = insert_after
            .filter(|previous| machine_rank(previous, hosts) == rank)
            .and_then(|previous| self.held.iter().position(|held| held == previous))
            .map(|index| index + 1);
        let position = beside.unwrap_or_else(|| {
            self.held
                .iter()
                .position(|held| machine_rank(held, hosts) > rank)
                .unwrap_or(self.held.len())
        });
        self.held.insert(position, session);
        Ok(true)
    }

    /// False when the quake did not hold `session`.
    pub fn remove(&mut self, session: &HostSession) -> bool {
        self.stopped.remove(session);
        let count = self.held.len();
        self.held.retain(|held| held != session);
        self.held.len() != count
    }

    /// Marks a held session whose terminal stopped; a session the quake does not hold stays
    /// unmarked.
    pub fn mark_stopped(&mut self, session: &HostSession) {
        if self.contains(session) {
            self.stopped.insert(session.clone());
        }
    }

    /// Unmarks `session`, as reopening it does; false when it was not marked stopped.
    pub fn unmark_stopped(&mut self, session: &HostSession) -> bool {
        self.stopped.remove(session)
    }

    /// Removes the stopped sessions that `still_runs` no longer finds: they ended rather than
    /// detached. Returns whether any left.
    pub fn forget_ended(&mut self, still_runs: impl Fn(&HostSession) -> bool) -> bool {
        let ended: Vec<HostSession> = self
            .stopped
            .iter()
            .filter(|session| !still_runs(session))
            .cloned()
            .collect();
        for session in &ended {
            self.remove(session);
        }
        !ended.is_empty()
    }
}

/// This machine first, then configured hosts in order, then hosts no longer configured.
fn machine_rank(session: &HostSession, hosts: &[RemoteHost]) -> usize {
    match session.host() {
        None => 0,
        Some(host) => {
            1 + hosts
                .iter()
                .position(|configured| configured == host)
                .unwrap_or(hosts.len())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_fixtures::{host, local, remote};

    fn keys(sessions: &QuakeSessions) -> Vec<String> {
        sessions.as_slice().iter().map(HostSession::key).collect()
    }

    #[test]
    fn sessions_group_by_machine_with_this_machine_first_then_configured_hosts() {
        let hosts = [host("tower"), host("laptop")];
        let mut sessions = QuakeSessions::from_saved(
            [
                remote("laptop", "quake"),
                local("quake"),
                remote("gone", "quake"),
                remote("tower", "quake"),
                local("quake"),
            ],
            &hosts,
        );
        assert_eq!(
            keys(&sessions),
            ["quake", "tower:quake", "laptop:quake", "gone:quake"]
        );

        assert_eq!(sessions.add(local("quake-1"), None, &hosts), Ok(true));
        assert_eq!(
            sessions.add(remote("tower", "quake-1"), None, &hosts),
            Ok(true)
        );
        assert_eq!(sessions.add(local("quake"), None, &hosts), Ok(false));
        assert_eq!(
            keys(&sessions),
            [
                "quake",
                "quake-1",
                "tower:quake",
                "tower:quake-1",
                "laptop:quake",
                "gone:quake"
            ]
        );
        assert!(sessions.remove(&local("quake")));
        assert!(!sessions.remove(&local("quake")));
        assert_eq!(keys(&sessions)[0], "quake-1");
    }

    #[test]
    fn a_session_joins_right_after_another_on_its_machine_or_else_after_its_machine_s_last() {
        let hosts = [host("tower")];
        let mut sessions = QuakeSessions::from_saved(
            [
                local("quake"),
                local("atlas"),
                remote("tower", "quake"),
                remote("tower", "atlas"),
            ],
            &hosts,
        );
        let quake = local("quake");
        let tower_quake = remote("tower", "quake");
        assert_eq!(
            sessions.add(local("quake-1"), Some(&quake), &hosts),
            Ok(true)
        );
        assert_eq!(
            sessions.add(remote("tower", "quake-1"), Some(&tower_quake), &hosts),
            Ok(true)
        );
        assert_eq!(
            keys(&sessions),
            [
                "quake",
                "quake-1",
                "atlas",
                "tower:quake",
                "tower:quake-1",
                "tower:atlas"
            ]
        );

        assert_eq!(
            sessions.add(local("atlas-1"), Some(&tower_quake), &hosts),
            Ok(true),
            "a session on another machine leaves it to its own machine's end"
        );
        assert_eq!(
            sessions.add(local("atlas-2"), Some(&local("gone")), &hosts),
            Ok(true),
            "so does a session the quake does not hold"
        );
        assert_eq!(
            keys(&sessions)[..5],
            ["quake", "quake-1", "atlas", "atlas-1", "atlas-2"]
        );
    }

    #[test]
    fn the_quake_holds_a_bounded_number_of_sessions() {
        let names = (0..=QUAKE_SESSIONS_MAX).map(|index| local(&format!("quake-{}", index + 1)));
        let mut sessions = QuakeSessions::from_saved(names, &[]);
        assert_eq!(sessions.as_slice().len(), QUAKE_SESSIONS_MAX);
        assert_eq!(
            sessions.add(local("quake"), None, &[]),
            Err(QuakeSessionsFull)
        );
        assert_eq!(
            sessions.add(local("quake-1"), None, &[]),
            Ok(false),
            "a held session is no addition"
        );
        assert_eq!(sessions.ensure_room(), Err(QuakeSessionsFull));
        assert_eq!(
            sessions.ensure_room_for(&local("quake")),
            Err(QuakeSessionsFull)
        );
        assert_eq!(
            sessions.ensure_room_for(&local("quake-1")),
            Ok(()),
            "a held session needs no room"
        );
        sessions.remove(&local("quake-1"));
        assert_eq!(sessions.ensure_room_for(&local("quake")), Ok(()));
    }

    #[test]
    fn only_held_sessions_stop_and_a_stopped_one_leaves_once_it_ended() {
        let mut sessions = QuakeSessions::from_saved([local("quake"), local("atlas")], &[]);
        sessions.mark_stopped(&local("quake"));
        sessions.mark_stopped(&local("atlas"));
        sessions.mark_stopped(&local("gone"));
        assert!(
            !sessions.forget_ended(|session| session.name().as_ref() != "gone"),
            "a session the quake does not hold never stopped in it"
        );
        assert!(sessions.unmark_stopped(&local("atlas")));
        assert!(!sessions.unmark_stopped(&local("atlas")));

        assert!(!sessions.forget_ended(|_| true), "both still run");
        assert!(sessions.forget_ended(|_| false));
        assert_eq!(
            keys(&sessions),
            ["atlas"],
            "only the stopped session ended; the attached one stays"
        );

        sessions.mark_stopped(&local("atlas"));
        assert!(sessions.remove(&local("atlas")));
        sessions.add(local("atlas"), None, &[]).unwrap();
        assert!(
            !sessions.forget_ended(|_| false),
            "removing a session forgets that it stopped"
        );
    }
}
