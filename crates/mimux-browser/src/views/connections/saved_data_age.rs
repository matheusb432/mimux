//! How old the saved data the app shows is, as the connection status says it.

use std::time::Duration;

use leptos::prelude::*;
use mimux_models::RemoteHostTime;
use num_traits::ToPrimitive as _;

use crate::shared::snapshot_store::snapshot_format::SnapshotSavedAt;

/// How often the age is read again while saved data shows, so its "how long ago" stays within a
/// minute.
const SAVED_DATA_AGE_TICK_DURATION: Duration = Duration::from_secs(30);

/// When the oldest saved data the app shows was saved, and how long ago that is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SavedDataAge {
    pub(crate) saved_at: SnapshotSavedAt,
    pub(crate) elapsed: Duration,
}

impl SavedDataAge {
    /// The age at `now_unix_ms` of data saved at `saved_at`, zero while the clock reads earlier.
    fn new(saved_at: SnapshotSavedAt, now_unix_ms: i64) -> Self {
        let elapsed_ms = u64::try_from(now_unix_ms.saturating_sub(saved_at.unix_ms()));
        Self {
            saved_at,
            elapsed: Duration::from_millis(elapsed_ms.unwrap_or_default()),
        }
    }

    /// When the data was saved, as the device's time formats take a moment.
    pub(crate) const fn saved_moment(self) -> RemoteHostTime {
        RemoteHostTime::from_unix_millis(self.saved_at.unix_ms())
    }
}

/// The age of the saved data `since` reports, read again every
/// [`SAVED_DATA_AGE_TICK_DURATION`] while there is any, until the calling owner is disposed.
pub(crate) fn follow_saved_data_age(
    since: Signal<Option<SnapshotSavedAt>>,
) -> Signal<Option<SavedDataAge>> {
    let now = RwSignal::new(device_now_unix_ms());
    let timer = StoredValue::new(None::<IntervalHandle>);
    let stop = move || {
        if let Some(timer) = timer.try_update_value(Option::take).flatten() {
            timer.clear();
        }
    };
    Effect::new(move |_| {
        let showing = since.with(Option::is_some);
        stop();
        if showing {
            now.set(device_now_unix_ms());
            timer.set_value(
                set_interval_with_handle(
                    move || now.set(device_now_unix_ms()),
                    SAVED_DATA_AGE_TICK_DURATION,
                )
                .ok(),
            );
        }
    });
    on_cleanup(stop);
    Signal::derive(move || {
        since
            .get()
            .map(|saved_at| SavedDataAge::new(saved_at, now.get()))
    })
}

fn device_now_unix_ms() -> i64 {
    js_sys::Date::now().to_i64().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_data_ages_with_the_clock_and_never_below_zero() {
        let saved_at = SnapshotSavedAt::from_unix_ms(10_000).unwrap();
        assert_eq!(
            SavedDataAge::new(saved_at, 190_000).elapsed,
            Duration::from_secs(180)
        );
        assert_eq!(
            SavedDataAge::new(saved_at, 4_000).elapsed,
            Duration::ZERO,
            "a clock set back reads as just saved"
        );
    }
}
