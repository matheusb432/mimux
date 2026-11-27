//! Decides when following the shown projects' statuses starts again after it ended on its own.

use std::time::Duration;

use tokio::time::Instant;

const STATUS_RETRY_DELAY_MIN: Duration = Duration::from_secs(1);
const STATUS_RETRY_DELAY_MAX: Duration = Duration::from_secs(30);

/// Retries following statuses with a delay that doubles from `STATUS_RETRY_DELAY_MIN` to
/// `STATUS_RETRY_DELAY_MAX` while each follow ends quickly, as while the server restarts, and
/// starts from the shortest delay again after a follow that lasted the longest delay.
pub(super) struct StatusRetry {
    delay_next: Duration,
    followed_at: Option<Instant>,
    due: Option<Instant>,
}

impl StatusRetry {
    pub const fn new() -> Self {
        Self {
            delay_next: STATUS_RETRY_DELAY_MIN,
            followed_at: None,
            due: None,
        }
    }

    /// When the pending retry is due, if one is.
    pub const fn deadline(&self) -> Option<Instant> {
        self.due
    }

    /// Records that following started, which replaces a pending retry.
    pub const fn followed(&mut self, now: Instant) {
        self.followed_at = Some(now);
        self.due = None;
    }

    /// Schedules a retry once following ended on its own.
    pub fn ended(&mut self, now: Instant) {
        let lasted_long = self
            .followed_at
            .take()
            .is_some_and(|followed_at| now.duration_since(followed_at) >= STATUS_RETRY_DELAY_MAX);
        if lasted_long {
            self.delay_next = STATUS_RETRY_DELAY_MIN;
        }
        self.due = Some(now + self.delay_next);
        self.delay_next = (self.delay_next * 2).min(STATUS_RETRY_DELAY_MAX);
    }

    /// Drops the pending retry, as when the statuses are no longer shown.
    pub const fn stopped(&mut self) {
        self.followed_at = None;
        self.due = None;
    }

    /// Clears the retry that came due.
    pub const fn fired(&mut self) {
        self.due = None;
    }
}

/// Completes when the retry at `deadline` is due, and never without one.
pub(super) async fn status_retry_due(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn delays_after_quick_ends(retry: &mut StatusRetry, start: Instant, ends: usize) -> Vec<u64> {
        let mut now = start;
        (0..ends)
            .map(|_| {
                retry.followed(now);
                retry.ended(now);
                let due = retry.deadline().unwrap();
                let delay = due.duration_since(now).as_secs();
                now = due;
                delay
            })
            .collect()
    }

    #[test]
    fn quick_ends_double_the_delay_up_to_the_longest() {
        let mut retry = StatusRetry::new();
        let delays = delays_after_quick_ends(&mut retry, Instant::now(), 7);
        assert_eq!(delays, [1, 2, 4, 8, 16, 30, 30]);
    }

    #[test]
    fn a_long_follow_starts_again_from_the_shortest_delay() {
        let mut retry = StatusRetry::new();
        let start = Instant::now();
        delays_after_quick_ends(&mut retry, start, 4);
        let followed_at = start + Duration::from_secs(60);
        retry.followed(followed_at);
        let ended_at = followed_at + STATUS_RETRY_DELAY_MAX;
        retry.ended(ended_at);
        assert_eq!(retry.deadline(), Some(ended_at + STATUS_RETRY_DELAY_MIN));
    }

    #[test]
    fn following_or_stopping_drops_the_pending_retry() {
        let mut retry = StatusRetry::new();
        let now = Instant::now();
        retry.ended(now);
        retry.followed(now);
        assert_eq!(retry.deadline(), None);

        retry.ended(now);
        retry.stopped();
        assert_eq!(retry.deadline(), None);
    }
}
