//! Tracks unviewed terminal attention without depending on a client runtime.

use std::collections::HashMap;

use crate::{
    HostSession,
    terminal_activity::{
        TerminalActivitySession, TerminalAttentionVersion, TerminalSessionActivities,
    },
};

#[derive(Clone, Copy)]
struct SessionActivity {
    version: Option<TerminalAttentionVersion>,
    pending: bool,
}

/// Per-client attention history; first observations and generation changes establish baselines.
#[derive(Default)]
pub struct TerminalActivityNotices {
    sessions: HashMap<TerminalActivitySession, SessionActivity>,
}

impl TerminalActivityNotices {
    pub fn observe(
        &mut self,
        activities: &TerminalSessionActivities,
        viewed: Option<&HostSession>,
    ) {
        self.sessions = activities
            .iter()
            .map(|(session, activity)| {
                let version = activity.attention;
                let previous = self.sessions.get(session);
                let previous_version = previous.and_then(|previous| previous.version);
                let changed = version
                    .zip(previous_version)
                    .is_some_and(|(next, previous)| next.follows(previous));
                let pending = viewed != Some(session.as_host_session())
                    && (changed || previous.is_some_and(|previous| previous.pending));
                (
                    session.clone(),
                    SessionActivity {
                        version: version.or(previous_version),
                        pending,
                    },
                )
            })
            .collect();
    }

    pub fn retain_sessions(&mut self, sessions: &[TerminalActivitySession]) {
        self.sessions
            .retain(|session, _| sessions.contains(session));
    }

    pub fn mark_viewed(&mut self, session: &HostSession) -> bool {
        self.sessions
            .get_mut(session)
            .is_some_and(|session| std::mem::take(&mut session.pending))
    }

    #[must_use]
    pub fn has_pending(&self, sessions: &[HostSession]) -> bool {
        sessions.iter().any(|session| {
            self.sessions
                .get(session)
                .is_some_and(|session| session.pending)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RemoteHost, SessionName, terminal_activity::TerminalSessionActivity};

    /// `work` on this machine and its namesake on `notebook`.
    fn sessions() -> [HostSession; 2] {
        let work = SessionName::try_new("work".to_owned()).unwrap();
        [
            HostSession::local(work.clone()),
            HostSession::remote(RemoteHost::try_new("notebook".to_owned()).unwrap(), work),
        ]
    }

    fn activities(revisions: [Option<(u64, u64)>; 2]) -> TerminalSessionActivities {
        TerminalSessionActivities::try_new(sessions().into_iter().zip(revisions).map(
            |(session, version)| {
                (
                    TerminalActivitySession::try_from(session).unwrap(),
                    TerminalSessionActivity {
                        attention: version.map(|(generation, revision)| {
                            TerminalAttentionVersion::new(generation, revision)
                        }),
                        title: None,
                        tool: None,
                    },
                )
            },
        ))
        .unwrap()
    }

    #[test]
    fn only_unseen_output_advances_create_notices_and_viewing_clears_only_that_session() {
        let sessions = sessions();
        let baseline = activities([Some((1, 12)), Some((2, 9))]);
        let next = activities([Some((1, 13)), Some((2, 10))]);
        let mut notices = TerminalActivityNotices::default();
        notices.observe(&baseline, None);
        assert!(!notices.has_pending(&sessions));
        notices.observe(&next, Some(&sessions[0]));
        assert!(!notices.has_pending(&sessions[..1]));
        assert!(notices.has_pending(&sessions[1..]));
        notices.mark_viewed(&sessions[0]);
        assert!(notices.has_pending(&sessions));
        notices.mark_viewed(&sessions[1]);
        notices.observe(&next, None);
        assert!(!notices.has_pending(&sessions));
        notices.observe(
            &activities([Some((1, 14)), Some((2, 11))]),
            Some(&sessions[1]),
        );
        assert!(notices.has_pending(&sessions[..1]));
        assert!(!notices.has_pending(&sessions[1..]));
    }

    #[test]
    fn missing_observations_and_restarts_do_not_invent_output() {
        let sessions = sessions();
        let work = &sessions[..1];
        let mut notices = TerminalActivityNotices::default();
        for revision in [None, Some((1, 8)), None, Some((1, 8)), Some((2, 50))] {
            notices.observe(&activities([revision, None]), None);
            assert!(!notices.has_pending(work));
        }
        notices.observe(&activities([Some((2, 51)), None]), None);
        assert!(notices.has_pending(work));
        for revision in [None, Some((3, 0))] {
            notices.observe(&activities([revision, None]), None);
            assert!(notices.has_pending(work));
        }
        notices.retain_sessions(&[]);
        notices.observe(&activities([Some((3, 10)), None]), None);
        assert!(!notices.has_pending(work));
        notices.observe(&activities([Some((3, 11)), None]), None);
        assert!(notices.has_pending(work));
        notices.observe(&TerminalSessionActivities::try_new([]).unwrap(), None);
        assert!(!notices.has_pending(work));
    }
}
