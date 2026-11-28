//! Spaces repeated attempts at another host: a steady wait while they succeed, and a doubling one
//! up to a cap while they fail.

use std::time::Duration;

/// Doubles a wait after each failed attempt, up to a cap, and returns to its initial wait after a
/// success.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RetryDelay {
    initial: Duration,
    max: Duration,
    next: Duration,
}

impl RetryDelay {
    pub(crate) const fn new(initial: Duration, max: Duration) -> Self {
        Self {
            initial,
            max,
            next: initial,
        }
    }

    /// Starts again from the initial wait, as when a sign of life suggests the next attempt may
    /// succeed.
    pub(crate) const fn reset(&mut self) {
        self.next = self.initial;
    }

    /// How long to wait after an attempt.
    pub(crate) fn after(&mut self, succeeded: bool) -> Duration {
        if succeeded {
            self.next = self.initial;
            return self.initial;
        }
        let delay = self.next;
        self.next = self.next.saturating_mul(2).min(self.max);
        delay
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_back_off_until_a_success_and_stop_growing_at_their_cap() {
        let seconds = Duration::from_secs;
        let mut delays = RetryDelay::new(seconds(2), seconds(10));
        let waits: Vec<_> = [false, false, false, false, true, false, true, true]
            .into_iter()
            .map(|succeeded| delays.after(succeeded).as_secs())
            .collect();
        assert_eq!(waits, [2, 4, 8, 10, 2, 2, 2, 2]);
    }

    #[test]
    fn a_reset_starts_the_backoff_again_from_its_initial_wait() {
        let seconds = Duration::from_secs;
        let mut delays = RetryDelay::new(seconds(2), seconds(10));
        for _ in 0..4 {
            delays.after(false);
        }
        delays.reset();
        let waits: Vec<_> = [false, false]
            .into_iter()
            .map(|succeeded| delays.after(succeeded).as_secs())
            .collect();
        assert_eq!(waits, [2, 4]);
    }
}
