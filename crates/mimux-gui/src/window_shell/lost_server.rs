//! What a window shows while it cannot reach its Mimux server, after the MUX-0303 status panel
//! pick: the header's notice and the panel over the content area.

use std::time::Instant;

use mimux_models::RemoteHost;

use super::WindowShell;
use crate::server_link::ServerReach;

/// The header's subtitle while the server is lost.
pub const SERVER_UNREACHABLE: &str = "Server unreachable";

/// The panel over the content area while the window cannot reach its server.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LostServerView {
    /// The transport or gRPC error, behind the panel's Details link.
    pub cause: String,
    /// When the window tries the server again.
    pub retry_at: Instant,
    /// Says the window reconnects on its own and where its sessions keep running.
    pub explanation: String,
}

impl LostServerView {
    /// `None` while the window reaches its server. `machines` are where the window's tabs run, in
    /// tab order, `None` for this machine, which `local_host` names.
    #[must_use]
    pub fn new<'a>(
        reach: &ServerReach,
        local_host: &str,
        machines: impl IntoIterator<Item = Option<&'a RemoteHost>>,
    ) -> Option<Self> {
        let ServerReach::Lost { cause, retry_at } = reach else {
            return None;
        };
        let mut names: Vec<&str> = Vec::new();
        for machine in machines {
            let name = machine.map_or(local_host, |host| host.as_ref());
            if !names.contains(&name) {
                names.push(name);
            }
        }
        Some(Self {
            cause: cause.clone(),
            retry_at: *retry_at,
            explanation: format!(
                "This window reconnects as soon as the server answers. {}",
                sessions_sentence(&names)
            ),
        })
    }
}

/// `retrying in 4 s` until `retry_at`, rounding up, then `retrying…` while the attempt runs.
#[must_use]
pub fn retry_countdown(retry_at: Instant, now: Instant) -> String {
    let remaining = retry_at.saturating_duration_since(now);
    if remaining.is_zero() {
        return "retrying…".to_owned();
    }
    let seconds = remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0);
    format!("retrying in {seconds} s")
}

/// Such as `Your sessions on tower and laptop keep running.`
fn sessions_sentence(machines: &[&str]) -> String {
    let place = match machines {
        [] => return "Your sessions keep running.".to_owned(),
        [only] => (*only).to_owned(),
        [first, second] => format!("{first} and {second}"),
        [leading @ .., last] => format!("{}, and {last}", leading.join(", ")),
    };
    format!("Your sessions on {place} keep running.")
}

impl WindowShell {
    /// The panel the window shows while it cannot reach its server; `local_host` names this
    /// machine.
    #[must_use]
    pub fn lost_server(&self, local_host: &str) -> Option<LostServerView> {
        LostServerView::new(
            &self.server_reach,
            local_host,
            self.tabs.sessions().iter().map(|tab| tab.session().host()),
        )
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

    use std::time::Duration;

    use super::*;
    use crate::test_fixtures::host;

    fn lost(retry_at: Instant) -> ServerReach {
        ServerReach::Lost {
            cause: "transport error: tcp connect error: Connection refused (os error 111)"
                .to_owned(),
            retry_at,
        }
    }

    #[test]
    fn a_reached_server_shows_no_panel() {
        assert_eq!(
            LostServerView::new(&ServerReach::Reached, "tower", [None]),
            None
        );
    }

    #[test]
    fn the_panel_keeps_the_raw_cause_for_details() {
        let now = Instant::now();
        let view = LostServerView::new(&lost(now), "tower", []).unwrap();
        assert_eq!(
            view.cause,
            "transport error: tcp connect error: Connection refused (os error 111)"
        );
        assert_eq!(view.retry_at, now);
    }

    #[test]
    fn the_explanation_names_each_machine_with_tabs_once_in_tab_order() {
        let laptop = host("laptop");
        let studio = host("studio");
        let explain = |machines: Vec<Option<&RemoteHost>>| {
            LostServerView::new(&lost(Instant::now()), "tower", machines)
                .unwrap()
                .explanation
        };
        let reconnects = "This window reconnects as soon as the server answers.";
        assert_eq!(
            explain(vec![]),
            format!("{reconnects} Your sessions keep running.")
        );
        assert_eq!(
            explain(vec![None, None]),
            format!("{reconnects} Your sessions on tower keep running.")
        );
        assert_eq!(
            explain(vec![None, Some(&laptop), None, Some(&laptop)]),
            format!("{reconnects} Your sessions on tower and laptop keep running.")
        );
        assert_eq!(
            explain(vec![Some(&studio), None, Some(&laptop)]),
            format!("{reconnects} Your sessions on studio, tower, and laptop keep running.")
        );
    }

    #[test]
    fn the_countdown_rounds_up_to_whole_seconds_until_the_attempt() {
        let now = Instant::now();
        let countdown =
            |remaining_ms| retry_countdown(now + Duration::from_millis(remaining_ms), now);
        assert_eq!(countdown(4_000), "retrying in 4 s");
        assert_eq!(countdown(3_200), "retrying in 4 s");
        assert_eq!(countdown(1), "retrying in 1 s");
        assert_eq!(countdown(0), "retrying…");
        assert_eq!(
            retry_countdown(now, now + Duration::from_secs(2)),
            "retrying…"
        );
    }
}
