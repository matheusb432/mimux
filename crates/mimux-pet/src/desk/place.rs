//! Where the desk pet window sits: the default corner of the primary monitor, the saved spot while
//! it is still on its monitor, its spot after that monitor moves, and the drag and position-file
//! arithmetic.

use crate::panel_window::place::ScreenRectangle;

const INSET_RIGHT_PX: i64 = 64;
const INSET_BOTTOM_PX: i64 = 96;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct ScreenRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl From<ScreenRect> for ScreenRectangle {
    fn from(rect: ScreenRect) -> Self {
        Self {
            x: rect.x,
            y: rect.y,
            width_px: rect.width,
            height_px: rect.height,
        }
    }
}

impl ScreenRect {
    pub(super) fn fit(self, position: WindowPosition, width: u32, height: u32) -> WindowPosition {
        let coordinate = |value: i32, origin: i32, extent: u32, size: u32| {
            let start = i64::from(origin);
            let end = start + i64::from(extent.saturating_sub(size));
            saturate_to_i32(i64::from(value).clamp(start, end))
        };
        WindowPosition {
            x: coordinate(position.x, self.x, self.width, width),
            y: coordinate(position.y, self.y, self.height, height),
        }
    }

    pub(super) fn contains(self, point: (i64, i64)) -> bool {
        let left = i64::from(self.x);
        let top = i64::from(self.y);
        (left..left + i64::from(self.width)).contains(&point.0)
            && (top..top + i64::from(self.height)).contains(&point.1)
    }

    /// Fits a window whose centre is on this monitor, or moves it to this monitor's default spot.
    pub(super) fn settle(
        self,
        position: WindowPosition,
        width: u32,
        height: u32,
    ) -> WindowPosition {
        if self.contains(centre(position, width, height)) {
            self.fit(position, width, height)
        } else {
            default_position(self, width, height)
        }
    }

    /// Moves `position` from this monitor onto `target`, keeping its distance from the left and
    /// bottom edges, as the walking bounds do.
    pub(super) fn carry_to(self, target: Self, position: WindowPosition) -> WindowPosition {
        let bottom = |rect: Self| i64::from(rect.y) + i64::from(rect.height);
        WindowPosition {
            x: saturate_to_i32(i64::from(target.x) + i64::from(position.x) - i64::from(self.x)),
            y: saturate_to_i32(bottom(target) - (bottom(self) - i64::from(position.y))),
        }
    }
}

pub(super) fn centre(position: WindowPosition, width: u32, height: u32) -> (i64, i64) {
    (
        i64::from(position.x) + i64::from(width) / 2,
        i64::from(position.y) + i64::from(height) / 2,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct WindowPosition {
    pub x: i32,
    pub y: i32,
}

/// Bottom-right of the monitor, never left of or above its origin.
pub fn default_position(monitor: ScreenRect, width: u32, height: u32) -> WindowPosition {
    let right_x_px = i64::from(monitor.x) + i64::from(monitor.width);
    let bottom_y_px = i64::from(monitor.y) + i64::from(monitor.height);
    WindowPosition {
        x: saturate_to_i32(
            (right_x_px - i64::from(width) - INSET_RIGHT_PX).max(i64::from(monitor.x)),
        ),
        y: saturate_to_i32(
            (bottom_y_px - i64::from(height) - INSET_BOTTOM_PX).max(i64::from(monitor.y)),
        ),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drag {
    pointer_start: (i32, i32),
    window_start: WindowPosition,
}

impl Drag {
    pub fn begin(pointer_start: (i32, i32), window_start: WindowPosition) -> Self {
        Self {
            pointer_start,
            window_start,
        }
    }

    pub fn window_at(&self, pointer: (i32, i32)) -> WindowPosition {
        WindowPosition {
            x: self
                .window_start
                .x
                .saturating_add(pointer.0.saturating_sub(self.pointer_start.0)),
            y: self
                .window_start
                .y
                .saturating_add(pointer.1.saturating_sub(self.pointer_start.1)),
        }
    }
}

/// Reads the `"<x> <y>"` text the position file holds.
pub fn parse_position(text: &str) -> Option<WindowPosition> {
    let mut fields = text.split_whitespace();
    let x = fields.next()?.parse().ok()?;
    let y = fields.next()?.parse().ok()?;
    fields.next().is_none().then_some(WindowPosition { x, y })
}

pub fn format_position(position: WindowPosition) -> String {
    format!("{} {}\n", position.x, position.y)
}

fn saturate_to_i32(value: i64) -> i32 {
    i32::try_from(value).unwrap_or(if value < 0 { i32::MIN } else { i32::MAX })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRIMARY: ScreenRect = ScreenRect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    };
    const SECONDARY: ScreenRect = ScreenRect {
        x: 1920,
        y: 0,
        width: 1280,
        height: 1024,
    };
    const WIDTH: u32 = 480;
    const HEIGHT: u32 = 120;

    #[test]
    fn default_sits_in_the_bottom_right_corner_with_insets() {
        assert_eq!(
            default_position(PRIMARY, WIDTH, HEIGHT),
            WindowPosition {
                x: 1920 - 480 - 64,
                y: 1080 - 120 - 96,
            }
        );
    }

    #[test]
    fn default_follows_the_monitor_origin() {
        assert_eq!(
            default_position(SECONDARY, WIDTH, HEIGHT),
            WindowPosition {
                x: 1920 + 1280 - 480 - 64,
                y: 1024 - 120 - 96,
            }
        );
    }

    #[test]
    fn default_stays_on_the_monitor_origin_when_the_window_does_not_fit() {
        let small = ScreenRect {
            x: 100,
            y: 200,
            width: 300,
            height: 50,
        };

        assert_eq!(
            default_position(small, WIDTH, HEIGHT),
            WindowPosition { x: 100, y: 200 }
        );
    }

    #[test]
    fn a_saved_position_with_its_centre_on_its_monitor_is_kept() {
        let saved = WindowPosition { x: 2100, y: 300 };

        assert_eq!(SECONDARY.settle(saved, WIDTH, HEIGHT), saved);
    }

    #[test]
    fn the_usage_window_is_fitted_on_its_monitor() {
        let saved = WindowPosition { x: 3100, y: 980 };
        assert_eq!(
            SECONDARY.fit(saved, 256, 88),
            WindowPosition { x: 2944, y: 936 },
        );
        let smaller = ScreenRect {
            x: -300,
            y: -200,
            width: 300,
            height: 100,
        };
        assert_eq!(
            smaller.fit(WindowPosition { x: -320, y: -240 }, WIDTH, 208),
            WindowPosition { x: -300, y: -200 },
        );
    }

    #[test]
    fn a_saved_position_whose_centre_left_its_monitor_falls_back_to_the_default() {
        let saved = WindowPosition { x: 5000, y: 5000 };

        assert_eq!(
            PRIMARY.settle(saved, WIDTH, HEIGHT),
            default_position(PRIMARY, WIDTH, HEIGHT)
        );
    }

    #[test]
    fn a_carried_position_keeps_its_left_and_bottom_distances() {
        let position = WindowPosition { x: 600, y: 860 };
        let shifted = ScreenRect {
            x: 2560,
            y: 360,
            ..PRIMARY
        };

        assert_eq!(
            PRIMARY.carry_to(shifted, position),
            WindowPosition { x: 3160, y: 1220 }
        );
        assert_eq!(
            PRIMARY.carry_to(SECONDARY, position),
            WindowPosition { x: 2520, y: 804 }
        );
        assert_eq!(PRIMARY.carry_to(PRIMARY, position), position);
    }

    #[test]
    fn a_drag_moves_the_window_by_the_pointer_offset() {
        let drag = Drag::begin((500, 400), WindowPosition { x: 100, y: 200 });

        assert_eq!(
            drag.window_at((530, 370)),
            WindowPosition { x: 130, y: 170 }
        );
    }

    #[test]
    fn a_drag_saturates_instead_of_wrapping() {
        let drag = Drag::begin((0, 0), WindowPosition { x: i32::MAX, y: 0 });

        assert_eq!(drag.window_at((10, 0)).x, i32::MAX);
    }

    #[test]
    fn a_position_file_round_trips() {
        let position = WindowPosition { x: -12, y: 3400 };

        assert_eq!(format_position(position), "-12 3400\n");
        assert_eq!(parse_position(&format_position(position)), Some(position));
    }

    #[test]
    fn a_malformed_position_file_is_rejected() {
        for text in ["", "12", "12 x", "1 2 3", "1.5 2"] {
            assert_eq!(parse_position(text), None, "{text:?}");
        }
    }
}
