//! The production clock adapter.

use application::ports::Clock;
use time::OffsetDateTime;

/// System UTC clock — the one impure time source, injected at the roots.
#[derive(Debug, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> OffsetDateTime {
        OffsetDateTime::now_utc()
    }
}
