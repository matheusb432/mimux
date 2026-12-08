//! When the shared stream session and each subscription retry, so failures cost one request per
//! wait rather than one per subscriber.

use mimux_transport::{Millis, limits::SESSION_OPEN_RETRY_DELAY_MAX_MS};

/// A stream that stayed open this long proved the connection healthy, so its next reopening
/// starts again from the initial delay.
pub(crate) const STREAM_HEALTHY_MS: Millis = 10_000;
const SESSION_RETRY_DELAY_INITIAL_MS: Millis = 1_000;

/// One subscription's delay before reopening its stream.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ReconnectBackoff {
    initial_ms: u32,
    max_ms: u32,
    next_ms: u32,
}

impl ReconnectBackoff {
    pub(crate) const fn new(initial_ms: u32, max_ms: u32) -> Self {
        Self {
            initial_ms,
            max_ms,
            next_ms: initial_ms,
        }
    }

    /// The delay before reopening a stream that stayed open for `open_ms`, or that failed to open
    /// when `None`. Only a healthy stream resets the delay, so a stream the server or network ends
    /// at once keeps backing off.
    pub(crate) fn delay_after(&mut self, open_ms: Option<Millis>) -> u32 {
        if open_ms.is_some_and(|open_ms| open_ms >= STREAM_HEALTHY_MS) {
            self.next_ms = self.initial_ms;
        }
        let delay_ms = self.next_ms;
        self.next_ms = self.next_ms.saturating_mul(2).min(self.max_ms);
        delay_ms
    }
}

/// When the shared session may try to open again after failing, whichever subscription asks.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct SessionOpenBackoff {
    failures: u32,
    retry_at_ms: Option<Millis>,
}

impl SessionOpenBackoff {
    /// When the session may try again, while it may not at `now_ms`.
    pub(super) fn refuses_until(&self, now_ms: Millis) -> Option<Millis> {
        self.retry_at_ms.filter(|retry_at_ms| now_ms < *retry_at_ms)
    }

    pub(super) fn record_failure(&mut self, now_ms: Millis) {
        let doublings = self.failures.min(16);
        let delay_ms = SESSION_RETRY_DELAY_INITIAL_MS
            .saturating_mul(1 << doublings)
            .min(SESSION_OPEN_RETRY_DELAY_MAX_MS);
        self.failures = self.failures.saturating_add(1);
        self.retry_at_ms = Some(now_ms.saturating_add(delay_ms));
    }

    pub(super) fn record_success(&mut self) {
        *self = Self::default();
    }

    /// Admits the next attempt at once, as after the page returns or the network comes back,
    /// while a further failure keeps the grown delay.
    pub(super) fn retry_now(&mut self) {
        self.retry_at_ms = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_stream_that_stayed_healthy_resets_its_delay() {
        let mut backoff = ReconnectBackoff::new(250, 5_000);
        assert_eq!(backoff.delay_after(None), 250);
        assert_eq!(backoff.delay_after(Some(100)), 500);
        assert_eq!(backoff.delay_after(Some(STREAM_HEALTHY_MS - 1)), 1_000);
        for _ in 0..8 {
            backoff.delay_after(None);
        }
        assert_eq!(backoff.delay_after(None), 5_000);
        assert_eq!(backoff.delay_after(Some(STREAM_HEALTHY_MS)), 250);
        assert_eq!(backoff.delay_after(None), 500);
    }

    #[test]
    fn session_failures_hold_every_subscriber_until_a_bounded_delay() {
        let mut backoff = SessionOpenBackoff::default();
        assert_eq!(backoff.refuses_until(0), None);
        backoff.record_failure(0);
        assert_eq!(backoff.refuses_until(999), Some(1_000));
        assert_eq!(backoff.refuses_until(1_000), None);
        backoff.record_failure(1_000);
        assert_eq!(backoff.refuses_until(2_999), Some(3_000));
        assert_eq!(backoff.refuses_until(3_000), None);
        for _ in 0..40 {
            backoff.record_failure(10_000);
        }
        let retry_at = 10_000 + SESSION_OPEN_RETRY_DELAY_MAX_MS;
        assert_eq!(backoff.refuses_until(retry_at - 1), Some(retry_at));
        assert_eq!(backoff.refuses_until(retry_at), None);
    }

    #[test]
    fn returning_admits_one_attempt_and_success_forgets_failures() {
        let mut backoff = SessionOpenBackoff::default();
        for _ in 0..3 {
            backoff.record_failure(0);
        }
        backoff.retry_now();
        assert_eq!(backoff.refuses_until(0), None);
        backoff.record_failure(0);
        assert_eq!(
            backoff.refuses_until(8_000 - 1),
            Some(8_000),
            "a failure after returning keeps the grown delay"
        );
        backoff.record_success();
        assert_eq!(backoff.refuses_until(0), None);
        backoff.record_failure(0);
        assert_eq!(backoff.refuses_until(SESSION_RETRY_DELAY_INITIAL_MS), None);
    }
}
