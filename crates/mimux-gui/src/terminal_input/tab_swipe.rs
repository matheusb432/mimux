//! A touchpad's horizontal swipe over the terminal switching tabs, as Ghostty 1.4.0's
//! `gtk-horizontal-tab-scroll` does in `ecMouseScrollHorizontal`
//! (`src/apprt/gtk/class/surface.zig`): the swipe's travel adds up until it passes
//! [`TAB_SWIPE_TRAVEL_PX`] and steps one tab, and travel that rests for [`TAB_SWIPE_PAUSE`]
//! starts over.

use std::time::{Duration, Instant};

use mimux_gui::window_shell::TabStep;

/// The logical pixels a swipe travels to step one tab.
const TAB_SWIPE_TRAVEL_PX: f64 = 120.0;
/// How long a swipe short of a step rests before its travel starts over.
const TAB_SWIPE_PAUSE: Duration = Duration::from_millis(500);

#[derive(Debug, Default)]
pub(super) struct TabSwipe {
    travel_px: f64,
    last_at: Option<Instant>,
}

impl TabSwipe {
    /// Adds a scroll of `dx` logical pixels, GTK's positive values to the right, at `now`;
    /// returns the tab step it completes: leftward to the next tab, rightward to the previous.
    pub(super) fn travel(&mut self, dx: f64, now: Instant) -> Option<TabStep> {
        if self
            .last_at
            .is_some_and(|last| now.saturating_duration_since(last) >= TAB_SWIPE_PAUSE)
        {
            self.travel_px = 0.0;
        }
        self.last_at = Some(now);
        self.travel_px += dx;
        if self.travel_px.abs() < TAB_SWIPE_TRAVEL_PX {
            return None;
        }
        let step = if self.travel_px < 0.0 {
            TabStep::Next
        } else {
            TabStep::Previous
        };
        self.travel_px = 0.0;
        Some(step)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_swipe_steps_one_tab_per_travel_and_starts_over_after_a_pause() {
        let mut swipe = TabSwipe::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);

        assert_eq!(swipe.travel(-60.0, at(0)), None);
        assert_eq!(swipe.travel(-60.0, at(10)), Some(TabStep::Next));
        assert_eq!(swipe.travel(100.0, at(20)), None);
        assert_eq!(swipe.travel(30.0, at(30)), Some(TabStep::Previous));

        assert_eq!(swipe.travel(100.0, at(40)), None);
        assert_eq!(swipe.travel(100.0, at(540)), None);
        assert_eq!(swipe.travel(20.0, at(1000)), Some(TabStep::Previous));
    }
}
