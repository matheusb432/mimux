use super::terminal_tabs::TerminalTabDirection;

const VELOCITY_AGE_MS_MAX: f64 = 100.0;
const FLICK_VELOCITY_PX_PER_MS_MIN: f64 = 0.45;

/// One viewport-sized drag, including the position inherited from an interrupted settle.
pub(in crate::views::terminal) struct TerminalSwipeMotion {
    width_px: f64,
    origin_px: f64,
    offset_px: f64,
    pointer_px: i32,
    sample_time_ms: f64,
    velocity_px_per_ms: f64,
}

pub(in crate::views::terminal) struct TerminalSwipeSettlement {
    pub direction: Option<TerminalTabDirection>,
    pub offset_px: f64,
    pub duration_ms: f64,
}

impl TerminalSwipeMotion {
    pub(in crate::views::terminal) fn new(
        width_px: f64,
        origin_px: f64,
        pointer_px: i32,
        time_ms: f64,
    ) -> Option<Self> {
        if !width_px.is_finite()
            || width_px <= 0.0
            || !origin_px.is_finite()
            || !time_ms.is_finite()
        {
            return None;
        }
        let origin_px = origin_px.clamp(-width_px, width_px);
        Some(Self {
            width_px,
            origin_px,
            offset_px: (origin_px + f64::from(pointer_px)).clamp(-width_px, width_px),
            pointer_px,
            sample_time_ms: time_ms,
            velocity_px_per_ms: 0.0,
        })
    }

    pub(in crate::views::terminal) fn track(&mut self, pointer_px: i32, time_ms: f64) {
        if !time_ms.is_finite() {
            return;
        }
        let elapsed_ms = time_ms - self.sample_time_ms;
        if pointer_px != self.pointer_px && elapsed_ms > 0.0 {
            self.velocity_px_per_ms = if elapsed_ms <= VELOCITY_AGE_MS_MAX {
                (f64::from(pointer_px) - f64::from(self.pointer_px)) / elapsed_ms
            } else {
                0.0
            };
            self.sample_time_ms = time_ms;
        }
        self.pointer_px = pointer_px;
        self.offset_px =
            (self.origin_px + f64::from(pointer_px)).clamp(-self.width_px, self.width_px);
    }

    pub(in crate::views::terminal) fn offset_px(&self) -> f64 {
        self.offset_px
    }

    pub(in crate::views::terminal) fn width_px(&self) -> f64 {
        self.width_px
    }

    pub(in crate::views::terminal) fn direction(&self) -> TerminalTabDirection {
        if self.offset_px < 0.0 {
            TerminalTabDirection::Next
        } else {
            TerminalTabDirection::Previous
        }
    }

    pub(in crate::views::terminal) fn settle(
        &self,
        time_ms: f64,
        canceled: bool,
    ) -> TerminalSwipeSettlement {
        let velocity = if time_ms - self.sample_time_ms <= VELOCITY_AGE_MS_MAX {
            self.velocity_px_per_ms
        } else {
            0.0
        };
        let projected = if velocity.abs() >= FLICK_VELOCITY_PX_PER_MS_MIN {
            self.offset_px + velocity * 180.0
        } else {
            self.offset_px
        };
        let commit = !canceled
            && self.offset_px.abs() >= 10.0
            && projected.signum() == self.offset_px.signum()
            && projected.abs() >= self.width_px * 0.3;
        let offset_px = if commit {
            self.width_px * self.offset_px.signum()
        } else {
            0.0
        };
        let remaining = (offset_px - self.offset_px).abs() / self.width_px;
        TerminalSwipeSettlement {
            direction: commit.then(|| self.direction()),
            offset_px,
            duration_ms: 350.0 + 100.0 * remaining,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holding_partway_keeps_the_position_and_release_uses_distance() {
        let mut drag = TerminalSwipeMotion::new(400.0, 0.0, -20, 10.0).unwrap();
        drag.track(-160, 150.0);
        drag.track(-160, 700.0);
        assert!((drag.offset_px() + 160.0).abs() < 0.001);
        assert_eq!(
            drag.settle(700.0, false).direction,
            Some(TerminalTabDirection::Next)
        );
    }

    #[test]
    fn reversing_toward_the_start_cancels_even_after_crossing_the_distance_threshold() {
        let mut drag = TerminalSwipeMotion::new(400.0, 0.0, -20, 10.0).unwrap();
        drag.track(-220, 210.0);
        drag.track(-140, 250.0);
        assert_eq!(drag.settle(260.0, false).direction, None);
        assert!(drag.settle(260.0, false).offset_px.abs() < 0.001);
    }

    #[test]
    fn a_short_flick_commits_but_a_pause_expires_its_velocity() {
        let mut drag = TerminalSwipeMotion::new(400.0, 0.0, 20, 10.0).unwrap();
        drag.track(70, 60.0);
        assert_eq!(
            drag.settle(70.0, false).direction,
            Some(TerminalTabDirection::Previous)
        );
        assert_eq!(drag.settle(200.0, false).direction, None);
    }

    #[test]
    fn cancellation_always_returns_to_the_selected_terminal() {
        let mut drag = TerminalSwipeMotion::new(400.0, 0.0, -20, 10.0).unwrap();
        drag.track(-380, 90.0);
        assert_eq!(drag.settle(95.0, true).direction, None);
    }

    #[test]
    fn interrupted_motion_continues_from_its_visible_offset_and_stays_within_one_page() {
        let mut drag = TerminalSwipeMotion::new(400.0, 90.0, -20, 10.0).unwrap();
        assert!((drag.offset_px() - 70.0).abs() < 0.001);
        drag.track(-800, 210.0);
        assert!((drag.offset_px() + 400.0).abs() < 0.001);
        assert!(TerminalSwipeMotion::new(0.0, 0.0, 0, 0.0).is_none());
    }
}
