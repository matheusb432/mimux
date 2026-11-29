//! What keeps a machine from going to sleep: its own agents working, or input typed into one of
//! its terminals within the time its desktop waits before idle-suspending it.

use std::time::Duration;

use crate::agents::AgentsWorking;

/// How long a machine's desktop waits without input at the machine's own keyboard and mouse
/// before it suspends the machine; never zero, which desktops use to mean they never do.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct IdleSuspendDelay(Duration);

impl IdleSuspendDelay {
    /// `None` for a zero delay.
    #[must_use]
    pub const fn new(delay: Duration) -> Option<Self> {
        if delay.is_zero() {
            None
        } else {
            Some(Self(delay))
        }
    }

    #[must_use]
    pub const fn get(self) -> Duration {
        self.0
    }
}

/// What holds a machine's sleep off now, as the machine tells it; empty when nothing does.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SleepHolds {
    /// The machine's own agents that work, while their work holds every sleep off.
    pub agents_working: Option<AgentsWorking>,
    /// While input typed into one of the machine's terminals holds its idle suspend off: when that
    /// hold ends unless more input arrives.
    pub terminal_in_use_until: Option<jiff::Timestamp>,
}

impl SleepHolds {
    /// Whether nothing holds the machine's sleep off.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.agents_working.is_none() && self.terminal_in_use_until.is_none()
    }
}
