//! Whether the canvas's snapshot waits for a frame of a new geometry.
//!
//! The snapshot waits, for one refresh at most, while the render thread's recent frames of a new
//! geometry came within the part of the refresh the main thread's other frame work leaves, so the
//! terminal keeps the window's geometry while it resizes and its glass fades. Once such frames
//! keep coming later, as under an output flood with an animated custom shader and moving glass at
//! a high refresh rate, the snapshot takes the newest frame without waiting: the terminal picture
//! trails the window's chrome by about a frame, rather than the wait making the window miss
//! refreshes. It waits again once such frames come well within that time, or once none came late
//! for [`SKIPPING_AFTER_LATE_MAX`].

use std::{
    num::NonZeroU32,
    time::{Duration, Instant},
};

/// Late frames of a new geometry in a row after which the snapshot stops waiting.
pub(crate) const LATE_IN_A_ROW_TO_SKIP: u8 = 3;
/// Prompt frames of a new geometry in a row after which the snapshot waits again.
const PROMPT_IN_A_ROW_TO_WAIT: u8 = 8;
/// How long the snapshot skips the wait after the last late frame, when no prompt run ends it
/// first.
pub(crate) const SKIPPING_AFTER_LATE_MAX: Duration = Duration::from_secs(1);
/// How much each frame clock cycle moves [`CycleWork`]'s estimate toward its own work.
const CYCLE_WORK_SMOOTHING: u32 = 8;
/// The refresh assumed while the monitor's is unknown.
const UNKNOWN_REFRESH: Duration = Duration::from_micros(16_667);
const MICROSECOND_MILLIHERTZ_PER_REFRESH: u64 = 1_000_000_000;

/// The refresh interval of a monitor refreshing at `refresh_millihertz`, or of a 60 Hz one when
/// unknown.
pub(crate) fn refresh_interval(refresh_millihertz: Option<NonZeroU32>) -> Duration {
    refresh_millihertz.map_or(UNKNOWN_REFRESH, |refresh| {
        Duration::from_micros(MICROSECOND_MILLIHERTZ_PER_REFRESH / u64::from(refresh.get()))
    })
}

/// The main thread's recent work per frame clock cycle, besides waiting for terminal frames,
/// smoothed over the last several cycles.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct CycleWork {
    smoothed: Duration,
}

impl CycleWork {
    /// Follows a cycle that worked `work` besides waiting for terminal frames.
    pub(crate) fn cycle_ended(&mut self, work: Duration) {
        self.smoothed = (self.smoothed * (CYCLE_WORK_SMOOTHING - 1) + work) / CYCLE_WORK_SMOOTHING;
    }

    /// How long a snapshot can wait for a frame before its cycle overruns `refresh`.
    pub(crate) fn wait_budget(self, refresh: Duration) -> Duration {
        refresh.saturating_sub(self.smoothed)
    }
}

/// Decides whether snapshots wait for a frame of a new geometry, from how soon the recent frames
/// of new geometries came.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct GeometryWait {
    state: WaitState,
}

#[derive(Clone, Copy, Debug)]
enum WaitState {
    Waiting {
        late_in_a_row: u8,
    },
    Skipping {
        prompt_in_a_row: u8,
        last_late: Instant,
    },
}

impl Default for WaitState {
    fn default() -> Self {
        Self::Waiting { late_in_a_row: 0 }
    }
}

impl GeometryWait {
    /// Follows the render thread publishing the first frame of a new geometry at `now`,
    /// `latency` after the main thread changed it, while snapshots could wait `budget`; whether
    /// that frame stopped the wait.
    #[must_use]
    pub(crate) fn frame_arrived(
        &mut self,
        latency: Duration,
        budget: Duration,
        now: Instant,
    ) -> bool {
        let was_waiting = matches!(self.state, WaitState::Waiting { .. });
        let late = latency > budget;
        self.state = match self.state {
            WaitState::Waiting { late_in_a_row } => {
                let late_in_a_row = if late {
                    late_in_a_row.saturating_add(1)
                } else {
                    0
                };
                if late_in_a_row >= LATE_IN_A_ROW_TO_SKIP {
                    WaitState::Skipping {
                        prompt_in_a_row: 0,
                        last_late: now,
                    }
                } else {
                    WaitState::Waiting { late_in_a_row }
                }
            }
            WaitState::Skipping {
                prompt_in_a_row,
                last_late,
            } => {
                let last_late = if late { now } else { last_late };
                let prompt_in_a_row = if latency <= budget / 2 {
                    prompt_in_a_row.saturating_add(1)
                } else {
                    0
                };
                if prompt_in_a_row >= PROMPT_IN_A_ROW_TO_WAIT {
                    WaitState::default()
                } else {
                    WaitState::Skipping {
                        prompt_in_a_row,
                        last_late,
                    }
                }
            }
        };
        was_waiting && matches!(self.state, WaitState::Skipping { .. })
    }

    /// Whether a snapshot at `now` waits for a frame of a new geometry.
    pub(crate) fn waits(&mut self, now: Instant) -> bool {
        if let WaitState::Skipping { last_late, .. } = self.state
            && now.saturating_duration_since(last_late) >= SKIPPING_AFTER_LATE_MAX
        {
            self.state = WaitState::default();
        }
        matches!(self.state, WaitState::Waiting { .. })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUDGET: Duration = Duration::from_micros(4_000);
    const CYCLE: Duration = Duration::from_micros(6_944);

    fn arrive(wait: &mut GeometryWait, latencies_us: &[u64], start: Instant) -> Instant {
        let mut now = start;
        for &latency in latencies_us {
            now += CYCLE;
            let _ = wait.frame_arrived(Duration::from_micros(latency), BUDGET, now);
        }
        now
    }

    #[test]
    fn frames_within_the_budget_keep_the_wait_even_with_late_ones_between() {
        let mut wait = GeometryWait::default();
        let now = arrive(
            &mut wait,
            &[800, 4_500, 5_000, 900, 6_000, 7_000, 3_900],
            Instant::now(),
        );
        assert!(wait.waits(now));
    }

    #[test]
    fn three_late_frames_in_a_row_stop_the_wait_until_eight_prompt_ones_in_a_row() {
        let mut wait = GeometryWait::default();
        let now = arrive(&mut wait, &[4_500, 7_500, 4_100], Instant::now());
        assert!(!wait.waits(now));
        // A frame within the budget but past its half breaks the prompt run.
        let now = arrive(&mut wait, &[1_000; 7], now);
        let now = arrive(&mut wait, &[3_000], now);
        let now = arrive(&mut wait, &[1_000; 7], now);
        assert!(!wait.waits(now));
        let now = arrive(&mut wait, &[1_000], now);
        assert!(wait.waits(now));
    }

    #[test]
    fn only_the_late_frame_that_stops_the_wait_says_so() {
        let mut wait = GeometryWait::default();
        let now = Instant::now();
        let late = Duration::from_micros(7_000);
        let stopped: Vec<bool> = (1..=5)
            .map(|step| wait.frame_arrived(late, BUDGET, now + CYCLE * step))
            .collect();
        assert_eq!(stopped, [false, false, true, false, false]);
    }

    #[test]
    fn the_wait_returns_a_while_after_the_last_late_frame() {
        let mut wait = GeometryWait::default();
        let late = arrive(&mut wait, &[7_000, 7_000, 7_000], Instant::now());
        let now = arrive(&mut wait, &[3_000, 3_000], late);
        assert!(!wait.waits(now));
        assert!(!wait.waits(late + Duration::from_millis(999)));
        assert!(wait.waits(late + SKIPPING_AFTER_LATE_MAX));
    }

    #[test]
    fn the_budget_is_the_refresh_the_smoothed_cycle_work_leaves() {
        let refresh = refresh_interval(NonZeroU32::new(60_000));
        assert_eq!(refresh, Duration::from_micros(16_666));
        assert_eq!(refresh_interval(None), UNKNOWN_REFRESH);
        let mut work = CycleWork::default();
        assert_eq!(work.wait_budget(refresh), refresh);
        for _ in 0..64 {
            work.cycle_ended(Duration::from_millis(4));
        }
        let budget = work.wait_budget(refresh);
        assert!(budget > Duration::from_micros(12_600) && budget < Duration::from_micros(12_700));
        // One slow cycle moves the estimate an eighth of the way.
        work.cycle_ended(Duration::from_millis(12));
        let budget = work.wait_budget(refresh);
        assert!(budget > Duration::from_micros(11_600) && budget < Duration::from_micros(11_700));
        assert_eq!(work.wait_budget(Duration::from_millis(3)), Duration::ZERO);
    }
}
