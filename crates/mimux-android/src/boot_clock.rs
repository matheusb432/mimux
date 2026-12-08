//! The phone's boot clock, which counts the time since it booted, sleep included. The monotonic
//! clock behind `Instant` stops while the phone suspends, as it does between a page's reads with
//! the screen off, so a wake's progress and the pauses between reads follow this clock instead.

use std::{ops::Add, time::Duration};

/// A moment on the boot clock.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct BootInstant(Duration);

impl BootInstant {
    #[must_use]
    pub fn now() -> Self {
        let since_boot = rustix::time::clock_gettime(rustix::time::ClockId::Boottime);
        // The kernel keeps the clock at or above zero, with fewer nanoseconds than a second.
        Self(Duration::try_from(since_boot).unwrap_or_default())
    }

    /// How long after `earlier` this is, or zero when it is not after it.
    #[must_use]
    pub fn saturating_duration_since(self, earlier: Self) -> Duration {
        self.0.saturating_sub(earlier.0)
    }
}

impl Add<Duration> for BootInstant {
    type Output = Self;

    fn add(self, duration: Duration) -> Self {
        Self(self.0.saturating_add(duration))
    }
}
