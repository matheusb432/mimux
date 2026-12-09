//! The wall clock, which keeps counting while the device sleeps and which a browser checks
//! certificates against, unlike the page's monotonic clock.

use std::time::Duration;

use jiff::Timestamp;
use leptos::{
    leptos_dom::helpers::{IntervalHandle, set_interval_with_handle},
    prelude::*,
};
use num_traits::ToPrimitive as _;

/// The wall clock's time now; a clock the page cannot read reads as the Unix epoch.
pub(crate) fn now() -> Timestamp {
    js_sys::Date::now()
        .to_i64()
        .and_then(|millisecond| Timestamp::from_millisecond(millisecond).ok())
        .unwrap_or(Timestamp::UNIX_EPOCH)
}

/// The wall clock's time now in Unix milliseconds, as [`now`] reads it.
pub(crate) fn now_unix_ms() -> i64 {
    now().as_millisecond()
}

/// The wall clock, read again every `tick` until the calling owner is disposed.
pub(crate) fn use_wall_clock(tick: Duration) -> ReadSignal<Timestamp> {
    let clock = RwSignal::new(now());
    let interval = set_interval_with_handle(
        move || {
            clock.try_set(now());
        },
        tick,
    )
    .ok();
    on_cleanup(move || {
        if let Some(interval) = interval {
            interval.clear();
        }
    });
    clock.read_only()
}

/// The wall clock, read again each time `running` updates to true and every `tick` while it stays
/// true, until the calling owner is disposed.
pub(crate) fn use_wall_clock_while(tick: Duration, running: Signal<bool>) -> ReadSignal<Timestamp> {
    let clock = RwSignal::new(now());
    let interval = StoredValue::new(None::<IntervalHandle>);
    let stop = move || {
        if let Some(interval) = interval.try_update_value(Option::take).flatten() {
            interval.clear();
        }
    };
    Effect::new(move |_| {
        let running = running.get();
        stop();
        if !running {
            return;
        }
        clock.set(now());
        interval.set_value(
            set_interval_with_handle(
                move || {
                    clock.try_set(now());
                },
                tick,
            )
            .ok(),
        );
    });
    on_cleanup(stop);
    clock.read_only()
}
