//! What keeps a machine from going to sleep: its own agents working, or input typed into one of
//! its terminals within the time its desktop waits before idle-suspending it.

use std::time::Duration;

use crate::agents::AgentsWorking;

/// How long a hold outlives the last terminal input on a desktop that counts its idle-suspend delay
/// again from a hold's end, so a pause in typing keeps one hold rather than taking and dropping one
/// between keystrokes.
pub const TERMINAL_HOLD_AFTER_INPUT_MAX: Duration = Duration::from_mins(1);

/// How many of a watcher's check intervals a hold spans, so two checks in a row see it and one
/// that runs late or fails still leaves another that does.
const HOLD_SEEN_CHECK_INTERVALS: u32 = 3;

/// How a machine's desktop idle-suspends it: after how long, counted from when.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IdleSuspend {
    pub delay: IdleSuspendDelay,
    pub count_start: IdleSuspendCountStart,
}

impl IdleSuspend {
    /// How long a hold on the desktop's idle suspend lasts after the last terminal input: long
    /// enough to span a pause in typing on a desktop whose delay runs again from the hold's end,
    /// long enough for a watcher's checks to see it on one that counts from the last check that
    /// did, and the whole delay on one that counts only from local input.
    #[must_use]
    pub fn hold_after_input(self) -> Duration {
        match self.count_start {
            IdleSuspendCountStart::LocalInputOrHoldEnd => {
                self.delay.get().min(TERMINAL_HOLD_AFTER_INPUT_MAX)
            }
            IdleSuspendCountStart::HoldSeenOrLocalInput { check_interval } => {
                check_interval.saturating_mul(HOLD_SEEN_CHECK_INTERVALS)
            }
            IdleSuspendCountStart::LocalInput => self.delay.get(),
        }
    }

    /// How long after the last terminal input the desktop may idle-suspend the machine at the
    /// earliest.
    #[must_use]
    pub fn awake_after_input_min(self) -> Duration {
        match self.count_start {
            IdleSuspendCountStart::LocalInputOrHoldEnd => {
                self.hold_after_input().saturating_add(self.delay.get())
            }
            // The last check that saw the hold may have run up to one interval before it ended.
            IdleSuspendCountStart::HoldSeenOrLocalInput { check_interval } => self
                .hold_after_input()
                .saturating_add(self.delay.get())
                .saturating_sub(check_interval),
            IdleSuspendCountStart::LocalInput => self.delay.get(),
        }
    }
}

/// What a desktop counts its idle-suspend delay from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IdleSuspendCountStart {
    /// The later of the last input at the machine's own keyboard and mouse and the end of a hold
    /// on its idle suspend, as on GNOME, whose compositor restarts its idle time whenever the
    /// session's inhibitors change while none holds idleness off.
    LocalInputOrHoldEnd,
    /// The later of the last input at the machine's own keyboard and mouse and the last of a
    /// watcher's checks, about `check_interval` apart, that found a sleep block, as with a service
    /// that suspends the machine while its login screen sits idle.
    HoldSeenOrLocalInput { check_interval: Duration },
    /// The last input at the machine's own keyboard and mouse alone, as with hypridle.
    LocalInput,
}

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
    /// While input typed into one of the machine's terminals keeps it awake: when its desktop may
    /// idle-suspend it at the earliest unless more input arrives.
    pub terminal_in_use_until: Option<jiff::Timestamp>,
}

impl SleepHolds {
    /// Whether nothing holds the machine's sleep off.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.agents_working.is_none() && self.terminal_in_use_until.is_none()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup")]
mod tests {
    use super::*;

    fn idle_suspend(delay: Duration, count_start: IdleSuspendCountStart) -> IdleSuspend {
        IdleSuspend {
            delay: IdleSuspendDelay::new(delay).unwrap(),
            count_start,
        }
    }

    #[test]
    fn a_desktop_that_counts_from_the_holds_end_is_held_briefly_and_sleeps_its_delay_after() {
        let gnome = idle_suspend(
            Duration::from_mins(45),
            IdleSuspendCountStart::LocalInputOrHoldEnd,
        );
        assert_eq!(gnome.hold_after_input(), TERMINAL_HOLD_AFTER_INPUT_MAX);
        assert_eq!(
            gnome.awake_after_input_min(),
            Duration::from_mins(45) + TERMINAL_HOLD_AFTER_INPUT_MAX
        );

        let short = idle_suspend(
            Duration::from_secs(20),
            IdleSuspendCountStart::LocalInputOrHoldEnd,
        );
        assert_eq!(short.hold_after_input(), Duration::from_secs(20));
        assert_eq!(short.awake_after_input_min(), Duration::from_secs(40));
    }

    #[test]
    fn a_desktop_that_counts_from_local_input_alone_is_held_for_its_whole_delay() {
        let hypridle = idle_suspend(Duration::from_mins(30), IdleSuspendCountStart::LocalInput);
        assert_eq!(hypridle.hold_after_input(), Duration::from_mins(30));
        assert_eq!(hypridle.awake_after_input_min(), Duration::from_mins(30));
    }

    #[test]
    fn a_watcher_that_counts_from_the_last_check_that_saw_a_hold_is_held_across_its_checks() {
        let login_screen = idle_suspend(
            Duration::from_mins(45),
            IdleSuspendCountStart::HoldSeenOrLocalInput {
                check_interval: Duration::from_mins(1),
            },
        );
        assert_eq!(
            login_screen.hold_after_input(),
            Duration::from_mins(3),
            "two checks in a row see the hold"
        );
        assert_eq!(
            login_screen.awake_after_input_min(),
            Duration::from_mins(47),
            "the last check that saw the hold may come a check interval before it ends"
        );
    }
}
