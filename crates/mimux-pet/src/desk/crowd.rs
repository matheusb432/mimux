//! Merges the reports of every Claude Code session into the one report the desk pet animates.
//! The merged serials are counted here, so a turn that ends in any session reacts once, and a
//! session that disappears does not replay its old events.
//!
//! A session reacts only when a serial passes the highest it has shown. A lower serial becomes the
//! new baseline only once it holds for a while: a reloaded mod restarts its counters, while a
//! session whose file two writers race over alternates between old and new serials and must not
//! replay their difference on every flip.
//!
//! A session's turn is finished once it ends while the crowd watches, unless the user aborted it,
//! and stays finished until the session starts another turn, takes another prompt, leaves, or the
//! user acknowledges it. A finished session is done once none of its agents is still at work.

use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use crate::report::{Activity, CrowdReport, EndedTurn, Report, SessionId, TurnEnding};

#[derive(Debug, Default)]
pub struct Crowd {
    sessions_seen: BTreeMap<SessionId, SeenSession>,
    prompt_serial: u64,
    ended_turn: Option<EndedTurn>,
}

const SERIAL_RESET_SETTLE: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug)]
struct SeenSession {
    prompt_serial_high: u64,
    ended_turn_serial_high: u64,
    lowered_since: Option<Instant>,
    is_finished: bool,
    has_live_agents: bool,
}

impl SeenSession {
    fn first(report: &Report) -> Self {
        Self {
            prompt_serial_high: report.prompt_serial,
            ended_turn_serial_high: ended_turn_serial(report),
            lowered_since: None,
            is_finished: false,
            has_live_agents: report.live_agent_count > 0,
        }
    }

    fn is_done(self) -> bool {
        self.is_finished && !self.has_live_agents
    }
}

fn ended_turn_serial(report: &Report) -> u64 {
    report.ended_turn.map_or(0, |ended_turn| ended_turn.serial)
}

impl Crowd {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn hear(&mut self, sessions: &BTreeMap<SessionId, Report>, now: Instant) -> CrowdReport {
        let mut sessions_seen_next = BTreeMap::new();
        for (session_id, report) in sessions {
            let seen = match self.sessions_seen.get(session_id).copied() {
                Some(previous) => self.react_to(previous, report, now),
                None => SeenSession::first(report),
            };
            sessions_seen_next.insert(session_id.clone(), seen);
        }
        self.sessions_seen = sessions_seen_next;

        CrowdReport {
            activity: merged_activity(sessions),
            prompt_serial: self.prompt_serial,
            ended_turn: self.ended_turn,
        }
    }

    /// The sessions whose finished turn the user has not acknowledged yet.
    pub fn done_session_ids(&self) -> Vec<SessionId> {
        self.sessions_seen
            .iter()
            .filter(|(_, seen)| seen.is_done())
            .map(|(session_id, _)| session_id.clone())
            .collect()
    }

    pub fn done_session_count(&self) -> usize {
        self.sessions_seen
            .values()
            .filter(|seen| seen.is_done())
            .count()
    }

    pub fn acknowledge_session(
        &mut self,
        session: &mimux_models::HostSession,
        reports: &BTreeMap<SessionId, Report>,
    ) {
        for (id, seen) in &mut self.sessions_seen {
            if seen.is_done()
                && reports
                    .get(id)
                    .is_some_and(|report| &report.session == session)
            {
                seen.is_finished = false;
            }
        }
    }

    fn react_to(&mut self, previous: SeenSession, report: &Report, now: Instant) -> SeenSession {
        let ended_turn_serial_now = ended_turn_serial(report);
        let is_lowered = report.prompt_serial < previous.prompt_serial_high
            || ended_turn_serial_now < previous.ended_turn_serial_high;
        if is_lowered {
            let lowered_since = previous.lowered_since.unwrap_or(now);
            if now.duration_since(lowered_since) >= SERIAL_RESET_SETTLE {
                return SeenSession::first(report);
            }
            return SeenSession {
                lowered_since: Some(lowered_since),
                has_live_agents: report.live_agent_count > 0,
                ..previous
            };
        }
        let is_prompted = report.prompt_serial > previous.prompt_serial_high;
        if is_prompted {
            self.prompt_serial += 1;
        }
        let mut is_finished = previous.is_finished && !is_prompted;
        if let Some(ended_turn) = report.ended_turn
            && ended_turn.serial > previous.ended_turn_serial_high
        {
            self.ended_turn = Some(EndedTurn {
                serial: self.ended_turn.map_or(0, |merged| merged.serial) + 1,
                ending: ended_turn.ending,
            });
            // A session idle after both serials grew took its prompt before the turn that ended.
            is_finished = ended_turn.ending != TurnEnding::Aborted;
        }
        SeenSession {
            prompt_serial_high: report.prompt_serial,
            ended_turn_serial_high: ended_turn_serial_now,
            lowered_since: None,
            is_finished: is_finished && report.activity == Activity::Idle,
            has_live_agents: report.live_agent_count > 0,
        }
    }
}

fn merged_activity(sessions: &BTreeMap<SessionId, Report>) -> Activity {
    sessions
        .values()
        .map(Report::activity_shown)
        .reduce(|highest, activity| {
            if activity_rank(activity) > activity_rank(highest) {
                activity
            } else {
                highest
            }
        })
        .unwrap_or(Activity::Idle)
}

fn activity_rank(activity: Activity) -> u8 {
    match activity {
        Activity::Idle => 0,
        Activity::Thinking => 1,
        Activity::Answering => 2,
        Activity::Working { .. } => 3,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::LazyLock;

    use super::*;

    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    use crate::report::{TurnEnding, WorkKind};

    fn session(stem: &str) -> SessionId {
        SessionId::parse(stem).unwrap()
    }

    fn report(activity: Activity, prompt_serial: u64, ended_turn: Option<EndedTurn>) -> Report {
        Report {
            activity,
            prompt_serial,
            ended_turn,
            ..Report::idle()
        }
    }

    fn ended(serial: u64, ending: TurnEnding) -> EndedTurn {
        EndedTurn { serial, ending }
    }

    fn sessions<const N: usize>(entries: [(&str, Report); N]) -> BTreeMap<SessionId, Report> {
        entries
            .into_iter()
            .map(|(stem, report)| (session(stem), report))
            .collect()
    }

    #[test]
    fn first_sighting_of_a_session_reacts_to_nothing() {
        let mut crowd = Crowd::new();

        let merged = crowd.hear(
            &sessions([(
                "a",
                report(
                    Activity::Working {
                        work: WorkKind::Typing,
                    },
                    5,
                    Some(ended(2, TurnEnding::Answer)),
                ),
            )]),
            *START,
        );

        assert_eq!(merged.prompt_serial, 0);
        assert_eq!(merged.ended_turn, None);
    }

    #[test]
    fn growing_prompt_serial_bumps_the_merged_serial_by_one() {
        let mut crowd = Crowd::new();
        crowd.hear(&sessions([("a", report(Activity::Idle, 1, None))]), *START);

        let merged = crowd.hear(&sessions([("a", report(Activity::Idle, 4, None))]), *START);

        assert_eq!(merged.prompt_serial, 1);
    }

    #[test]
    fn growing_ended_turn_serial_sets_the_next_merged_ending() {
        let mut crowd = Crowd::new();
        crowd.hear(&sessions([("a", report(Activity::Idle, 0, None))]), *START);

        let first = crowd.hear(
            &sessions([(
                "a",
                report(Activity::Idle, 0, Some(ended(1, TurnEnding::Answer))),
            )]),
            *START,
        );
        let second = crowd.hear(
            &sessions([(
                "a",
                report(Activity::Idle, 0, Some(ended(2, TurnEnding::Aborted))),
            )]),
            *START,
        );

        assert_eq!(
            first.ended_turn,
            Some(EndedTurn {
                serial: 1,
                ending: TurnEnding::Answer
            })
        );
        assert_eq!(
            second.ended_turn,
            Some(EndedTurn {
                serial: 2,
                ending: TurnEnding::Aborted
            })
        );
    }

    #[test]
    fn two_endings_in_one_call_both_count_and_the_later_key_wins() {
        let mut crowd = Crowd::new();
        crowd.hear(
            &sessions([
                ("a", report(Activity::Idle, 0, None)),
                ("b", report(Activity::Idle, 0, None)),
            ]),
            *START,
        );

        let merged = crowd.hear(
            &sessions([
                (
                    "a",
                    report(Activity::Idle, 0, Some(ended(1, TurnEnding::Answer))),
                ),
                (
                    "b",
                    report(Activity::Idle, 0, Some(ended(1, TurnEnding::Error))),
                ),
            ]),
            *START,
        );

        assert_eq!(
            merged.ended_turn,
            Some(EndedTurn {
                serial: 2,
                ending: TurnEnding::Error
            })
        );
    }

    #[test]
    fn serials_flipping_between_two_writers_never_react() {
        let mut crowd = Crowd::new();
        let stale = report(Activity::Idle, 4, Some(ended(2, TurnEnding::Answer)));
        let restarted = report(Activity::Idle, 0, None);
        crowd.hear(&sessions([("a", stale.clone())]), *START);

        let mut merged = CrowdReport::IDLE;
        for second in 1..=30 {
            let flip = if second % 2 == 0 { &stale } else { &restarted };
            merged = crowd.hear(
                &sessions([("a", flip.clone())]),
                *START + Duration::from_secs(second),
            );
        }

        assert_eq!(merged.prompt_serial, 0);
        assert_eq!(merged.ended_turn, None);
    }

    #[test]
    fn a_lowered_serial_that_holds_becomes_the_new_baseline() {
        let mut crowd = Crowd::new();
        crowd.hear(
            &sessions([(
                "a",
                report(Activity::Idle, 5, Some(ended(3, TurnEnding::Answer))),
            )]),
            *START,
        );
        let restarted = sessions([("a", report(Activity::Idle, 0, None))]);
        crowd.hear(&restarted, *START + Duration::from_secs(1));
        let settled = crowd.hear(
            &restarted,
            *START + Duration::from_secs(1) + SERIAL_RESET_SETTLE,
        );
        assert_eq!(settled.prompt_serial, 0);
        assert_eq!(settled.ended_turn, None);

        let grown_again = crowd.hear(
            &sessions([(
                "a",
                report(Activity::Idle, 1, Some(ended(1, TurnEnding::Error))),
            )]),
            *START + Duration::from_secs(12),
        );

        assert_eq!(grown_again.prompt_serial, 1);
        assert_eq!(
            grown_again.ended_turn,
            Some(EndedTurn {
                serial: 1,
                ending: TurnEnding::Error
            })
        );
    }

    #[test]
    fn a_forgotten_session_that_returns_is_seen_for_the_first_time_again() {
        let mut crowd = Crowd::new();
        crowd.hear(&sessions([("a", report(Activity::Idle, 1, None))]), *START);
        crowd.hear(&BTreeMap::new(), *START);

        let merged = crowd.hear(&sessions([("a", report(Activity::Idle, 3, None))]), *START);

        assert_eq!(merged.prompt_serial, 0);
    }

    #[test]
    fn merged_serials_survive_a_session_disappearing() {
        let mut crowd = Crowd::new();
        crowd.hear(&sessions([("a", report(Activity::Idle, 0, None))]), *START);
        crowd.hear(
            &sessions([(
                "a",
                report(Activity::Idle, 1, Some(ended(1, TurnEnding::Answer))),
            )]),
            *START,
        );

        let merged = crowd.hear(&BTreeMap::new(), *START);

        assert_eq!(merged.prompt_serial, 1);
        assert_eq!(
            merged.ended_turn,
            Some(EndedTurn {
                serial: 1,
                ending: TurnEnding::Answer
            })
        );
    }

    #[test]
    fn working_outranks_answering_outranks_thinking_outranks_idle() {
        let mut crowd = Crowd::new();

        let answering_and_thinking = crowd.hear(
            &sessions([
                ("a", report(Activity::Thinking, 0, None)),
                ("b", report(Activity::Answering, 0, None)),
            ]),
            *START,
        );
        let working_and_answering = crowd.hear(
            &sessions([
                ("a", report(Activity::Answering, 0, None)),
                (
                    "b",
                    report(
                        Activity::Working {
                            work: WorkKind::Surfing,
                        },
                        0,
                        None,
                    ),
                ),
            ]),
            *START,
        );
        let idle_and_thinking = crowd.hear(
            &sessions([
                ("a", report(Activity::Idle, 0, None)),
                ("b", report(Activity::Thinking, 0, None)),
            ]),
            *START,
        );

        assert_eq!(answering_and_thinking.activity, Activity::Answering);
        assert_eq!(
            working_and_answering.activity,
            Activity::Working {
                work: WorkKind::Surfing
            }
        );
        assert_eq!(idle_and_thinking.activity, Activity::Thinking);
    }

    #[test]
    fn equally_ranked_activities_go_to_the_first_session_in_key_order() {
        let mut crowd = Crowd::new();

        let merged = crowd.hear(
            &sessions([
                (
                    "b",
                    report(
                        Activity::Working {
                            work: WorkKind::Hammering,
                        },
                        0,
                        None,
                    ),
                ),
                (
                    "a",
                    report(
                        Activity::Working {
                            work: WorkKind::Typing,
                        },
                        0,
                        None,
                    ),
                ),
            ]),
            *START,
        );

        assert_eq!(
            merged.activity,
            Activity::Working {
                work: WorkKind::Typing
            }
        );
    }

    fn done_stems(crowd: &Crowd) -> Vec<String> {
        crowd
            .done_session_ids()
            .iter()
            .map(|session_id| session_id.as_str().to_owned())
            .collect()
    }

    #[test]
    fn a_turn_that_ends_leaves_its_session_done_until_its_next_prompt() {
        let mut crowd = Crowd::new();
        crowd.hear(
            &sessions([
                ("a", report(Activity::Thinking, 1, None)),
                ("b", report(Activity::Thinking, 1, None)),
            ]),
            *START,
        );

        crowd.hear(
            &sessions([
                (
                    "a",
                    report(Activity::Idle, 1, Some(ended(1, TurnEnding::Answer))),
                ),
                ("b", report(Activity::Thinking, 1, None)),
            ]),
            *START,
        );
        assert_eq!(done_stems(&crowd), ["a"]);

        crowd.hear(
            &sessions([
                (
                    "a",
                    report(Activity::Idle, 2, Some(ended(1, TurnEnding::Answer))),
                ),
                ("b", report(Activity::Thinking, 1, None)),
            ]),
            *START,
        );
        assert_eq!(done_stems(&crowd), Vec::<String>::new());
    }

    #[test]
    fn a_turn_prompted_and_ended_between_two_reads_is_done() {
        let mut crowd = Crowd::new();
        crowd.hear(&sessions([("a", report(Activity::Idle, 1, None))]), *START);

        crowd.hear(
            &sessions([(
                "a",
                report(Activity::Idle, 2, Some(ended(1, TurnEnding::Answer))),
            )]),
            *START,
        );

        assert_eq!(done_stems(&crowd), ["a"]);
    }

    #[test]
    fn a_turn_that_fails_is_done_but_an_aborted_one_is_not() {
        let mut crowd = Crowd::new();
        crowd.hear(
            &sessions([
                ("a", report(Activity::Thinking, 1, None)),
                ("b", report(Activity::Thinking, 1, None)),
            ]),
            *START,
        );

        crowd.hear(
            &sessions([
                (
                    "a",
                    report(Activity::Idle, 1, Some(ended(1, TurnEnding::Error))),
                ),
                (
                    "b",
                    report(Activity::Idle, 1, Some(ended(1, TurnEnding::Aborted))),
                ),
            ]),
            *START,
        );

        assert_eq!(done_stems(&crowd), ["a"]);
    }

    #[test]
    fn a_done_session_that_starts_another_turn_or_leaves_is_no_longer_done() {
        let mut crowd = Crowd::new();
        let done = sessions([
            (
                "a",
                report(Activity::Idle, 1, Some(ended(1, TurnEnding::Answer))),
            ),
            (
                "b",
                report(Activity::Idle, 1, Some(ended(1, TurnEnding::Answer))),
            ),
        ]);
        crowd.hear(
            &sessions([
                ("a", report(Activity::Thinking, 1, None)),
                ("b", report(Activity::Thinking, 1, None)),
            ]),
            *START,
        );
        crowd.hear(&done, *START);
        assert_eq!(done_stems(&crowd), ["a", "b"]);

        crowd.hear(
            &sessions([(
                "a",
                report(Activity::Thinking, 1, Some(ended(1, TurnEnding::Answer))),
            )]),
            *START,
        );

        assert_eq!(done_stems(&crowd), Vec::<String>::new());
    }

    #[test]
    fn acknowledging_clears_done_sessions_until_another_turn_ends() {
        let mut crowd = Crowd::new();
        crowd.hear(
            &sessions([("a", report(Activity::Thinking, 1, None))]),
            *START,
        );
        let first_ending = sessions([(
            "a",
            report(Activity::Idle, 1, Some(ended(1, TurnEnding::Answer))),
        )]);
        crowd.hear(&first_ending, *START);

        crowd.acknowledge_session(&Report::idle().session, &first_ending);
        crowd.hear(&first_ending, *START);
        assert_eq!(done_stems(&crowd), Vec::<String>::new());

        crowd.hear(
            &sessions([(
                "a",
                report(Activity::Idle, 1, Some(ended(2, TurnEnding::Answer))),
            )]),
            *START,
        );
        assert_eq!(done_stems(&crowd), ["a"]);
    }

    #[test]
    fn a_finished_session_is_done_only_once_its_agents_stop_working() {
        let mut crowd = Crowd::new();
        let finished_with_agents = |live_agent_count| Report {
            live_agent_count,
            ..report(Activity::Idle, 1, Some(ended(1, TurnEnding::Answer)))
        };
        crowd.hear(
            &sessions([("a", report(Activity::Thinking, 1, None))]),
            *START,
        );

        crowd.hear(&sessions([("a", finished_with_agents(2))]), *START);
        crowd.acknowledge_session(
            &Report::idle().session,
            &sessions([("a", finished_with_agents(2))]),
        );
        assert_eq!(done_stems(&crowd), Vec::<String>::new());

        crowd.hear(&sessions([("a", finished_with_agents(0))]), *START);
        assert_eq!(done_stems(&crowd), ["a"]);
    }

    #[test]
    fn a_done_session_stays_done_while_a_lowered_serial_flickers_and_starts_over_once_it_holds() {
        let mut crowd = Crowd::new();
        crowd.hear(
            &sessions([("a", report(Activity::Thinking, 3, None))]),
            *START,
        );
        crowd.hear(
            &sessions([(
                "a",
                report(Activity::Idle, 3, Some(ended(2, TurnEnding::Answer))),
            )]),
            *START,
        );
        let restarted = sessions([("a", report(Activity::Idle, 0, None))]);

        crowd.hear(&restarted, *START + Duration::from_secs(1));
        assert_eq!(done_stems(&crowd), ["a"]);

        let settled = crowd.hear(
            &restarted,
            *START + Duration::from_secs(1) + SERIAL_RESET_SETTLE,
        );
        assert_eq!(done_stems(&crowd), Vec::<String>::new());
        assert_eq!(
            settled.ended_turn.map(|ended_turn| ended_turn.serial),
            Some(1)
        );
    }

    #[test]
    fn a_session_first_seen_after_its_turn_ended_is_not_done() {
        let mut crowd = Crowd::new();

        crowd.hear(
            &sessions([(
                "a",
                report(Activity::Idle, 1, Some(ended(1, TurnEnding::Answer))),
            )]),
            *START,
        );

        assert_eq!(done_stems(&crowd), Vec::<String>::new());
    }

    #[test]
    fn a_session_idle_while_its_agents_work_delegates_to_them() {
        let mut crowd = Crowd::new();
        let waiting_on_agents = Report {
            live_agent_count: 4,
            ..report(Activity::Idle, 1, None)
        };

        let merged = crowd.hear(&sessions([("a", waiting_on_agents)]), *START);

        assert_eq!(
            merged.activity,
            Activity::Working {
                work: WorkKind::Delegating
            }
        );
    }

    #[test]
    fn no_sessions_means_idle() {
        let merged = Crowd::new().hear(&BTreeMap::new(), *START);

        assert_eq!(merged.activity, Activity::Idle);
    }
}
