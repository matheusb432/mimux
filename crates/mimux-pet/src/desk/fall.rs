use std::time::Instant;

use super::{flight::GRAVITY_ART_S2, place::WindowPosition};

const DURATION_S_MIN: f64 = 0.18;
const DURATION_S_MAX: f64 = 1.2;

pub(super) struct Fall {
    start: WindowPosition,
    landing: WindowPosition,
    duration_s: f64,
    started: Instant,
}

impl Fall {
    pub(super) fn new(
        start: WindowPosition,
        landing: WindowPosition,
        art_scale_px: f32,
        started: Instant,
    ) -> Self {
        let height_px = (f64::from(landing.y) - f64::from(start.y)).abs();
        let distance_x_px = (f64::from(landing.x) - f64::from(start.x)).abs();
        let distance_px = height_px.max(distance_x_px * 0.5);
        let duration_s = (2.0 * distance_px / (GRAVITY_ART_S2 * f64::from(art_scale_px)))
            .sqrt()
            .clamp(DURATION_S_MIN, DURATION_S_MAX);
        Self {
            start,
            landing,
            duration_s,
            started,
        }
    }

    pub(super) fn position_at(&self, now: Instant) -> WindowPosition {
        let progress =
            (now.saturating_duration_since(self.started).as_secs_f64() / self.duration_s).min(1.0);
        let vertical = if self.landing.y >= self.start.y {
            progress * progress
        } else {
            1.0 - (1.0 - progress).powi(2)
        };
        let horizontal = progress * progress * (3.0 - 2.0 * progress);
        WindowPosition {
            x: interpolate(self.start.x, self.landing.x, horizontal),
            y: interpolate(self.start.y, self.landing.y, vertical),
        }
    }

    pub(super) fn is_finished(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started).as_secs_f64() >= self.duration_s
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "interpolation stays between i32 window coordinates and rounds to a pixel"
)]
fn interpolate(start: i32, end: i32, progress: f64) -> i32 {
    (f64::from(start) + (f64::from(end) - f64::from(start)) * progress).round() as i32
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_drop_accelerates_from_the_release_point_and_stops_at_the_floor() {
        let start = WindowPosition { x: 100, y: 100 };
        let landing = WindowPosition { x: 300, y: 700 };
        let now = Instant::now();
        let fall = Fall::new(start, landing, 6.0, now);
        let frame = Duration::from_millis(33);
        let first = fall.position_at(now + frame);
        assert!((100..110).contains(&first.y));
        let mut positions = vec![first];
        for index in 2..=61 {
            positions.push(fall.position_at(now + frame * index));
        }
        assert!(fall.is_finished(now + frame * 61));
        assert_eq!(positions.last(), Some(&landing));
        assert!(
            positions
                .windows(2)
                .all(|pair| pair[1].x >= pair[0].x && pair[1].y >= pair[0].y)
        );
        assert!(positions[8].y - positions[7].y > positions[1].y - positions[0].y);
        assert!(
            positions
                .iter()
                .all(|position| position.x <= landing.x && position.y <= landing.y)
        );
    }

    #[test]
    fn returning_from_below_the_floor_and_a_large_4k_drop_are_bounded() {
        for start in [
            WindowPosition { x: -500, y: 1000 },
            WindowPosition { x: 2000, y: -2000 },
        ] {
            let landing = WindowPosition { x: 300, y: 700 };
            let now = Instant::now();
            let fall = Fall::new(start, landing, 24.0, now);
            let first = fall.position_at(now + Duration::from_millis(33));
            assert_ne!(first, landing);
            let after_delay = now + Duration::from_millis(1200);
            assert_eq!(fall.position_at(after_delay), landing);
            assert!(fall.is_finished(after_delay));
        }
    }
}
