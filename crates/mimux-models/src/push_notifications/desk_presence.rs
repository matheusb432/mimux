//! Whether the owner sits at a desk, which a desktop window on the server's machine reports so
//! the server can hold attention pushes while the desktop alerts the owner. [Terminal
//! notifications](../../../../docs/terminal-notifications.md#desk-first) own the rule.

use std::time::Duration;

/// How long one report holds without another, so a reporter that stops cannot silence the phone.
pub const DESK_PRESENCE_EXPIRY: Duration = Duration::from_secs(90);
/// How often a reporter repeats a presence that did not change.
pub const DESK_PRESENCE_REPORT_INTERVAL: Duration = Duration::from_secs(30);

// A reporter's repeat arrives before its last report expires, even when one repeat is lost.
const _: () = assert!(DESK_PRESENCE_REPORT_INTERVAL.as_secs() * 2 < DESK_PRESENCE_EXPIRY.as_secs());

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum DeskPresence {
    /// The screen is unlocked and the session is not idle.
    Active,
    /// The screen is locked or the session went idle.
    Away,
}

impl DeskPresence {
    #[must_use]
    pub const fn from_desk(screen_locked: bool, session_idle: bool) -> Self {
        if screen_locked || session_idle {
            Self::Away
        } else {
            Self::Active
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_unlocked_session_that_is_not_idle_is_active() {
        assert_eq!(DeskPresence::from_desk(false, false), DeskPresence::Active);
        assert_eq!(DeskPresence::from_desk(true, false), DeskPresence::Away);
        assert_eq!(DeskPresence::from_desk(false, true), DeskPresence::Away);
        assert_eq!(DeskPresence::from_desk(true, true), DeskPresence::Away);
    }
}
