//! Which attention pushes go out, and when: one per stretch a session goes unviewed, for sessions
//! of projects that push, with an agent's wait held while the owner is active at the desk.
//! [Terminal notifications](../../../../docs/terminal-notifications.md#desk-first) own the rule.

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use mimux_models::{
    PushTarget, PushTargets, SessionName,
    push_notifications::desk_presence::{DESK_PRESENCE_EXPIRY, DeskPresence},
    terminal_activity::TerminalAttentionReason,
};
use tokio::time::Instant;

/// How long a push waits while the owner is active at the desk, whose notifications reach them
/// first.
pub(super) const DESK_PUSH_HOLD: Duration = Duration::from_mins(2);

/// The desk's latest presence, which holds until it expires.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct DeskPresenceReport {
    presence: DeskPresence,
    received_at: Instant,
}

impl DeskPresenceReport {
    pub(crate) const fn new(presence: DeskPresence, received_at: Instant) -> Self {
        Self {
            presence,
            received_at,
        }
    }

    /// Until when the report says the owner is active; `None` for an away report.
    fn active_until(self) -> Option<Instant> {
        (self.presence == DeskPresence::Active).then(|| self.received_at + DESK_PRESENCE_EXPIRY)
    }
}

/// A push to send now.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct ReadyPush {
    pub(super) project: PushTarget,
    pub(super) session: SessionName,
    pub(super) reason: TerminalAttentionReason,
}

/// An agent's wait, held until its answer, the hold's end, or the owner leaving the desk.
#[derive(Debug)]
struct HeldPush {
    project: PushTarget,
    reason: TerminalAttentionReason,
    release_at: Instant,
}

impl HeldPush {
    fn ready(self, session: SessionName) -> ReadyPush {
        ReadyPush {
            project: self.project,
            session,
            reason: self.reason,
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct AttentionPushGate {
    outstanding: HashSet<SessionName>,
    held: HashMap<SessionName, HeldPush>,
    desk: Option<DeskPresenceReport>,
}

impl AttentionPushGate {
    /// The push for `session`'s attention at `now`: none when its project pushes nothing, a
    /// window shows it, or a push went out since it was last shown; held while the owner is
    /// active at the desk when `agent_waiting` says an agent in the session needs the owner, whose
    /// desktop alerts them.
    pub(super) fn admit<'a>(
        &mut self,
        session: &SessionName,
        reason: TerminalAttentionReason,
        targets: &PushTargets,
        viewed: impl IntoIterator<Item = &'a SessionName>,
        agent_waiting: bool,
        now: Instant,
    ) -> Option<ReadyPush> {
        let project = targets.project_for_session(session)?;
        if viewed.into_iter().any(|name| name == session) || self.outstanding.contains(session) {
            return None;
        }
        self.outstanding.insert(session.clone());
        if agent_waiting && self.desk_active(now) {
            self.held.insert(
                session.clone(),
                HeldPush {
                    project: project.clone(),
                    reason,
                    release_at: now + DESK_PUSH_HOLD,
                },
            );
            return None;
        }
        Some(ReadyPush {
            project: project.clone(),
            session: session.clone(),
            reason,
        })
    }

    pub(super) fn desk_reported(&mut self, report: DeskPresenceReport) {
        self.desk = Some(report);
    }

    /// Notes the sessions whose agents need the owner now. A held push whose agent no longer
    /// does was answered, so it is dropped, and the session's next attention pushes again.
    pub(super) fn agents_waiting(&mut self, waiting: &HashSet<SessionName>) {
        let outstanding = &mut self.outstanding;
        self.held.retain(|session, _| {
            let still_waiting = waiting.contains(session);
            if !still_waiting {
                outstanding.remove(session);
            }
            still_waiting
        });
    }

    /// The held pushes due at `now`: those held for [`DESK_PUSH_HOLD`], and every one once the
    /// owner left the desk or the desk's report expired.
    pub(super) fn release(&mut self, now: Instant) -> Vec<ReadyPush> {
        let away = !self.desk_active(now);
        let due: Vec<SessionName> = self
            .held
            .iter()
            .filter(|(_, held)| away || held.release_at <= now)
            .map(|(session, _)| session.clone())
            .collect();
        due.into_iter()
            .filter_map(|session| Some(self.held.remove(&session)?.ready(session)))
            .collect()
    }

    /// Every held push, as when the server stops.
    pub(super) fn release_all(&mut self) -> Vec<ReadyPush> {
        self.held
            .drain()
            .map(|(session, held)| held.ready(session))
            .collect()
    }

    /// When [`Self::release`] next has a push due, while any is held.
    pub(super) fn next_release(&self) -> Option<Instant> {
        let earliest = self.held.values().map(|held| held.release_at).min()?;
        Some(
            self.desk
                .and_then(DeskPresenceReport::active_until)
                .map_or(earliest, |expiry| earliest.min(expiry)),
        )
    }

    /// Forgets the shown `sessions`, dropping the pushes they held.
    pub(super) fn viewed<'a>(&mut self, sessions: impl IntoIterator<Item = &'a SessionName>) {
        for session in sessions {
            self.outstanding.remove(session);
            self.held.remove(session);
        }
    }

    /// Forgets `session`, as once it ended, giving back the push it held, which goes out now.
    pub(super) fn forget(&mut self, session: &SessionName) -> Option<ReadyPush> {
        self.outstanding.remove(session);
        Some(self.held.remove(session)?.ready(session.clone()))
    }

    /// Forgets every session and drops the pushes they held, as once no project pushes; the
    /// desk's presence stays.
    pub(super) fn clear(&mut self) {
        self.outstanding.clear();
        self.held.clear();
    }

    fn desk_active(&self, now: Instant) -> bool {
        self.desk
            .and_then(DeskPresenceReport::active_until)
            .is_some_and(|until| now < until)
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{ProjectMuxSessionName, ProjectName};

    use super::*;

    fn session(name: &str) -> SessionName {
        SessionName::try_new(name.to_owned()).unwrap()
    }

    fn targets() -> PushTargets {
        PushTargets::new(
            vec![PushTarget::new(
                ProjectName::try_new("Work".to_owned()).unwrap(),
                ProjectMuxSessionName::try_new("work".to_owned()).unwrap(),
            )],
            Vec::new(),
        )
    }

    fn admit(
        gate: &mut AttentionPushGate,
        name: &str,
        viewed: &[&SessionName],
        agent_waiting: bool,
        now: Instant,
    ) -> Option<ReadyPush> {
        gate.admit(
            &session(name),
            TerminalAttentionReason::Bell,
            &targets(),
            viewed.iter().copied(),
            agent_waiting,
            now,
        )
    }

    fn sessions(pushes: &[ReadyPush]) -> Vec<String> {
        pushes.iter().map(|push| push.session.to_string()).collect()
    }

    #[test]
    fn pushes_once_per_unviewed_stretch_for_target_sessions_only() {
        let now = Instant::now();
        let mut gate = AttentionPushGate::default();
        let work = session("work");
        assert!(admit(&mut gate, "other", &[], false, now).is_none());
        assert!(admit(&mut gate, "work", &[&session("work-1")], false, now).is_some());
        assert!(admit(&mut gate, "work", &[], false, now).is_none());
        gate.viewed([&work]);
        assert!(admit(&mut gate, "work", &[], false, now).is_some());
        assert_eq!(gate.forget(&work), None);
        assert!(admit(&mut gate, "work", &[&work], false, now).is_none());
        assert!(admit(&mut gate, "work", &[], false, now).is_some());
        gate.clear();
        assert!(admit(&mut gate, "work", &[], false, now).is_some());
    }

    #[test]
    fn an_active_desk_holds_an_agents_wait_until_the_hold_ends() {
        let start = Instant::now();
        let mut gate = AttentionPushGate::default();
        gate.desk_reported(DeskPresenceReport::new(DeskPresence::Active, start));
        assert!(
            admit(&mut gate, "work-1", &[], false, start).is_some(),
            "attention without a waiting agent is not held"
        );
        assert!(admit(&mut gate, "work", &[], true, start).is_none());
        assert_eq!(
            gate.next_release(),
            Some(start + DESK_PRESENCE_EXPIRY),
            "the report expires before the hold ends"
        );
        let reported = start + Duration::from_secs(60);
        gate.desk_reported(DeskPresenceReport::new(DeskPresence::Active, reported));
        assert_eq!(gate.next_release(), Some(start + DESK_PUSH_HOLD));
        assert_eq!(gate.release(reported), Vec::<ReadyPush>::new());
        let due = start + DESK_PUSH_HOLD;
        gate.desk_reported(DeskPresenceReport::new(DeskPresence::Active, due));
        assert_eq!(sessions(&gate.release(due)), ["work"]);
        assert_eq!(gate.next_release(), None);
        assert!(
            admit(&mut gate, "work", &[], true, due).is_none(),
            "one push per unviewed stretch"
        );
    }

    #[test]
    fn locking_or_idling_releases_held_pushes_at_once() {
        let start = Instant::now();
        let mut gate = AttentionPushGate::default();
        gate.desk_reported(DeskPresenceReport::new(DeskPresence::Active, start));
        assert!(admit(&mut gate, "work", &[], true, start).is_none());
        let away = start + Duration::from_secs(5);
        gate.desk_reported(DeskPresenceReport::new(DeskPresence::Away, away));
        assert_eq!(sessions(&gate.release(away)), ["work"]);
        gate.viewed([&session("work")]);
        assert!(
            admit(&mut gate, "work", &[], true, away).is_some(),
            "an away desk holds nothing"
        );
    }

    #[test]
    fn a_report_that_is_not_repeated_expires_and_releases_held_pushes() {
        let start = Instant::now();
        let mut gate = AttentionPushGate::default();
        gate.desk_reported(DeskPresenceReport::new(DeskPresence::Active, start));
        let later = start + Duration::from_secs(80);
        assert!(admit(&mut gate, "work", &[], true, later).is_none());
        let expiry = start + DESK_PRESENCE_EXPIRY;
        assert_eq!(gate.next_release(), Some(expiry));
        assert_eq!(
            gate.release(expiry - Duration::from_millis(1)),
            Vec::<ReadyPush>::new()
        );
        assert_eq!(sessions(&gate.release(expiry)), ["work"]);
        gate.viewed([&session("work")]);
        assert!(admit(&mut gate, "work", &[], true, expiry).is_some());
    }

    #[test]
    fn viewing_or_answering_the_agent_drops_a_held_push() {
        let start = Instant::now();
        let mut gate = AttentionPushGate::default();
        gate.desk_reported(DeskPresenceReport::new(DeskPresence::Active, start));
        let work = session("work");
        assert!(admit(&mut gate, "work", &[], true, start).is_none());
        gate.viewed([&work]);
        assert_eq!(gate.next_release(), None, "viewing the session drops it");

        assert!(admit(&mut gate, "work", &[], true, start).is_none());
        gate.agents_waiting(&HashSet::from([work.clone()]));
        assert!(gate.next_release().is_some(), "the agent still waits");
        gate.agents_waiting(&HashSet::new());
        assert_eq!(gate.next_release(), None, "the agent was answered");
        assert!(
            admit(&mut gate, "work", &[], true, start).is_none(),
            "the next wait is held again"
        );
        gate.agents_waiting(&HashSet::new());
        let away = start + Duration::from_secs(1);
        gate.desk_reported(DeskPresenceReport::new(DeskPresence::Away, away));
        assert!(gate.release(away).is_empty(), "nothing answered is sent");
    }

    #[test]
    fn an_ended_session_or_a_stopping_server_sends_what_it_held() {
        let start = Instant::now();
        let mut gate = AttentionPushGate::default();
        gate.desk_reported(DeskPresenceReport::new(DeskPresence::Active, start));
        let work = session("work");
        assert!(admit(&mut gate, "work", &[], true, start).is_none());
        assert!(admit(&mut gate, "work-1", &[], true, start).is_none());
        assert_eq!(
            gate.forget(&work).map(|push| push.session),
            Some(work.clone())
        );
        assert_eq!(sessions(&gate.release_all()), ["work-1"]);
        assert_eq!(gate.next_release(), None);
        assert_eq!(gate.release_all(), Vec::<ReadyPush>::new());
    }
}
