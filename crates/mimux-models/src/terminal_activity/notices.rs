//! Tracks unviewed terminal attention without depending on a client runtime.

use std::collections::HashMap;

use crate::{
    SessionName,
    terminal_activity::{
        TerminalActivitySessionName, TerminalAttentionVersion, TerminalSessionActivities,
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
    sessions: HashMap<TerminalActivitySessionName, SessionActivity>,
}

impl TerminalActivityNotices {
    pub fn observe(
        &mut self,
        activities: &TerminalSessionActivities,
        viewed: Option<&SessionName>,
    ) {
        self.sessions = activities
            .iter()
            .map(|(name, activity)| {
                let version = activity.attention;
                let previous = self.sessions.get(name);
                let previous_version = previous.and_then(|previous| previous.version);
                let changed = version
                    .zip(previous_version)
                    .is_some_and(|(next, previous)| next.follows(previous));
                let pending = viewed != Some(name.as_session_name())
                    && (changed || previous.is_some_and(|previous| previous.pending));
                (
                    name.clone(),
                    SessionActivity {
                        version: version.or(previous_version),
                        pending,
                    },
                )
            })
            .collect();
    }

    pub fn retain_sessions(&mut self, names: &[TerminalActivitySessionName]) {
        self.sessions.retain(|name, _| names.contains(name));
    }

    pub fn mark_viewed(&mut self, name: &SessionName) -> bool {
        self.sessions
            .get_mut(name)
            .is_some_and(|session| std::mem::take(&mut session.pending))
    }

    #[must_use]
    pub fn has_pending(&self, names: &[SessionName]) -> bool {
        names.iter().any(|name| {
            self.sessions
                .get(name)
                .is_some_and(|session| session.pending)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal_activity::TerminalSessionActivity;

    fn activities(revisions: [Option<(u64, u64)>; 2]) -> TerminalSessionActivities {
        TerminalSessionActivities::try_new(["work", "work-1"].into_iter().zip(revisions).map(
            |(name, version)| {
                (
                    TerminalActivitySessionName::try_new(name.to_owned()).unwrap(),
                    TerminalSessionActivity {
                        attention: version.map(|(generation, revision)| {
                            TerminalAttentionVersion::new(generation, revision)
                        }),
                        title: None,
                    },
                )
            },
        ))
        .unwrap()
    }

    #[test]
    fn only_unseen_output_advances_create_notices_and_viewing_clears_only_that_session() {
        let names = ["work", "work-1"].map(|name| SessionName::try_new(name.to_owned()).unwrap());
        let baseline = activities([Some((1, 12)), Some((2, 9))]);
        let next = activities([Some((1, 13)), Some((2, 10))]);
        let mut notices = TerminalActivityNotices::default();
        notices.observe(&baseline, None);
        assert!(!notices.has_pending(&names));
        notices.observe(&next, Some(&names[0]));
        assert!(!notices.has_pending(&names[..1]));
        assert!(notices.has_pending(&names[1..]));
        notices.mark_viewed(&names[0]);
        assert!(notices.has_pending(&names));
        notices.mark_viewed(&names[1]);
        notices.observe(&next, None);
        assert!(!notices.has_pending(&names));
        notices.observe(&activities([Some((1, 14)), Some((2, 11))]), None);
        assert!(notices.has_pending(&names[..1]));
        assert!(notices.has_pending(&names[1..]));
    }

    #[test]
    fn missing_observations_and_restarts_do_not_invent_output() {
        let name = SessionName::try_new("work".to_owned()).unwrap();
        let names = std::slice::from_ref(&name);
        let mut notices = TerminalActivityNotices::default();
        for revision in [None, Some((1, 8)), None, Some((1, 8)), Some((2, 50))] {
            notices.observe(&activities([revision, None]), None);
            assert!(!notices.has_pending(names));
        }
        notices.observe(&activities([Some((2, 51)), None]), None);
        assert!(notices.has_pending(names));
        for revision in [None, Some((3, 0))] {
            notices.observe(&activities([revision, None]), None);
            assert!(notices.has_pending(names));
        }
        notices.retain_sessions(&[]);
        notices.observe(&activities([Some((3, 10)), None]), None);
        assert!(!notices.has_pending(names));
        notices.observe(&activities([Some((3, 11)), None]), None);
        assert!(notices.has_pending(names));
        notices.observe(&TerminalSessionActivities::try_new([]).unwrap(), None);
        assert!(!notices.has_pending(names));
    }
}
