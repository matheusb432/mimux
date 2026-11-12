use mimux_wire::pet::Scale;
use serde::{Deserialize, Serialize};

use super::{
    place::{ScreenRect, WindowPosition},
    saved,
    scale::{PixelRepeat, ScaleLayout},
};
use crate::{FrameSize, canvas::to_f32};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub(super) enum Floor {
    #[default]
    Bottom,
    At(i32),
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(try_from = "RangeCoordinates")]
pub(super) struct WalkRange {
    left: i32,
    right: i32,
}

#[derive(Deserialize)]
struct RangeCoordinates {
    left: i32,
    right: i32,
}

impl WalkRange {
    pub(super) fn new(left: i32, right: i32) -> Result<Self, &'static str> {
        if left >= right {
            return Err("the left walking boundary must be before the right boundary");
        }
        Ok(Self { left, right })
    }

    pub(super) fn width(self) -> i64 {
        i64::from(self.right) - i64::from(self.left)
    }

    pub(super) fn left(self) -> i32 {
        self.left
    }

    pub(super) fn right(self) -> i32 {
        self.right
    }
}

impl TryFrom<RangeCoordinates> for WalkRange {
    type Error = &'static str;

    fn try_from(value: RangeCoordinates) -> Result<Self, Self::Error> {
        Self::new(value.left, value.right)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub(super) enum WalkingArea {
    #[default]
    Frame,
    Screen,
    Custom(WalkRange),
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct Bounds {
    pub(super) floor: Floor,
    pub(super) walking: WalkingArea,
}

#[derive(Clone, Copy)]
pub(super) struct Placement {
    pub(super) position: WindowPosition,
    pub(super) size: FrameSize,
}

impl Bounds {
    pub(super) fn on_monitor(self, source: ScreenRect, target: ScreenRect) -> anyhow::Result<Self> {
        if source == target {
            return Ok(self);
        }
        let floor = match self.floor {
            Floor::Bottom => Floor::Bottom,
            Floor::At(y) => {
                let offset = i64::from(source.y) + i64::from(source.height) - i64::from(y);
                Floor::At(i32::try_from(
                    i64::from(target.y) + i64::from(target.height) - offset,
                )?)
            }
        };
        let walking = match self.walking {
            WalkingArea::Custom(range) => {
                let width = range.width().min(i64::from(target.width));
                let start = i64::from(target.x);
                let left = (start + i64::from(range.left) - i64::from(source.x))
                    .clamp(start, start + i64::from(target.width) - width);
                WalkingArea::Custom(
                    WalkRange::new(i32::try_from(left)?, i32::try_from(left + width)?)
                        .map_err(anyhow::Error::msg)?,
                )
            }
            walking => walking,
        };
        Ok(Self { floor, walking })
    }

    pub(super) fn load() -> Self {
        saved::load(saved::BOUNDS_FILE_NAME).unwrap_or_default()
    }

    pub(super) fn save(self) {
        saved::save(saved::BOUNDS_FILE_NAME, &self);
    }

    /// Places Clawd's window for `frame` at `scale`; the placement's size is his canvas.
    pub(super) fn place(
        self,
        frame: FrameSize,
        scale: Scale,
        position: WindowPosition,
        monitor: ScreenRect,
    ) -> anyhow::Result<Placement> {
        let canvas = scale.canvas_size(frame);
        let repeat = scale.pixel_repeat();
        let width_px_min = minimum_width_px(frame, scale);
        let screen_left = i64::from(monitor.x);
        let screen_right = screen_left + i64::from(monitor.width);
        let (left, right) = match self.walking {
            WalkingArea::Frame => {
                let width = repeat
                    .physical_px(i64::from(canvas.width_px))
                    .min(i64::from(monitor.width));
                let left = i64::from(position.x).clamp(screen_left, screen_right - width);
                (left, left + width)
            }
            WalkingArea::Screen => (screen_left, screen_right),
            WalkingArea::Custom(range) => {
                let left = i64::from(range.left).max(screen_left);
                let right = i64::from(range.right).min(screen_right);
                let is_clipped = left != i64::from(range.left) || right != i64::from(range.right);
                if is_clipped && right - left < width_px_min {
                    (screen_left, screen_right)
                } else {
                    (left, right)
                }
            }
        };
        let size = FrameSize {
            width_px: u16::try_from(repeat.canvas_px(right - left))?,
            height_px: canvas.height_px,
        };
        anyhow::ensure!(
            size.width_px >= minimum_canvas_width_px(canvas),
            "walking range must be at least {width_px_min} pixels wide at {} size",
            scale.label(),
        );
        let _ = repeat.size(size)?;
        let ground = repeat.physical_px(i64::from(canvas.height_px));
        let screen_bottom = i64::from(monitor.y) + i64::from(monitor.height);
        let floor = match self.floor {
            Floor::Bottom => screen_bottom,
            Floor::At(y) => i64::from(y).clamp(i64::from(monitor.y), screen_bottom),
        };
        let top = (floor - ground).max(i64::from(monitor.y));
        Ok(Placement {
            position: WindowPosition {
                x: i32::try_from(left)?,
                y: i32::try_from(top)?,
            },
            size,
        })
    }
}

/// The narrowest walking area, in screen pixels, that fits Clawd at `scale`.
pub(super) fn minimum_width_px(frame: FrameSize, scale: Scale) -> i64 {
    scale
        .pixel_repeat()
        .physical_px(i64::from(minimum_canvas_width_px(scale.canvas_size(frame))))
}

fn minimum_canvas_width_px(canvas: FrameSize) -> u16 {
    (canvas.height_px / 20).max(1).saturating_mul(20)
}

pub(super) fn local_x(screen_x: f32, position: WindowPosition, repeat: PixelRepeat) -> f32 {
    (screen_x - to_f32_signed(position.x)) / repeat.factor()
}

pub(super) fn to_f32_signed(value: i32) -> f32 {
    to_f32(value.unsigned_abs() as usize) * if value < 0 { -1.0 } else { 1.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: ScreenRect = ScreenRect {
        x: 1920,
        y: -200,
        width: 3840,
        height: 2160,
    };

    #[test]
    fn moving_bounds_preserves_bottom_inset_and_fits_the_range_on_signed_monitors() {
        let bounds = Bounds {
            floor: Floor::At(1760),
            walking: WalkingArea::Custom(WalkRange::new(2400, 4800).unwrap()),
        };
        for (target, expected_floor, left, right) in [
            (
                ScreenRect {
                    x: -3840,
                    y: -200,
                    width: 3840,
                    height: 2160,
                },
                1760,
                -3360,
                -960,
            ),
            (
                ScreenRect {
                    x: 1920,
                    y: -1280,
                    width: 3840,
                    height: 1080,
                },
                -400,
                2400,
                4800,
            ),
            (
                ScreenRect {
                    x: -2560,
                    y: 0,
                    width: 2560,
                    height: 1440,
                },
                1240,
                -2400,
                0,
            ),
            (
                ScreenRect {
                    x: -1024,
                    y: 300,
                    width: 1024,
                    height: 768,
                },
                868,
                -1024,
                0,
            ),
        ] {
            let moved = bounds.on_monitor(SCREEN, target).unwrap();
            assert_eq!(moved.floor, Floor::At(expected_floor));
            assert_eq!(
                moved.walking,
                WalkingArea::Custom(WalkRange::new(left, right).unwrap())
            );
            let placed = moved
                .place(
                    FrameSize::default(),
                    Scale::Two,
                    WindowPosition { x: left, y: 0 },
                    target,
                )
                .unwrap();
            assert_eq!(
                placed.position,
                WindowPosition {
                    x: left,
                    y: expected_floor - 240
                }
            );
            assert_eq!(i32::from(placed.size.width_px) * 2, right - left);
        }
    }

    #[test]
    fn floor_is_at_the_screen_bottom_and_custom_bounds_ignore_scale() {
        let mut bounds = Bounds {
            floor: Floor::Bottom,
            walking: WalkingArea::Custom(WalkRange::new(2400, 4800).unwrap()),
        };
        for scale in Scale::ALL {
            let placed = bounds
                .place(
                    FrameSize::default(),
                    scale,
                    WindowPosition { x: 2000, y: 0 },
                    SCREEN,
                )
                .unwrap();
            assert_eq!(placed.position.x, 2400);
            assert_eq!(
                i64::from(placed.position.y)
                    + scale
                        .pixel_repeat()
                        .physical_px(i64::from(placed.size.height_px)),
                1960
            );
            assert_eq!(
                scale
                    .pixel_repeat()
                    .physical_px(i64::from(placed.size.width_px)),
                2400
            );
        }
        bounds.floor = Floor::At(800);
        let placed = bounds
            .place(
                FrameSize::default(),
                Scale::Three,
                WindowPosition { x: 2000, y: 0 },
                SCREEN,
            )
            .unwrap();
        assert_eq!(
            placed.position.y + i32::from(placed.size.height_px) * 3,
            800
        );
    }

    #[test]
    fn malformed_and_too_narrow_ranges_are_rejected() {
        for json in [r#"{"left":20,"right":10}"#, r#"{"left":20,"right":20}"#] {
            assert!(serde_json::from_str::<WalkRange>(json).is_err());
        }
        let bounds = Bounds {
            floor: Floor::Bottom,
            walking: WalkingArea::Custom(WalkRange::new(2000, 2200).unwrap()),
        };
        assert!(
            bounds
                .place(
                    FrameSize::default(),
                    Scale::Three,
                    WindowPosition { x: 2000, y: 0 },
                    SCREEN
                )
                .is_err()
        );
    }

    #[test]
    fn saved_bounds_fit_a_smaller_screen_or_a_removed_monitor() {
        let monitor = ScreenRect {
            x: 0,
            y: 0,
            width: 1024,
            height: 768,
        };
        for (left, right, floor, expected_width, expected_y) in [
            (-100, 800, 500, 800, 380),
            (-100, 20, -50, 1024, 0),
            (2000, 2800, 1800, 1024, 648),
        ] {
            let bounds = Bounds {
                floor: Floor::At(floor),
                walking: WalkingArea::Custom(WalkRange::new(left, right).unwrap()),
            };
            let placed = bounds
                .place(
                    FrameSize::default(),
                    Scale::One,
                    WindowPosition { x: left, y: floor },
                    monitor,
                )
                .unwrap();
            assert_eq!(
                placed.position,
                WindowPosition {
                    x: 0,
                    y: expected_y
                }
            );
            assert_eq!(placed.size.width_px, expected_width);
        }
    }
}
