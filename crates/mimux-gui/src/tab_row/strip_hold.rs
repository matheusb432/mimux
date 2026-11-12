//! When the strip's tabs stop filling it, after libadwaita's tab bar, which Ghostty's wide tabs
//! use: a tab that leaves while the pointer moves over the strip leaves the others their widths,
//! or their end when it was the last, and they widen to the whole strip once the pointer leaves
//! or a tab comes, over the time a tab takes to grow in.

use super::{
    strip_layout::{StripFill, TabHold},
    tab_motion::MotionClock,
};
use crate::motion::{FrameTime, OPEN_DURATION, ease_out_cubic};

/// How the row's live tabs changed between two showings.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum LiveChange {
    /// A tab came, or came back while leaving.
    Came,
    /// Tabs only left; `last` says whether the last live tab was among them.
    Left {
        last: bool,
    },
    Kept,
}

impl LiveChange {
    /// The change from the live tabs `live` to the row's tabs `keys`.
    pub(super) fn between<K: PartialEq>(live: &[&K], keys: &[K]) -> Self {
        if keys.iter().any(|key| !live.contains(&key)) {
            return Self::Came;
        }
        let gone = |key: &&K| !keys.contains(key);
        if live.iter().any(gone) {
            return Self::Left {
                last: live.last().is_some_and(gone),
            };
        }
        Self::Kept
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum StripHold {
    #[default]
    Free,
    Held(TabHold),
    Widening {
        held: TabHold,
        started: FrameTime,
    },
}

impl StripHold {
    /// Lets held tabs widen from `clock`'s time, or at once on an instant clock.
    pub(super) fn release(self, clock: MotionClock) -> Self {
        match (self, clock) {
            (Self::Held(held), MotionClock::Animated(now)) => Self::Widening { held, started: now },
            (_, MotionClock::Instant) => Self::Free,
            (Self::Free | Self::Widening { .. }, MotionClock::Animated(_)) => self,
        }
    }

    /// Frees tabs that finished widening by `now`.
    pub(super) fn advance(self, now: FrameTime) -> Self {
        match self {
            Self::Widening { started, .. } if Self::progress(started, now) >= 1.0 => Self::Free,
            Self::Free | Self::Held(_) | Self::Widening { .. } => self,
        }
    }

    pub(super) const fn is_widening(self) -> bool {
        matches!(self, Self::Widening { .. })
    }

    /// How far across the strip its tabs reach at `now`.
    pub(super) fn fill(self, now: FrameTime) -> StripFill {
        match self {
            Self::Free => StripFill::Whole,
            Self::Held(held) => StripFill::Held(held),
            Self::Widening { held, started } => StripFill::Widening {
                held,
                progress: ease_out_cubic(Self::progress(started, now)),
            },
        }
    }

    fn progress(started: FrameTime, now: FrameTime) -> f64 {
        now.progress_since(started, OPEN_DURATION)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELD: TabHold = TabHold::Share { share_px: 120.0 };

    #[test]
    fn tabs_coming_outrank_tabs_leaving() {
        let live = [&'a', &'b', &'c'];
        assert_eq!(
            LiveChange::between(&live, &['a', 'b', 'c']),
            LiveChange::Kept
        );
        assert_eq!(
            LiveChange::between(&live, &['c', 'a', 'b']),
            LiveChange::Kept
        );
        assert_eq!(
            LiveChange::between(&live, &['a', 'c']),
            LiveChange::Left { last: false }
        );
        assert_eq!(
            LiveChange::between(&live, &['a', 'b']),
            LiveChange::Left { last: true }
        );
        assert_eq!(LiveChange::between(&live, &['a', 'd']), LiveChange::Came);
        assert_eq!(LiveChange::between(&[], &['a']), LiveChange::Came);
    }

    #[test]
    fn released_tabs_widen_over_a_tabs_growth_then_fill_the_strip() {
        let start = FrameTime::from_us(1_000);
        let widening = StripHold::Held(HELD).release(MotionClock::Animated(start));
        assert_eq!(
            widening.fill(start),
            StripFill::Widening {
                held: HELD,
                progress: 0.0
            }
        );
        let halfway = start.saturating_add(OPEN_DURATION / 2);
        assert_eq!(widening.advance(halfway), widening);
        let end = start.saturating_add(OPEN_DURATION);
        assert_eq!(widening.advance(end), StripHold::Free);
        assert_eq!(
            widening.fill(FrameTime::SETTLED),
            StripFill::Widening {
                held: HELD,
                progress: 1.0
            }
        );
    }

    #[test]
    fn an_instant_clock_frees_held_tabs_at_once() {
        assert_eq!(
            StripHold::Held(HELD).release(MotionClock::Instant),
            StripHold::Free
        );
    }

    #[test]
    fn releasing_free_or_widening_tabs_keeps_them_moving_as_they_were() {
        let now = MotionClock::Animated(FrameTime::from_us(5));
        assert_eq!(StripHold::Free.release(now), StripHold::Free);
        let widening = StripHold::Widening {
            held: HELD,
            started: FrameTime::from_us(1),
        };
        assert_eq!(widening.release(now), widening);
    }
}
