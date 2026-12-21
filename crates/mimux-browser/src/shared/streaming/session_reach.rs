//! Whether this page's stream sessions reach the box the app calls.

/// What opening sessions to the box proved so far.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum SessionReach {
    /// This page cannot open sessions to any box.
    Unsupported,
    /// No session opened, and the box did not answer the last request for one.
    #[default]
    Unanswered,
    /// The box answered the last request for a session, but none ever opened.
    Blocked,
    /// A session opened, so a later failure lost a connection that worked.
    Opened,
}

impl SessionReach {
    pub(super) const fn record_opened(&mut self) {
        *self = Self::Opened;
    }

    /// Notes that the box answered a request for a session, which has yet to open.
    pub(super) const fn record_answered(&mut self) {
        if !matches!(self, Self::Opened) {
            *self = Self::Blocked;
        }
    }

    /// Notes an attempt that failed without the box's answer.
    pub(super) const fn record_unanswered(&mut self) {
        if !matches!(self, Self::Opened) {
            *self = Self::Unanswered;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SessionReach;

    #[test]
    fn only_a_box_that_answers_without_ever_opening_a_session_is_blocked() {
        let mut reach = SessionReach::default();
        reach.record_unanswered();
        assert_eq!(reach, SessionReach::Unanswered);
        reach.record_answered();
        assert_eq!(reach, SessionReach::Blocked);
        reach.record_unanswered();
        assert_eq!(reach, SessionReach::Unanswered);

        reach.record_opened();
        reach.record_answered();
        reach.record_unanswered();
        assert_eq!(reach, SessionReach::Opened);
    }
}
