//! The wall clock, which keeps counting while the device sleeps and which a browser checks
//! certificates against, unlike the page's monotonic clock.

use jiff::Timestamp;
use num_traits::ToPrimitive as _;

/// The wall clock's time now; a clock the page cannot read reads as the Unix epoch.
pub(crate) fn now() -> Timestamp {
    js_sys::Date::now()
        .to_i64()
        .and_then(|millisecond| Timestamp::from_millisecond(millisecond).ok())
        .unwrap_or(Timestamp::UNIX_EPOCH)
}
