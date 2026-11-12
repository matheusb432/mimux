use std::time::{Duration, Instant};

use mimux_wire::pet::Scale;

use super::place::{Drag, WindowPosition};

const SAMPLE_WINDOW_MS: u32 = 100;
const SAMPLE_COUNT_MAX: usize = 16;
const THROW_SPEED_PX_S_MIN: f64 = 180.0;
const THROW_SPEED_PX_S_MAX: f64 = 1000.0;
const CLICK_TRAVEL_PX_MAX: u32 = 4;
const CLICK_DURATION_MS_MAX: u32 = 500;

#[derive(Clone, Copy)]
struct Sample {
    pointer: (i32, i32),
    time_ms: u32,
}

pub(super) struct ThrowDrag {
    drag: Drag,
    samples: [Sample; SAMPLE_COUNT_MAX],
    count: usize,
    press: Sample,
    travel_px_max: u32,
    pressed_at: Instant,
    is_picked_up: bool,
}

/// Where a released drag puts Clawd, and whether the press was a click rather than a drag.
#[derive(Clone, Copy, Debug)]
pub(super) struct Release {
    pub position: WindowPosition,
    pub velocity: Option<Velocity>,
    pub is_click: bool,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Velocity {
    pub x_px_s: f64,
    pub y_px_s: f64,
}

impl ThrowDrag {
    pub(super) fn begin(pointer: (i32, i32), position: WindowPosition, time_ms: u32) -> Self {
        let press = Sample { pointer, time_ms };
        Self {
            drag: Drag::begin(pointer, position),
            samples: [press; SAMPLE_COUNT_MAX],
            count: 1,
            press,
            travel_px_max: 0,
            pressed_at: Instant::now(),
            is_picked_up: false,
        }
    }

    pub(super) fn move_to(&mut self, pointer: (i32, i32), time_ms: u32) -> WindowPosition {
        let expired = self.samples[..self.count]
            .iter()
            .take_while(|sample| time_ms.wrapping_sub(sample.time_ms) > SAMPLE_WINDOW_MS)
            .count();
        self.samples.copy_within(expired..self.count, 0);
        self.count -= expired;
        if self.count > 0 && self.samples[self.count - 1].time_ms == time_ms {
            self.count -= 1;
        }
        if self.count == SAMPLE_COUNT_MAX {
            self.samples.copy_within(1..self.count, 0);
            self.count -= 1;
        }
        self.samples[self.count] = Sample { pointer, time_ms };
        self.count += 1;
        let travel_px = pointer
            .0
            .abs_diff(self.press.pointer.0)
            .max(pointer.1.abs_diff(self.press.pointer.1));
        self.travel_px_max = self.travel_px_max.max(travel_px);
        self.drag.window_at(pointer)
    }

    /// Whether the pointer has travelled too far for the press to be a click.
    pub(super) fn is_dragging(&self, scale: Scale) -> bool {
        f64::from(self.travel_px_max) > f64::from(CLICK_TRAVEL_PX_MAX) * f64::from(scale.factor())
    }

    /// Starts the held reaction after a drag or a stationary long press.
    pub(super) fn pick_up_due(&mut self, scale: Scale) -> bool {
        if self.is_picked_up
            || (!self.is_dragging(scale)
                && self.pressed_at.elapsed()
                    < Duration::from_millis(u64::from(CLICK_DURATION_MS_MAX)))
        {
            return false;
        }
        self.is_picked_up = true;
        true
    }

    pub(super) fn release(mut self, pointer: (i32, i32), time_ms: u32, scale: Scale) -> Release {
        let position = self.move_to(pointer, time_ms);
        let velocity = self.velocity(pointer, time_ms, scale);
        let is_click = !self.is_picked_up
            && !self.is_dragging(scale)
            && time_ms.wrapping_sub(self.press.time_ms) <= CLICK_DURATION_MS_MAX;
        Release {
            position,
            velocity,
            is_click,
        }
    }

    fn velocity(&self, pointer: (i32, i32), time_ms: u32, scale: Scale) -> Option<Velocity> {
        let first = self.samples[0];
        let elapsed_s = f64::from(time_ms.wrapping_sub(first.time_ms)) / 1000.0;
        if elapsed_s == 0.0 {
            return None;
        }
        let x_px_s = (f64::from(pointer.0) - f64::from(first.pointer.0)) / elapsed_s;
        let y_px_s = (f64::from(pointer.1) - f64::from(first.pointer.1)) / elapsed_s;
        let speed_px_s = x_px_s.hypot(y_px_s);
        if speed_px_s < THROW_SPEED_PX_S_MIN * f64::from(scale.factor()) {
            return None;
        }
        let cap = (THROW_SPEED_PX_S_MAX * f64::from(scale.factor()) / speed_px_s).min(1.0);
        Some(Velocity {
            x_px_s: x_px_s * cap,
            y_px_s: y_px_s * cap,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flick_preserves_direction_and_caps_speed_at_each_scale() {
        for (scale, x, y) in [
            (Scale::Half, 60, -45),
            (Scale::TwoThirds, 80, -60),
            (Scale::One, 120, -90),
            (Scale::OneAndHalf, 180, -135),
            (Scale::Two, 240, -180),
            (Scale::Three, 360, -270),
        ] {
            let drag = ThrowDrag::begin((0, 0), WindowPosition { x: 10, y: 20 }, 0);
            let Release {
                position, velocity, ..
            } = drag.release((x, y), 40, scale);
            let velocity = velocity.unwrap();
            assert_eq!(position.x, 10 + x);
            assert_eq!(position.y, 20 + y);
            assert!((velocity.x_px_s - 800.0 * f64::from(scale.factor())).abs() < 0.001);
            assert!((velocity.y_px_s + 600.0 * f64::from(scale.factor())).abs() < 0.001);
        }
    }

    #[test]
    fn a_pause_or_slow_release_drops_without_throwing() {
        let mut drag = ThrowDrag::begin((0, 0), WindowPosition { x: 0, y: 0 }, 0);
        drag.move_to((80, -60), 40);
        assert!(drag.release((80, -60), 200, Scale::One).velocity.is_none());
        let drag = ThrowDrag::begin((0, 0), WindowPosition { x: 0, y: 0 }, 0);
        assert!(drag.release((2, 0), 40, Scale::One).velocity.is_none());
    }

    #[test]
    fn queued_events_use_server_time_and_the_last_position_in_each_millisecond() {
        let mut drag = ThrowDrag::begin((0, 0), WindowPosition { x: 0, y: 0 }, 100);
        drag.move_to((10, 0), 120);
        drag.move_to((100, 0), 120);
        let velocity = drag.release((100, 0), 140, Scale::One).velocity;
        assert!((velocity.unwrap().x_px_s - 1000.0).abs() < 0.001);

        let mut drag = ThrowDrag::begin((0, 0), WindowPosition { x: 0, y: 0 }, 100);
        for x in 1..=600 {
            drag.move_to((x, 0), 100);
        }
        let release = drag.release((600, 0), 100, Scale::One);
        assert_eq!(release.position.x, 600);
        assert!(release.velocity.is_none());
    }

    #[test]
    fn mouse_timestamps_can_wrap_during_a_flick() {
        let drag = ThrowDrag::begin((0, 0), WindowPosition { x: 0, y: 0 }, u32::MAX - 19);
        let velocity = drag.release((20, -10), 20, Scale::One).velocity.unwrap();
        assert!((velocity.x_px_s - 500.0).abs() < 0.001);
        assert!((velocity.y_px_s + 250.0).abs() < 0.001);
    }

    #[test]
    fn a_quick_release_near_the_press_is_a_click() {
        let mut drag = ThrowDrag::begin((100, 100), WindowPosition { x: 0, y: 0 }, 1_000);
        drag.move_to((103, 98), 1_050);

        let release = drag.release((101, 101), 1_000 + CLICK_DURATION_MS_MAX, Scale::One);

        assert!(release.is_click);
        assert!(release.velocity.is_none());
    }

    #[test]
    fn moving_away_and_back_is_a_drag_not_a_click() {
        let mut drag = ThrowDrag::begin((100, 100), WindowPosition { x: 0, y: 0 }, 1_000);
        drag.move_to(
            (100, 100 + 1 + i32::try_from(CLICK_TRAVEL_PX_MAX).unwrap()),
            1_050,
        );

        assert!(!drag.release((100, 100), 1_100, Scale::One).is_click);
    }

    #[test]
    fn holding_still_too_long_is_not_a_click() {
        let drag = ThrowDrag::begin((100, 100), WindowPosition { x: 0, y: 0 }, u32::MAX - 10);

        let release = drag.release((100, 100), CLICK_DURATION_MS_MAX, Scale::One);

        assert!(!release.is_click);
    }

    #[test]
    fn the_click_travel_allowance_grows_with_the_scale() {
        let travel_px = i32::try_from(CLICK_TRAVEL_PX_MAX * 2).unwrap();
        let release = |scale| {
            ThrowDrag::begin((0, 0), WindowPosition { x: 0, y: 0 }, 0)
                .release((travel_px, 0), 100, scale)
                .is_click
        };

        assert!(!release(Scale::One));
        assert!(release(Scale::Two));
    }
}
