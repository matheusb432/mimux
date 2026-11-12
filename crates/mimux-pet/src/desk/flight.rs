use std::time::Instant;

use mimux_wire::pet::Scale;

use super::{drag::Velocity, fall::Fall, place::WindowPosition};

/// Shared by drops and throws, so both fall alike.
pub(super) const GRAVITY_ART_S2: f64 = 250.0;
const WALL_RESTITUTION: f64 = 0.7;
const FLOOR_RESTITUTION: f64 = 0.45;
const FLOOR_FRICTION: f64 = 0.75;
const SETTLE_SPEED_PX_S: f64 = 120.0;
const COLLISIONS_PER_FRAME_MAX: usize = 32;

pub(super) enum Flight {
    Drop(Fall),
    Throw(Throw),
}

impl Flight {
    pub(super) fn advance(&mut self, now: Instant) -> (WindowPosition, bool) {
        match self {
            Self::Drop(fall) => (fall.position_at(now), fall.is_finished(now)),
            Self::Throw(throw) => throw.advance(now),
        }
    }
}

pub(super) struct FlightBounds {
    left: f64,
    right: f64,
    ceiling: f64,
    floor: f64,
}

impl FlightBounds {
    pub(super) fn new(left: i32, right: i32, ceiling: i32, floor: i32) -> Option<Self> {
        (left <= right && ceiling < floor).then_some(Self {
            left: f64::from(left),
            right: f64::from(right),
            ceiling: f64::from(ceiling),
            floor: f64::from(floor),
        })
    }
}

pub(super) struct Throw {
    x_px: f64,
    y_px: f64,
    velocity: Velocity,
    bounds: FlightBounds,
    gravity_px_s2: f64,
    settle_speed_px_s: f64,
    updated: Instant,
    is_landed: bool,
}

impl Throw {
    pub(super) fn new(
        start: WindowPosition,
        velocity: Velocity,
        bounds: FlightBounds,
        art_scale_px: f32,
        scale: Scale,
        started: Instant,
    ) -> Option<Self> {
        let (x_px, y_px) = (f64::from(start.x), f64::from(start.y));
        if !(bounds.left..=bounds.right).contains(&x_px)
            || !(bounds.ceiling..=bounds.floor).contains(&y_px)
        {
            return None;
        }
        Some(Self {
            x_px,
            y_px,
            velocity,
            bounds,
            gravity_px_s2: GRAVITY_ART_S2 * f64::from(art_scale_px),
            settle_speed_px_s: SETTLE_SPEED_PX_S * f64::from(scale.factor()),
            updated: started,
            is_landed: false,
        })
    }

    fn advance(&mut self, now: Instant) -> (WindowPosition, bool) {
        let mut remaining_s = now.saturating_duration_since(self.updated).as_secs_f64();
        self.updated = now;
        if self.bounds.left >= self.bounds.right {
            self.velocity.x_px_s = 0.0;
        }
        // Solve impacts exactly so delayed frames do not slow motion or tunnel through bounds.
        for _ in 0..COLLISIONS_PER_FRAME_MAX {
            if remaining_s <= 0.0 || self.is_landed {
                break;
            }
            let wall_s = self.wall_time_s();
            let floor_s = self.floor_time_s();
            let ceiling_s = self.ceiling_time_s();
            let impact_s = wall_s.min(floor_s).min(ceiling_s);
            let step_s = remaining_s.min(impact_s);
            self.x_px += self.velocity.x_px_s * step_s;
            self.y_px += self.velocity.y_px_s * step_s + 0.5 * self.gravity_px_s2 * step_s * step_s;
            self.velocity.y_px_s += self.gravity_px_s2 * step_s;
            remaining_s -= step_s;
            if impact_s > step_s {
                break;
            }
            if wall_s <= impact_s {
                self.bounce_wall();
            }
            if ceiling_s <= impact_s {
                self.y_px = self.bounds.ceiling;
                self.velocity.y_px_s *= -WALL_RESTITUTION;
            }
            if floor_s <= impact_s {
                self.bounce_floor();
            }
        }
        if remaining_s > 0.0 {
            self.is_landed = true;
        }
        self.x_px = self.x_px.clamp(self.bounds.left, self.bounds.right);
        self.y_px = if self.is_landed {
            self.bounds.floor
        } else {
            self.y_px.clamp(self.bounds.ceiling, self.bounds.floor)
        };
        (rounded_position(self.x_px, self.y_px), self.is_landed)
    }

    fn bounce_wall(&mut self) {
        self.x_px = if self.velocity.x_px_s < 0.0 {
            self.bounds.left
        } else {
            self.bounds.right
        };
        self.velocity.x_px_s *= -WALL_RESTITUTION;
    }

    fn bounce_floor(&mut self) {
        self.y_px = self.bounds.floor;
        self.velocity.y_px_s *= -FLOOR_RESTITUTION;
        self.velocity.x_px_s *= FLOOR_FRICTION;
        self.is_landed = self.velocity.y_px_s.abs() < self.settle_speed_px_s;
    }

    fn wall_time_s(&self) -> f64 {
        let speed = self.velocity.x_px_s;
        if speed == 0.0 {
            f64::INFINITY
        } else {
            let wall = if speed < 0.0 {
                self.bounds.left
            } else {
                self.bounds.right
            };
            ((wall - self.x_px) / speed).max(0.0)
        }
    }

    fn floor_time_s(&self) -> f64 {
        let speed = self.velocity.y_px_s;
        let height = (self.bounds.floor - self.y_px).max(0.0);
        (-speed + (speed * speed + 2.0 * self.gravity_px_s2 * height).sqrt()) / self.gravity_px_s2
    }

    fn ceiling_time_s(&self) -> f64 {
        let speed = self.velocity.y_px_s;
        let discriminant =
            speed * speed - 2.0 * self.gravity_px_s2 * (self.y_px - self.bounds.ceiling);
        if speed >= 0.0 || discriminant < 0.0 {
            f64::INFINITY
        } else {
            ((-speed - discriminant.sqrt()) / self.gravity_px_s2).max(0.0)
        }
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "flight bounds are i32 screen coordinates and positions round to a pixel"
)]
fn rounded_position(x_px: f64, y_px: f64) -> WindowPosition {
    WindowPosition {
        x: x_px.round() as i32,
        y: y_px.round() as i32,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn throw(start: WindowPosition, velocity: Velocity, now: Instant) -> Throw {
        Throw::new(
            start,
            velocity,
            FlightBounds::new(0, 1000, 0, 1000).unwrap(),
            6.0,
            Scale::One,
            now,
        )
        .unwrap()
    }

    #[test]
    fn an_upward_flick_rises_travels_and_falls_in_an_arc() {
        let now = Instant::now();
        let mut motion = throw(
            WindowPosition { x: 100, y: 600 },
            Velocity {
                x_px_s: 400.0,
                y_px_s: -600.0,
            },
            now,
        );
        assert_eq!(motion.advance(now).0, WindowPosition { x: 100, y: 600 });
        assert_eq!(
            motion.advance(now + Duration::from_millis(200)),
            (WindowPosition { x: 180, y: 510 }, false)
        );
        assert_eq!(
            motion.advance(now + Duration::from_millis(400)).0,
            WindowPosition { x: 260, y: 480 }
        );
        assert_eq!(
            motion.advance(now + Duration::from_millis(800)).0,
            WindowPosition { x: 420, y: 600 }
        );
        let (landed, finished) = motion.advance(now + Duration::from_secs(10));
        assert!(finished);
        assert_eq!(landed.y, 1000);
    }

    #[test]
    fn collisions_bounce_and_settle_independently_of_frame_cadence() {
        let now = Instant::now();
        let start = WindowPosition { x: 980, y: 20 };
        let velocity = Velocity {
            x_px_s: 600.0,
            y_px_s: -800.0,
        };
        let mut smooth = throw(start, velocity, now);
        let mut delayed = throw(start, velocity, now);
        for index in 1..=300 {
            let frame = now + Duration::from_millis(index * 10);
            let (position, _) = smooth.advance(frame);
            assert!((0..=1000).contains(&position.x));
            assert!((0..=1000).contains(&position.y));
            if index % 30 == 0 {
                assert_eq!(delayed.advance(frame), smooth.advance(frame));
            }
        }
        assert!(smooth.is_landed);
        assert_eq!(
            smooth.advance(now + Duration::from_secs(30)),
            delayed.advance(now + Duration::from_secs(30))
        );
    }

    #[test]
    fn floor_impacts_lose_energy_and_horizontal_speed() {
        let now = Instant::now();
        let mut motion = throw(
            WindowPosition { x: 100, y: 1000 },
            Velocity {
                x_px_s: 400.0,
                y_px_s: 1000.0,
            },
            now,
        );
        let (position, finished) = motion.advance(now + Duration::from_millis(100));
        assert!(!finished);
        assert_eq!(position, WindowPosition { x: 130, y: 963 });
        assert!(motion.velocity.y_px_s < 0.0);
        assert!(motion.advance(now + Duration::from_secs(2)).1);
    }

    #[test]
    fn collapsed_ranges_and_delayed_frames_still_settle() {
        let now = Instant::now();
        let mut motion = Throw::new(
            WindowPosition { x: 100, y: 200 },
            Velocity {
                x_px_s: 1000.0,
                y_px_s: -500.0,
            },
            FlightBounds::new(100, 100, 0, 1000).unwrap(),
            6.0,
            Scale::One,
            now,
        )
        .unwrap();
        assert_eq!(
            motion.advance(now + Duration::from_secs(60)),
            (WindowPosition { x: 100, y: 1000 }, true)
        );
        assert!(FlightBounds::new(100, 0, 0, 1000).is_none());
        assert!(FlightBounds::new(0, 100, 1000, 1000).is_none());
        assert!(
            Throw::new(
                WindowPosition { x: -1, y: 200 },
                Velocity {
                    x_px_s: 1000.0,
                    y_px_s: -500.0
                },
                FlightBounds::new(0, 100, 0, 1000).unwrap(),
                6.0,
                Scale::One,
                now
            )
            .is_none()
        );
    }
}
