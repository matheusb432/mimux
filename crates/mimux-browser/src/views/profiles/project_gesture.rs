//! Pure pointer decisions, independent of DOM capture and vibration.

const MOTION_SLOP: f64 = 8.0;
const REVEALED_WIDTH: f64 = 64.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Motion {
    #[default]
    Press,
    Scroll,
    Swipe,
    Reorder,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ProjectGesture {
    pub pointer_id: i32,
    pub motion: Motion,
    pub offset: f64,
    pub(super) delta_y: f64,
    pub(super) width: f64,
    pub(super) row_height: f64,
    start_x: f64,
    start_y: f64,
    initial_offset: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Release {
    Reveal(f64),
    Commit,
    Reorder,
}

impl ProjectGesture {
    pub fn new(pointer_id: i32, start: (f64, f64), size: (f64, f64), offset: f64) -> Self {
        Self {
            pointer_id,
            motion: Motion::Press,
            offset,
            delta_y: 0.0,
            width: size.0,
            row_height: size.1,
            start_x: start.0,
            start_y: start.1,
            initial_offset: offset,
        }
    }

    pub fn armed(self) -> bool {
        self.motion == Motion::Swipe && self.width > 0.0 && self.offset.abs() >= self.width * 0.5
    }

    /// Returns true only on crossing into the commit zone, including a later recrossing.
    pub fn move_to(&mut self, x: f64, y: f64) -> bool {
        let was_armed = self.armed();
        let delta_x = x - self.start_x;
        self.delta_y = y - self.start_y;
        if self.motion == Motion::Press && delta_x.abs().max(self.delta_y.abs()) > MOTION_SLOP {
            self.motion = if delta_x.abs() > self.delta_y.abs() {
                Motion::Swipe
            } else {
                Motion::Scroll
            };
        }
        if self.motion == Motion::Swipe {
            let offset = self.initial_offset + delta_x;
            self.offset = offset.clamp(-self.width, 0.0);
        }
        !was_armed && self.armed()
    }

    pub fn release(self) -> Release {
        match self.motion {
            Motion::Reorder => Release::Reorder,
            Motion::Swipe if self.armed() => Release::Commit,
            Motion::Swipe if self.offset.abs() > MOTION_SLOP => {
                Release::Reveal(self.offset.signum() * REVEALED_WIDTH.min(self.width))
            }
            Motion::Press | Motion::Scroll | Motion::Swipe => Release::Reveal(0.0),
        }
    }

    pub(super) fn destination(self, source: usize, count: usize) -> usize {
        let mut distance = self.delta_y.abs() + self.row_height / 2.0;
        let mut steps = 0;
        while self.row_height > 0.0 && distance >= self.row_height && steps < count {
            distance -= self.row_height;
            steps += 1;
        }
        if self.delta_y.is_sign_negative() {
            source.saturating_sub(steps)
        } else {
            source.saturating_add(steps).min(count.saturating_sub(1))
        }
    }
}

/// A tentative insertion; the draft changes only on release.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ReorderPreview {
    pub source: usize,
    pub destination: usize,
    pub row_height: f64,
}

impl ReorderPreview {
    pub fn position(self, position: usize) -> usize {
        if position == self.source {
            self.destination
        } else if self.source < position && position <= self.destination {
            position - 1
        } else if self.destination <= position && position < self.source {
            position + 1
        } else {
            position
        }
    }

    pub fn offset(self, position: usize) -> f64 {
        if position == self.source || self.position(position) == position {
            0.0
        } else if self.source < self.destination {
            -self.row_height
        } else {
            self.row_height
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gesture() -> ProjectGesture {
        ProjectGesture::new(1, (0.0, 0.0), (300.0, 64.0), 0.0)
    }

    #[test]
    fn preview_shifts_only_rows_between_source_and_destination() {
        for (source, destination, expected) in [(0, 2, [2, 0, 1, 3]), (2, 0, [1, 2, 0, 3])] {
            let preview = ReorderPreview {
                source,
                destination,
                row_height: 64.0,
            };
            assert_eq!(
                [0, 1, 2, 3].map(|position| preview.position(position)),
                expected
            );
            assert!(preview.offset(source).abs() < f64::EPSILON);
            assert!(preview.offset(3).abs() < f64::EPSILON);
            let expected = if source < destination { -64.0 } else { 64.0 };
            assert!((preview.offset(1) - expected).abs() < f64::EPSILON);
        }
    }

    #[test]
    fn threshold_pulses_once_then_rearms_after_reversal() {
        {
            let sign = -1.0;
            let mut gesture = gesture();
            assert!(!gesture.move_to(sign * 149.0, 0.0));
            assert!(gesture.move_to(sign * 150.0, 0.0));
            assert!(!gesture.move_to(sign * 280.0, 0.0));
            assert_eq!(gesture.release(), Release::Commit);
            assert!(!gesture.move_to(sign * 140.0, 0.0));
            assert_eq!(gesture.release(), Release::Reveal(sign * 64.0));
            assert!(gesture.move_to(sign * 250.0, 0.0));
        }
    }

    #[test]
    fn swipe_stays_locked_when_pointer_leaves_row_vertically() {
        let mut gesture = gesture();
        gesture.move_to(-30.0, 0.0);
        assert!(gesture.move_to(-260.0, 400.0));
        assert_eq!(gesture.release(), Release::Commit);
    }

    #[test]
    fn grip_drag_starts_immediately_and_clamps_destination() {
        let mut drag = gesture();
        drag.motion = Motion::Reorder;
        drag.move_to(300.0, 80.0);
        assert_eq!(drag.release(), Release::Reorder);
        assert_eq!(drag.destination(1, 4), 2);
        drag.move_to(300.0, -900.0);
        assert_eq!(drag.destination(1, 4), 0);
    }

    #[test]
    fn a_revealed_action_can_be_closed_or_swiped_to_commit() {
        let mut close = ProjectGesture::new(1, (100.0, 0.0), (300.0, 64.0), -64.0);
        close.move_to(164.0, 0.0);
        assert_eq!(close.release(), Release::Reveal(0.0));
        let mut confirm = ProjectGesture::new(1, (100.0, 0.0), (300.0, 64.0), -64.0);
        assert!(confirm.move_to(-80.0, 0.0));
        assert_eq!(confirm.release(), Release::Commit);
    }

    #[test]
    fn small_horizontal_drift_then_diagonal_scroll_cannot_commit_a_removal() {
        let mut scroll = gesture();
        scroll.move_to(-6.0, 1.0);
        scroll.move_to(-15.0, 15.0);
        scroll.move_to(-240.0, 25.0);
        assert_eq!(scroll.motion, Motion::Scroll);
        assert_eq!(scroll.release(), Release::Reveal(0.0));
    }

    #[test]
    fn wrong_direction_and_vertical_scrolling_never_change_membership() {
        let mut wrong = gesture();
        wrong.move_to(280.0, 0.0);
        assert_eq!(wrong.release(), Release::Reveal(0.0));
        let mut scroll = gesture();
        scroll.move_to(0.0, 20.0);
        scroll.move_to(300.0, 25.0);
        assert_eq!(scroll.release(), Release::Reveal(0.0));
    }
}
