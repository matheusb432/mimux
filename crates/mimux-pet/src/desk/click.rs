//! What a click on Clawd does, decided from the sessions alone: it opens the only session waiting
//! on the user in mimux-gui and shows the card of them while several wait. While none waits, it
//! opens the only done session in mimux-gui, or else opens the sessions dashboard while several
//! sessions are done or a prompt cache is cooling.

use std::collections::{BTreeMap, HashSet};

use mimux_models::HostSession;

use crate::{
    director::CacheAlert,
    report::{Report, SessionId},
    server_link::sessions::WaitingSession,
};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ClickOutcome {
    OpenSession(HostSession),
    /// Opens the only done session, which acknowledges it once the launch begins.
    OpenDoneSession(HostSession),
    ShowCard,
    OpenDashboard,
    Nothing,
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
    cache_alert: CacheAlert,
) -> ClickOutcome {
    match (waiting, done_sessions) {
        ([only], _) => ClickOutcome::OpenSession(only.session.clone()),
        ([_, _, ..], _) => ClickOutcome::ShowCard,
        ([], [only]) => ClickOutcome::OpenDoneSession(only.clone()),
        ([], [_, _, ..]) => ClickOutcome::OpenDashboard,
        ([], []) if cache_alert == CacheAlert::Cooling => ClickOutcome::OpenDashboard,
        ([], []) => ClickOutcome::Nothing,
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
    fn a_click_opens_the_only_waiting_session_before_anything_else() {
        assert_eq!(
            click_outcome(
                &waiting(&["orchard"]),
                &[session("shed")],
                CacheAlert::Cooling
            ),
            ClickOutcome::OpenSession(session("orchard"))
        );
    }

    #[test]
    fn a_click_shows_the_card_while_several_sessions_wait_even_with_a_session_done() {
        assert_eq!(
            click_outcome(
                &waiting(&["orchard", "shed"]),
                &[session("barn")],
                CacheAlert::Cooling
            ),
            ClickOutcome::ShowCard
        );
    }

    #[test]
    fn with_nothing_waiting_a_click_opens_the_only_done_session_even_with_a_cooling_cache() {
        for cache_alert in [CacheAlert::Quiet, CacheAlert::Cooling] {
            assert_eq!(
                click_outcome(&[], &[session("orchard")], cache_alert),
                ClickOutcome::OpenDoneSession(session("orchard"))
            );
        }
    }

    #[test]
    fn with_nothing_waiting_a_click_opens_the_dashboard_for_several_done_or_a_cooling_cache() {
        assert_eq!(
            click_outcome(
                &[],
                &[session("orchard"), session("shed")],
                CacheAlert::Quiet
            ),
            ClickOutcome::OpenDashboard
        );
        assert_eq!(
            click_outcome(&[], &[], CacheAlert::Cooling),
            ClickOutcome::OpenDashboard
        );
        assert_eq!(
            click_outcome(&[], &[], CacheAlert::Quiet),
            ClickOutcome::Nothing
        );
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
