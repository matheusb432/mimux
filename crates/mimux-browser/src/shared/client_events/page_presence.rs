//! Where the page was when what it records happened. A frozen page hears of its dead sessions only
//! once it runs again, and the browser can then already show the document before the page is told
//! of its return.

use mimux_models::connections::client_event::{
    ClientEventKind, PageVisibility, RETURN_LOSS_WINDOW,
};
use mimux_transport::Millis;

/// What the page last recorded about its own visibility.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum PagePresence {
    #[default]
    NeverHidden,
    Hidden,
    Returned {
        at: Millis,
    },
}

impl PagePresence {
    /// What it is as the page records `kind` at `now`, while the document reads `document`. A
    /// hidden page whose document reads visible returned, even when nothing told it so.
    pub(super) const fn after(
        self,
        kind: &ClientEventKind,
        document: PageVisibility,
        now: Millis,
    ) -> Self {
        match (kind, self, document) {
            (ClientEventKind::PageHidden, ..) => Self::Hidden,
            (ClientEventKind::PageShown { .. }, ..)
            | (_, Self::Hidden, PageVisibility::Visible) => Self::Returned { at: now },
            _ => self,
        }
    }

    /// Where the page was when `kind`, which it records at `now`, happened: where the document is,
    /// save for a session that the page's return found dropped.
    pub(super) fn when_happened(
        self,
        kind: &ClientEventKind,
        document: PageVisibility,
        now: Millis,
    ) -> PageVisibility {
        let (Self::Returned { at }, Some(lifetime)) = (self, kind.dropped_session_lifetime())
        else {
            return document;
        };
        let since_return = u128::from(now.saturating_sub(at));
        // A session that opened after the return was dropped in use.
        if since_return < RETURN_LOSS_WINDOW.as_millis() && since_return <= lifetime.as_millis() {
            PageVisibility::Hidden
        } else {
            document
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use PageVisibility::{Hidden, Visible};
    use mimux_models::connections::client_event::{ClientEventText, LoggedSeverity, SessionClose};

    use super::*;

    const RETURN: Millis = 31_000;

    fn drops(lifetime: Duration) -> [ClientEventKind; 2] {
        [
            ClientEventKind::SessionClosed {
                lifetime,
                close: SessionClose::Lost {
                    message: ClientEventText::default(),
                },
            },
            ClientEventKind::SessionUnresponsive {
                lifetime,
                cause: None,
            },
        ]
    }

    fn hidden() -> PagePresence {
        PagePresence::default().after(&ClientEventKind::PageHidden, Hidden, 1_000)
    }

    fn returned() -> PagePresence {
        hidden().after(
            &ClientEventKind::PageShown {
                hidden_for: Duration::from_secs(30),
            },
            Visible,
            RETURN,
        )
    }

    /// Records `kind` at `now` from `presence`, returning where the page was when it happened.
    fn recorded(
        presence: PagePresence,
        kind: &ClientEventKind,
        document: PageVisibility,
        now: Millis,
    ) -> PageVisibility {
        presence
            .after(kind, document, now)
            .when_happened(kind, document, now)
    }

    #[test]
    fn a_session_found_dropped_before_the_page_recorded_its_return_was_dropped_hidden() {
        for drop in drops(Duration::from_secs(40)) {
            assert_eq!(recorded(hidden(), &drop, Visible, RETURN), Hidden);
        }
    }

    #[test]
    fn a_session_found_dropped_right_after_the_return_was_dropped_hidden() {
        for drop in drops(Duration::from_secs(40)) {
            assert_eq!(recorded(returned(), &drop, Visible, RETURN + 500), Hidden);
            assert_eq!(
                recorded(returned(), &drop, Visible, RETURN + 1_000),
                Visible,
                "it outlived the return"
            );
        }
        for drop in drops(Duration::from_millis(200)) {
            assert_eq!(
                recorded(returned(), &drop, Visible, RETURN + 500),
                Visible,
                "it opened after the return"
            );
        }
    }

    #[test]
    fn a_return_nothing_told_the_page_of_stops_hiding_drops_as_a_told_one_does() {
        let logged = ClientEventKind::Logged {
            severity: LoggedSeverity::Error,
            message: ClientEventText::default(),
            repeats: 0,
        };
        let seen = hidden().after(&logged, Visible, RETURN);
        for drop in drops(Duration::from_secs(40)) {
            assert_eq!(recorded(seen, &drop, Visible, RETURN + 500), Hidden);
            assert_eq!(recorded(seen, &drop, Visible, RETURN + 1_000), Visible);
        }
        assert_eq!(hidden().after(&logged, Hidden, RETURN), hidden());
    }

    #[test]
    fn what_is_no_dropped_session_happened_where_the_document_is() {
        let closed = ClientEventKind::SessionClosed {
            lifetime: Duration::from_secs(40),
            close: SessionClose::Clean {
                code: 0,
                reason: ClientEventText::default(),
            },
        };
        assert_eq!(
            recorded(returned(), &closed, Visible, RETURN + 500),
            Visible
        );
    }

    #[test]
    fn a_session_dropped_in_a_page_that_never_hid_reads_the_document() {
        for drop in drops(Duration::from_secs(40)) {
            for document in [Visible, Hidden] {
                assert_eq!(
                    recorded(PagePresence::default(), &drop, document, 600),
                    document
                );
            }
        }
    }
}
