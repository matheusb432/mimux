//! What a window shows while it cannot reach its Mimux server, or the server refused it: the
//! header's notice and the panel over the content area.

use std::time::Instant;

use mimux_models::RemoteHost;

use super::WindowShell;
use crate::server_link::ServerReach;

/// The header's subtitle while the server is lost.
pub const SERVER_UNREACHABLE: &str = "Server unreachable";
/// The header's subtitle while the server refuses the window.
pub const SERVER_REFUSED: &str = "Server refused the window";
/// The panel's title while the server does not answer.
pub const LOST_SERVER_TITLE: &str = "Lost the Mimux server";
/// The panel's title in a window that opens before the server ever answered it.
pub const SERVER_STOPPED_TITLE: &str = "The Mimux server isn't running";
const REFUSED_SERVER_TITLE: &str = "The Mimux server refused this window";

/// The panel over the content area while the window cannot reach its server or the server
/// refused it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LostServerView {
    pub title: &'static str,
    /// The transport or gRPC error, behind the panel's Details link.
    pub cause: String,
    /// When the window tries the server again; `None` once the server refused the window, which
    /// then tries again only on Retry now.
    pub retry_at: Option<Instant>,
    /// Says whether the window reconnects on its own, why the server refused it, and where its
    /// sessions keep running.
    pub explanation: String,
    /// The panel offers a local shell meanwhile.
    pub local_shell: bool,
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
        let mut names: Vec<&str> = Vec::new();
        for machine in machines {
            let name = machine.map_or(local_host, |host| host.as_ref());
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let sessions = sessions_sentence(&names);
        match reach {
            ServerReach::Reached => None,
            ServerReach::Lost { cause, retry_at } => Some(Self {
                title: LOST_SERVER_TITLE,
                cause: cause.clone(),
                retry_at: Some(*retry_at),
                explanation: format!(
                    "This window reconnects as soon as the server answers. {sessions}"
                ),
                local_shell: false,
            }),
            ServerReach::Refused { reason, cause } => Some(Self {
                title: REFUSED_SERVER_TITLE,
                cause: cause.clone(),
                retry_at: None,
                explanation: format!(
                    "It answered but refused: {}. This window tries again when you choose Retry now. {sessions}",
                    reason.trim_end_matches('.')
                ),
                local_shell: false,
            }),
        }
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
    /// The panel the window shows while it cannot reach its server, which steps aside while a
    /// local shell tab shows; `local_host` names this machine.
    #[must_use]
    pub fn lost_server(&self, local_host: &str) -> Option<LostServerView> {
        if self.shows_local_shell() {
            return None;
        }
        let view = LostServerView::new(
            &self.server_reach,
            local_host,
            self.tabs.sessions().iter().map(|tab| tab.session().host()),
        )?;
        Some(LostServerView {
            local_shell: self.launcher.local_shell.is_some(),
            ..view
        })
    }

    /// Whether the window cannot use its server, which does not answer or refused the window,
    /// whether or not the lost-server panel shows.
    #[must_use]
    pub fn server_lost(&self) -> bool {
        self.server_reach != ServerReach::Reached
    }

    /// What the header says while the window cannot use its server.
    #[must_use]
    pub const fn server_notice(&self) -> Option<&'static str> {
        match self.server_reach {
            ServerReach::Reached => None,
            ServerReach::Lost { .. } => Some(SERVER_UNREACHABLE),
            ServerReach::Refused { .. } => Some(SERVER_REFUSED),
        }
    }

    /// Whether the lost-server panel covers the shown tab.
    pub(super) fn lost_server_covers(&self) -> bool {
        self.server_lost() && !self.shows_local_shell()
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
        assert_eq!(view.retry_at, Some(now));
        assert_eq!(view.title, "Lost the Mimux server");
    }

    #[test]
    fn a_refusing_server_names_why_and_waits_for_retry_now() {
        let refused = ServerReach::Refused {
            reason: "the desktop requires the server's tmux or herdr-core terminal lifecycle"
                .to_owned(),
            cause: "starting the appearance editor: the desktop requires the server's tmux or \
                    herdr-core terminal lifecycle"
                .to_owned(),
        };
        let view = LostServerView::new(&refused, "tower", [None]).unwrap();
        assert_eq!(view.title, "The Mimux server refused this window");
        assert_eq!(view.retry_at, None);
        assert_eq!(
            view.explanation,
            "It answered but refused: the desktop requires the server's tmux or herdr-core \
             terminal lifecycle. This window tries again when you choose Retry now. Your \
             sessions on tower keep running."
        );
        assert!(view.cause.starts_with("starting the appearance editor: "));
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
