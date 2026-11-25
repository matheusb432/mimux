//! When a window reads its terminal catalog again after the server named a change of its profiles
//! or projects, such as another client's or box's edit.

use std::time::Duration;

use tokio::time::Instant;

/// How long changes gather before one reading answers them all, counted from the first.
const CHANGES_GATHER_DURATION: Duration = Duration::from_millis(150);
const RETRY_DELAY: Duration = Duration::from_secs(5);
/// Readings that may fail before the window waits for the next change; a reconnected window reads
/// its catalog anyway.
const FAILURES_MAX: u32 = 5;

#[derive(Debug, Default)]
pub(crate) struct CatalogRefresh {
    due_at: Option<Instant>,
    failures: u32,
    /// The failed reading the window's status named last.
    reported: Option<String>,
}

impl CatalogRefresh {
    /// The server named a change at `now`.
    pub(crate) fn changed(&mut self, now: Instant) {
        let due_at = now + CHANGES_GATHER_DURATION;
        self.due_at = Some(self.due_at.map_or(due_at, |pending| pending.min(due_at)));
        self.failures = 0;
    }

    /// Waits until the catalog should be read; never resolves without a change to read.
    pub(crate) async fn due(&self) {
        match self.due_at {
            Some(due_at) => tokio::time::sleep_until(due_at).await,
            None => std::future::pending().await,
        }
    }

    /// A reading of the catalog ended at `now`; returns the failure the status named that this
    /// reading makes stale.
    pub(crate) fn settle(&mut self, read: &anyhow::Result<()>, now: Instant) -> Option<String> {
        self.due_at = None;
        if read.is_ok() {
            self.failures = 0;
            return self.reported.take();
        }
        self.failures += 1;
        if self.failures < FAILURES_MAX {
            self.due_at = Some(now + RETRY_DELAY);
        }
        None
    }

    /// Notes that the window's status names `error`, since the reading followed the user's edit.
    pub(crate) fn report(&mut self, error: &anyhow::Error) {
        self.reported = Some(format!("{error:#}"));
    }

    /// Logs why a reading nobody asked for failed, louder once no retry is due.
    pub(crate) fn log(&self, error: &anyhow::Error) {
        let error = format!("{error:#}");
        if self.due_at.is_some() {
            tracing::debug!(error, "the catalog was not read and is read again soon");
        } else {
            tracing::warn!(error, "the catalog was not read");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_burst_of_changes_is_read_once_soon_after_its_first() {
        let first = Instant::now();
        let mut refresh = CatalogRefresh::default();
        refresh.changed(first);
        refresh.changed(first + CHANGES_GATHER_DURATION / 2);
        assert_eq!(refresh.due_at, Some(first + CHANGES_GATHER_DURATION));

        refresh.settle(&Ok(()), first + CHANGES_GATHER_DURATION);
        assert_eq!(refresh.due_at, None);
    }

    #[test]
    fn a_reading_makes_the_reported_failure_stale_once() {
        let now = Instant::now();
        let error = anyhow::anyhow!("the server is gone").context("reading the catalog");
        let mut refresh = CatalogRefresh::default();
        refresh.report(&error);
        assert_eq!(refresh.settle(&Err(error), now), None);
        assert_eq!(
            refresh.settle(&Ok(()), now).as_deref(),
            Some("reading the catalog: the server is gone")
        );
        assert_eq!(refresh.settle(&Ok(()), now), None);
    }

    #[test]
    fn failed_readings_retry_a_bounded_number_of_times_until_another_change() {
        let now = Instant::now();
        let failed = Err(anyhow::anyhow!("the server is gone"));
        let mut refresh = CatalogRefresh::default();
        refresh.changed(now);
        for _ in 1..FAILURES_MAX {
            refresh.settle(&failed, now);
            assert_eq!(refresh.due_at, Some(now + RETRY_DELAY));
        }
        refresh.settle(&failed, now);
        assert_eq!(refresh.due_at, None);

        refresh.changed(now);
        refresh.settle(&failed, now);
        assert_eq!(refresh.due_at, Some(now + RETRY_DELAY));
        refresh.changed(now);
        assert_eq!(
            refresh.due_at,
            Some(now + CHANGES_GATHER_DURATION),
            "a change does not wait for an earlier reading's retry"
        );
    }
}
