//! Changes between two activity snapshots, keyed by session, so a watcher sends only the
//! sessions that changed and its follower rebuilds the same activities.

use super::{
    TerminalActivitySession, TerminalSessionActivities, TerminalSessionActivitiesError,
    TerminalSessionActivity,
};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TerminalSessionActivitiesChanges {
    /// Sessions that appeared or changed, with their whole activity.
    pub upserted: Vec<(TerminalActivitySession, TerminalSessionActivity)>,
    /// Sessions that ended or left the subscription.
    pub removed: Vec<TerminalActivitySession>,
}

impl TerminalSessionActivitiesChanges {
    #[must_use]
    pub fn between(
        previous: &TerminalSessionActivities,
        current: &TerminalSessionActivities,
    ) -> Self {
        let mut upserted: Vec<_> = current
            .0
            .iter()
            .filter(|(session, activity)| previous.0.get(*session) != Some(*activity))
            .map(|(session, activity)| (session.clone(), activity.clone()))
            .collect();
        let mut removed: Vec<_> = previous
            .0
            .keys()
            .filter(|session| !current.0.contains_key(*session))
            .cloned()
            .collect();
        // Sessions hash in no stable order; sorting keeps equal changes equal.
        upserted.sort_by(|(left, _), (right, _)| left.sort_key().cmp(&right.sort_key()));
        removed.sort_by(|left, right| left.sort_key().cmp(&right.sort_key()));
        Self { upserted, removed }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.upserted.is_empty() && self.removed.is_empty()
    }

    /// Whether `session`'s change is to its title alone, given what `previous` held for it.
    #[must_use]
    pub fn title_only(
        previous: &TerminalSessionActivities,
        session: &TerminalActivitySession,
        activity: &TerminalSessionActivity,
    ) -> bool {
        previous.0.get(session).is_some_and(|earlier| {
            earlier.attention == activity.attention
                && earlier.tool == activity.tool
                && earlier.title != activity.title
        })
    }
}

impl TerminalActivitySession {
    fn sort_key(&self) -> (Option<&str>, &str) {
        (self.host().map(AsRef::as_ref), self.name().as_ref())
    }
}

impl TerminalSessionActivities {
    /// These activities with `changes` applied.
    pub fn with_changes(
        &self,
        changes: TerminalSessionActivitiesChanges,
    ) -> Result<Self, TerminalSessionActivitiesError> {
        let mut sessions = self.0.clone();
        for session in &changes.removed {
            sessions.remove(session);
        }
        sessions.extend(changes.upserted);
        Self::try_new(sessions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        RemoteHost,
        terminal_activity::{
            TerminalActivitySessionName, TerminalAttentionVersion, TerminalTitle, TerminalTool,
        },
    };

    fn local(name: &str) -> TerminalActivitySession {
        TerminalActivitySession::local(
            TerminalActivitySessionName::try_new(name.to_owned()).unwrap(),
        )
    }

    fn remote(name: &str) -> TerminalActivitySession {
        TerminalActivitySession::remote(
            RemoteHost::try_new("laptop".to_owned()).unwrap(),
            TerminalActivitySessionName::try_new(name.to_owned()).unwrap(),
        )
    }

    fn activity(revision: u64, title: &str) -> TerminalSessionActivity {
        TerminalSessionActivity {
            attention: Some(TerminalAttentionVersion::new(1, revision)),
            title: TerminalTitle::from_text(title),
            tool: None,
        }
    }

    fn activities(
        entries: &[(TerminalActivitySession, TerminalSessionActivity)],
    ) -> TerminalSessionActivities {
        TerminalSessionActivities::try_new(entries.iter().cloned()).unwrap()
    }

    #[test]
    fn changes_name_sessions_that_appeared_changed_or_left_and_rebuild_the_activities() {
        let previous = activities(&[
            (local("atlas"), activity(1, "vim")),
            (local("lumen"), activity(1, "zsh")),
            (remote("atlas"), activity(1, "htop")),
        ]);
        let current = activities(&[
            (local("atlas"), activity(1, "vim")),
            (local("lumen"), activity(2, "zsh")),
            (remote("work"), activity(1, "claude")),
        ]);
        let changes = TerminalSessionActivitiesChanges::between(&previous, &current);
        assert_eq!(
            changes.upserted,
            [
                (local("lumen"), activity(2, "zsh")),
                (remote("work"), activity(1, "claude")),
            ]
        );
        assert_eq!(changes.removed, [remote("atlas")]);
        assert_eq!(previous.with_changes(changes).unwrap(), current);
        assert!(TerminalSessionActivitiesChanges::between(&current, &current).is_empty());
    }

    #[test]
    fn only_a_title_change_on_a_known_session_is_title_only() {
        let previous = activities(&[(local("atlas"), activity(1, "⠋ claude"))]);
        assert!(TerminalSessionActivitiesChanges::title_only(
            &previous,
            &local("atlas"),
            &activity(1, "⠙ claude")
        ));
        assert!(!TerminalSessionActivitiesChanges::title_only(
            &previous,
            &local("atlas"),
            &activity(2, "⠙ claude")
        ));
        assert!(!TerminalSessionActivitiesChanges::title_only(
            &previous,
            &local("lumen"),
            &activity(1, "zsh")
        ));
        assert!(
            !TerminalSessionActivitiesChanges::title_only(
                &previous,
                &local("atlas"),
                &TerminalSessionActivity {
                    tool: Some(TerminalTool::Pwf),
                    ..activity(1, "pwf")
                }
            ),
            "a tool coming to the front goes out with its title"
        );
    }
}
