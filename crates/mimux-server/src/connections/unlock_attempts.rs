//! The passcodes each device may try on this box: a few wrong ones per window, one at a time.

use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
    time::{Duration, Instant},
};

use mimux_models::connections::PairedDeviceId;
use tokio::sync::{Mutex, OwnedMutexGuard};

/// Wrong passcodes a device may enter on this box within [`UNLOCK_ATTEMPT_WINDOW`].
const UNLOCK_ATTEMPTS_MAX: usize = 5;
const UNLOCK_ATTEMPT_WINDOW: Duration = Duration::from_mins(15);

/// Each device's recent attempts on this box, kept in memory, apart from pairing's.
#[derive(Default)]
pub(crate) struct UnlockAttempts {
    devices: Mutex<HashMap<PairedDeviceId, Arc<Mutex<AttemptWindow>>>>,
}

impl UnlockAttempts {
    /// Waits for the device's attempt in progress to end, then takes a slot for this one before
    /// its passcode is checked; over the limit, says how long until a slot frees.
    pub(crate) async fn begin(&self, device: &PairedDeviceId) -> Result<UnlockAttempt, Duration> {
        let window = Arc::clone(self.devices.lock().await.entry(device.clone()).or_default());
        let mut window = window.lock_owned().await;
        window.take(Instant::now())?;
        Ok(UnlockAttempt { window })
    }
}

/// An attempt in progress, which holds its device's window until it ends, so one passcode per
/// device is checked at a time; a wrong passcode keeps its slot.
pub(crate) struct UnlockAttempt {
    window: OwnedMutexGuard<AttemptWindow>,
}

impl UnlockAttempt {
    /// Returns the attempt's slot, as a right passcode does.
    pub(crate) fn succeeded(mut self) {
        self.window.give_back();
    }
}

/// When the attempts that count against a device were taken, oldest first.
#[derive(Default)]
struct AttemptWindow {
    attempts: VecDeque<Instant>,
}

impl AttemptWindow {
    fn take(&mut self, now: Instant) -> Result<(), Duration> {
        while self
            .attempts
            .front()
            .is_some_and(|taken| now.saturating_duration_since(*taken) >= UNLOCK_ATTEMPT_WINDOW)
        {
            self.attempts.pop_front();
        }
        if let Some(oldest) = self.attempts.front()
            && self.attempts.len() >= UNLOCK_ATTEMPTS_MAX
        {
            return Err(
                UNLOCK_ATTEMPT_WINDOW.saturating_sub(now.saturating_duration_since(*oldest))
            );
        }
        self.attempts.push_back(now);
        Ok(())
    }

    fn give_back(&mut self) {
        self.attempts.pop_back();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrong_attempts_count_until_the_window_passes_and_right_ones_do_not() {
        let start = Instant::now();
        let mut window = AttemptWindow::default();
        window.take(start).unwrap();
        window.give_back();
        for minute in 0..5 {
            window.take(start + Duration::from_mins(minute)).unwrap();
        }
        assert_eq!(
            window.take(start + Duration::from_mins(10)),
            Err(Duration::from_mins(5))
        );
        assert_eq!(window.take(start + UNLOCK_ATTEMPT_WINDOW), Ok(()));
        assert_eq!(
            window.take(start + UNLOCK_ATTEMPT_WINDOW + Duration::from_secs(1)),
            Err(Duration::from_secs(59))
        );
    }

    #[tokio::test]
    async fn one_attempt_per_device_runs_at_a_time() {
        let attempts = UnlockAttempts::default();
        let phone = PairedDeviceId::parse("ab".repeat(16)).unwrap();
        let tablet = PairedDeviceId::parse("cd".repeat(16)).unwrap();
        let first = attempts.begin(&phone).await.unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(50), attempts.begin(&phone))
                .await
                .is_err(),
            "a second attempt waits for the first"
        );
        let other = attempts.begin(&tablet).await;
        assert!(other.is_ok(), "another device's attempt runs meanwhile");
        first.succeeded();
        assert!(attempts.begin(&phone).await.is_ok());
    }
}
