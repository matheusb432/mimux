//! How many wakes the relay takes in a minute, whatever computer they name, so that requests
//! repeated in a loop send a bounded number of packets.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// How many wake requests the relay takes in any [`WAKE_REQUEST_WINDOW`].
pub const WAKE_REQUESTS_MAX: usize = 6;
pub const WAKE_REQUEST_WINDOW: Duration = Duration::from_secs(60);

/// The wake requests taken within the last window, oldest first.
#[derive(Debug, Default)]
pub struct WakeRequestLimit {
    taken_at: VecDeque<Instant>,
}

impl WakeRequestLimit {
    /// Takes a request at `now`, or says how long until the limit takes one again.
    pub fn take(&mut self, now: Instant) -> Result<(), Duration> {
        while self
            .taken_at
            .front()
            .is_some_and(|taken| now.saturating_duration_since(*taken) >= WAKE_REQUEST_WINDOW)
        {
            self.taken_at.pop_front();
        }
        if let Some(oldest) = self.taken_at.front()
            && self.taken_at.len() >= WAKE_REQUESTS_MAX
        {
            return Err(WAKE_REQUEST_WINDOW.saturating_sub(now.saturating_duration_since(*oldest)));
        }
        self.taken_at.push_back(now);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{WAKE_REQUEST_WINDOW, WAKE_REQUESTS_MAX, WakeRequestLimit};

    #[test]
    fn the_limit_takes_a_handful_a_minute_and_says_when_it_takes_more() {
        let start = Instant::now();
        let mut limit = WakeRequestLimit::default();
        for second in 0..WAKE_REQUESTS_MAX {
            let at = start + Duration::from_secs(u64::try_from(second).unwrap());
            assert_eq!(limit.take(at), Ok(()), "request {second}");
        }
        let full = start + Duration::from_secs(10);
        assert_eq!(
            limit.take(full),
            Err(WAKE_REQUEST_WINDOW.saturating_sub(Duration::from_secs(10)))
        );
        assert_eq!(
            limit.take(start + WAKE_REQUEST_WINDOW),
            Ok(()),
            "the oldest left the window"
        );
        assert!(limit.take(start + WAKE_REQUEST_WINDOW).is_err());
    }
}
