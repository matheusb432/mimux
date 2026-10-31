//! What a click on Clawd does, decided from the sessions alone: it opens the only session waiting
//! on the user in mimux-gui, shows the card of them while several wait, and otherwise opens the
//! sessions dashboard while a session is done or a prompt cache is cooling.

use mimux_models::HostSession;

use crate::{director::CacheAlert, server_link::sessions::WaitingSession};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ClickOutcome {
    OpenSession(HostSession),
    ShowCard,
    OpenDashboard,
    Nothing,
}

pub(super) fn click_outcome(
    waiting: &[WaitingSession],
    done_session_count: usize,
    cache_alert: CacheAlert,
) -> ClickOutcome {
    match waiting {
        [only] => ClickOutcome::OpenSession(only.session.clone()),
        [_, _, ..] => ClickOutcome::ShowCard,
        [] if done_session_count > 0 || cache_alert == CacheAlert::Cooling => {
            ClickOutcome::OpenDashboard
        }
        [] => ClickOutcome::Nothing,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use mimux_models::{SessionName, agents::AgentTime};

    use super::*;

    fn waiting(names: &[&str]) -> Vec<WaitingSession> {
        names
            .iter()
            .map(|name| WaitingSession {
                session: HostSession::local(SessionName::try_new((*name).to_owned()).unwrap()),
                waiting_since: AgentTime::from_unix_micros(0),
            })
            .collect()
    }

    #[test]
    fn a_click_opens_the_only_waiting_session_before_anything_else() {
        assert_eq!(
            click_outcome(&waiting(&["orchard"]), 1, CacheAlert::Cooling),
            ClickOutcome::OpenSession(waiting(&["orchard"])[0].session.clone())
        );
    }

    #[test]
    fn a_click_shows_the_card_while_several_sessions_wait_even_with_a_session_done() {
        assert_eq!(
            click_outcome(&waiting(&["orchard", "shed"]), 1, CacheAlert::Cooling),
            ClickOutcome::ShowCard
        );
    }

    #[test]
    fn with_nothing_waiting_a_click_opens_the_dashboard_for_a_done_session_or_a_cooling_cache() {
        assert_eq!(
            click_outcome(&[], 1, CacheAlert::Quiet),
            ClickOutcome::OpenDashboard
        );
        assert_eq!(
            click_outcome(&[], 0, CacheAlert::Cooling),
            ClickOutcome::OpenDashboard
        );
        assert_eq!(
            click_outcome(&[], 0, CacheAlert::Quiet),
            ClickOutcome::Nothing
        );
    }
}
