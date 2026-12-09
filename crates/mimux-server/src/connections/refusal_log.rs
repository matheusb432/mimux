//! A bound on the log lines that refusals any client can cause write, such as of an unknown app
//! grant or a stream session without a ticket.

use std::time::Duration;

// Its callers read Tokio's clock, so a test that pauses time also holds the window.
use tokio::time::Instant;

const REFUSAL_LOG_WINDOW: Duration = Duration::from_mins(1);
const REFUSALS_LOGGED_PER_WINDOW_MAX: u32 = 10;

/// Bounds the log lines of one kind of refusal: the first few in each minute are logged, and the
/// others counted.
#[derive(Debug, Default)]
pub(crate) struct RefusalLog {
    window_started_at: Option<Instant>,
    logged_in_window: u32,
    unlogged: u64,
}

impl RefusalLog {
    /// Notes a refusal at `now`: `Some` with how many refusals went unlogged since the last
    /// logged one when this one is to be logged, or `None` once the window's lines are spent.
    pub(crate) fn admit(&mut self, now: Instant) -> Option<u64> {
        if self.window_started_at.is_none_or(|started_at| {
            now.saturating_duration_since(started_at) >= REFUSAL_LOG_WINDOW
        }) {
            self.window_started_at = Some(now);
            self.logged_in_window = 0;
        }
        if self.logged_in_window >= REFUSALS_LOGGED_PER_WINDOW_MAX {
            self.unlogged = self.unlogged.saturating_add(1);
            return None;
        }
        self.logged_in_window += 1;
        Some(std::mem::take(&mut self.unlogged))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_are_logged_a_few_a_minute_and_the_rest_counted() {
        let start = Instant::now();
        let mut log = RefusalLog::default();
        let admitted: Vec<_> = (0..REFUSALS_LOGGED_PER_WINDOW_MAX + 5)
            .map(|_| log.admit(start))
            .collect();
        let logged = usize::try_from(REFUSALS_LOGGED_PER_WINDOW_MAX).unwrap();
        assert!(
            admitted[..logged]
                .iter()
                .all(|admitted| *admitted == Some(0))
        );
        assert!(admitted[logged..].iter().all(Option::is_none));
        assert_eq!(
            log.admit(start + REFUSAL_LOG_WINDOW - Duration::from_secs(1)),
            None
        );
        assert_eq!(
            log.admit(start + REFUSAL_LOG_WINDOW),
            Some(6),
            "the first logged in a new window counts those that went unlogged"
        );
        assert_eq!(log.admit(start + REFUSAL_LOG_WINDOW), Some(0));
    }
}
