//! The quake window's own sessions: a bounded list grouped by machine, this machine's first, then
//! each configured host's in configuration order, each group in the order its sessions joined.

use mimux_models::{HostSession, RemoteHost};

/// Sessions one quake window holds at once.
pub const QUAKE_SESSIONS_MAX: usize = 16;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct QuakeSessions(Vec<HostSession>);

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[error("the quake holds at most {QUAKE_SESSIONS_MAX} sessions; close one first")]
pub struct QuakeSessionsFull;

impl QuakeSessions {
    /// Keeps the first [`QUAKE_SESSIONS_MAX`] distinct sessions of `saved`, grouped by machine
    /// along `hosts`.
    #[must_use]
    pub fn from_saved(saved: impl IntoIterator<Item = HostSession>, hosts: &[RemoteHost]) -> Self {
        let mut sessions = Vec::new();
        for session in saved {
            if sessions.len() == QUAKE_SESSIONS_MAX {
                break;
            }
            if !sessions.contains(&session) {
                sessions.push(session);
            }
        }
        sessions.sort_by_key(|session| machine_rank(session, hosts));
        Self(sessions)
    }

    #[must_use]
    pub fn as_slice(&self) -> &[HostSession] {
        &self.0
    }

    #[must_use]
    pub fn contains(&self, session: &HostSession) -> bool {
        self.0.contains(session)
    }

    /// Adds `session` after the last one on its machine; false when the quake already holds it.
    pub fn add(
        &mut self,
        session: HostSession,
        hosts: &[RemoteHost],
    ) -> Result<bool, QuakeSessionsFull> {
        if self.contains(&session) {
            return Ok(false);
        }
        if self.0.len() == QUAKE_SESSIONS_MAX {
            return Err(QuakeSessionsFull);
        }
        let rank = machine_rank(&session, hosts);
        let position = self
            .0
            .iter()
            .position(|held| machine_rank(held, hosts) > rank)
            .unwrap_or(self.0.len());
        self.0.insert(position, session);
        Ok(true)
    }

    /// False when the quake did not hold `session`.
    pub fn remove(&mut self, session: &HostSession) -> bool {
        let count = self.0.len();
        self.0.retain(|held| held != session);
        self.0.len() != count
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
    use mimux_models::SessionName;

    use super::*;

    fn host(name: &str) -> RemoteHost {
        RemoteHost::try_new(name.to_owned()).unwrap()
    }

    fn local(name: &str) -> HostSession {
        HostSession::local(SessionName::try_new(name.to_owned()).unwrap())
    }

    fn remote(host_name: &str, name: &str) -> HostSession {
        HostSession::remote(
            host(host_name),
            SessionName::try_new(name.to_owned()).unwrap(),
        )
    }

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

        assert_eq!(sessions.add(local("quake-1"), &hosts), Ok(true));
        assert_eq!(sessions.add(remote("tower", "quake-1"), &hosts), Ok(true));
        assert_eq!(sessions.add(local("quake"), &hosts), Ok(false));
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
    fn the_quake_holds_a_bounded_number_of_sessions() {
        let names = (0..=QUAKE_SESSIONS_MAX).map(|index| local(&format!("quake-{}", index + 1)));
        let mut sessions = QuakeSessions::from_saved(names, &[]);
        assert_eq!(sessions.as_slice().len(), QUAKE_SESSIONS_MAX);
        assert_eq!(sessions.add(local("quake"), &[]), Err(QuakeSessionsFull));
        assert_eq!(
            sessions.add(local("quake-1"), &[]),
            Ok(false),
            "a held session is no addition"
        );
    }
}
