//! Chooses the GUI destination for a click, prioritizing waiting and completed sessions.

use std::collections::{BTreeMap, HashSet};

use mimux_models::HostSession;

use crate::{
    report::{Report, SessionId},
    server_link::sessions::WaitingSession,
};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ClickOutcome {
    Session(HostSession),
    /// Acknowledges this session once its launch begins.
    DoneSession(HostSession),
    Gui,
}

/// The multiplexer sessions the done agents run in, each once, since agents sharing one are one
/// session to open. An agent with no report is skipped.
pub(super) fn done_sessions(
    done_session_ids: &[SessionId],
    reports: &BTreeMap<SessionId, Report>,
) -> Vec<HostSession> {
    let mut seen = HashSet::new();
    done_session_ids
        .iter()
        .filter_map(|session_id| reports.get(session_id))
        .filter(|report| seen.insert(&report.session))
        .map(|report| report.session.clone())
        .collect()
}

pub(super) fn click_outcome(
    waiting: &[WaitingSession],
    done_sessions: &[HostSession],
    reports: &BTreeMap<SessionId, Report>,
    now: std::time::SystemTime,
) -> ClickOutcome {
    if let Some(first) = waiting.first() {
        return ClickOutcome::Session(first.session.clone());
    }
    if let Some(first) = done_sessions.first() {
        return ClickOutcome::DoneSession(first.clone());
    }
    match reports
        .values()
        .find(|report| super::cache::is_cooling(report, now))
    {
        Some(report) => ClickOutcome::Session(report.session.clone()),
        None => ClickOutcome::Gui,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use mimux_models::{RemoteHost, SessionName, agents::AgentTime};

    use super::*;

    fn session(name: &str) -> HostSession {
        HostSession::local(SessionName::try_new(name.to_owned()).unwrap())
    }

    fn waiting(names: &[&str]) -> Vec<WaitingSession> {
        names
            .iter()
            .map(|name| WaitingSession {
                session: session(name),
                waiting_since: AgentTime::from_unix_micros(0),
            })
            .collect()
    }

    #[test]
    fn clicks_prioritize_the_first_waiting_then_done_session_and_fall_back_to_the_gui() {
        let reports = BTreeMap::new();
        let now = std::time::SystemTime::now();
        assert_eq!(
            click_outcome(
                &waiting(&["orchard", "shed"]),
                &[session("barn")],
                &reports,
                now
            ),
            ClickOutcome::Session(session("orchard"))
        );
        assert_eq!(
            click_outcome(&[], &[session("orchard"), session("shed")], &reports, now),
            ClickOutcome::DoneSession(session("orchard"))
        );
        assert_eq!(click_outcome(&[], &[], &reports, now), ClickOutcome::Gui);
    }

    #[test]
    fn done_agents_count_once_per_multiplexer_session_on_its_host() {
        let id = |stem: &str| SessionId::parse(stem).unwrap();
        let on_gus = HostSession::remote(
            RemoteHost::try_new("gus".to_owned()).unwrap(),
            SessionName::try_new("orchard".to_owned()).unwrap(),
        );
        let report_in = |session: HostSession| Report {
            session,
            ..Report::idle()
        };
        let reports = BTreeMap::from([
            (id("first"), report_in(session("orchard"))),
            (id("second"), report_in(session("orchard"))),
            (id("gus/third"), report_in(on_gus.clone())),
        ]);

        assert_eq!(
            done_sessions(&[id("first"), id("second")], &reports),
            [session("orchard")]
        );
        assert_eq!(
            done_sessions(&[id("first"), id("gus/third")], &reports),
            [session("orchard"), on_gus]
        );
    }

    #[test]
    fn a_done_agent_with_no_report_has_no_session() {
        let id = |stem: &str| SessionId::parse(stem).unwrap();
        let reports = BTreeMap::from([(
            id("first"),
            Report {
                session: session("orchard"),
                ..Report::idle()
            },
        )]);

        assert_eq!(
            done_sessions(&[id("gone"), id("first")], &reports),
            [session("orchard")]
        );
        assert_eq!(done_sessions(&[id("gone")], &reports), []);
    }
}
