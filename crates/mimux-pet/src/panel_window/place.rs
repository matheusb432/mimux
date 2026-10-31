//! Where the panel opens: above Clawd, or below him when the monitor has no room above, and always
//! inside his monitor.

use std::{fmt, str::FromStr};

const GAP_PX: i64 = 8;

/// A rectangle in desktop pixels, written `x,y,width,height` on the command line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScreenRectangle {
    pub x: i32,
    pub y: i32,
    pub width_px: u32,
    pub height_px: u32,
}

impl FromStr for ScreenRectangle {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid = || format!("{text:?} is not x,y,width,height in pixels");
        let mut parts = text.split(',').map(str::trim);
        let mut next = || parts.next().ok_or_else(invalid);
        let x = next()?.parse().map_err(|_| invalid())?;
        let y = next()?.parse().map_err(|_| invalid())?;
        let width_px = next()?.parse().map_err(|_| invalid())?;
        let height_px = next()?.parse().map_err(|_| invalid())?;
        if parts.next().is_some() || width_px == 0 || height_px == 0 {
            return Err(invalid());
        }
        Ok(Self {
            x,
            y,
            width_px,
            height_px,
        })
    }
}

impl fmt::Display for ScreenRectangle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{},{},{},{}",
            self.x, self.y, self.width_px, self.height_px
        )
    }
}

impl ScreenRectangle {
    fn bottom(self) -> i64 {
        i64::from(self.y) + i64::from(self.height_px)
    }

    fn right(self) -> i64 {
        i64::from(self.x) + i64::from(self.width_px)
    }
}

/// Clawd's window and the monitor he is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub near: ScreenRectangle,
    pub monitor: ScreenRectangle,
}

impl Placement {
    /// The `--near` and `--monitor` arguments a panel command reads this placement from.
    pub fn arguments(self) -> [String; 2] {
        // The attached form keeps a negative x from reading as a flag.
        [
            format!("--near={}", self.near),
            format!("--monitor={}", self.monitor),
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PanelSize {
    pub width_px: u32,
    pub height_px: u32,
}

/// The panel's top-left corner in desktop pixels.
pub fn panel_position(Placement { near, monitor }: Placement, size: PanelSize) -> (i32, i32) {
    let width = i64::from(size.width_px);
    let height = i64::from(size.height_px);
    let x = i64::from(near.x) + (i64::from(near.width_px) - width) / 2;
    let above_y = i64::from(near.y) - GAP_PX - height;
    let below_y = near.bottom() + GAP_PX;
    let y = if above_y >= i64::from(monitor.y) || below_y + height > monitor.bottom() {
        above_y
    } else {
        below_y
    };
    (
        saturate(clamp_start(x, width, i64::from(monitor.x), monitor.right())),
        saturate(clamp_start(
            y,
            height,
            i64::from(monitor.y),
            monitor.bottom(),
        )),
    )
}

/// Keeps a span inside `start..end`, pinning it to `start` when it is too long to fit.
fn clamp_start(position: i64, length: i64, start: i64, end: i64) -> i64 {
    position.min(end - length).max(start)
}

fn saturate(value: i64) -> i32 {
    i32::try_from(value).unwrap_or(if value < 0 { i32::MIN } else { i32::MAX })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONITOR: ScreenRectangle = ScreenRectangle {
        x: 0,
        y: 0,
        width_px: 1920,
        height_px: 1080,
    };
    const SIZE: PanelSize = PanelSize {
        width_px: 400,
        height_px: 300,
    };

    fn near(x: i32, y: i32) -> ScreenRectangle {
        ScreenRectangle {
            x,
            y,
            width_px: 480,
            height_px: 120,
        }
    }

    fn placement(near: ScreenRectangle, monitor: ScreenRectangle) -> Placement {
        Placement { near, monitor }
    }

    #[test]
    fn parses_a_rectangle_argument() {
        assert_eq!(
            "-1920,24,480,120".parse(),
            Ok(ScreenRectangle {
                x: -1920,
                y: 24,
                width_px: 480,
                height_px: 120,
            })
        );
    }

    #[test]
    fn a_rectangle_prints_as_its_argument() {
        let rectangle = near(-1820, 900);

        assert_eq!(rectangle.to_string(), "-1820,900,480,120");
        assert_eq!(rectangle.to_string().parse(), Ok(rectangle));
    }

    #[test]
    fn rejects_malformed_rectangles() {
        for text in ["", "1,2,3", "1,2,3,4,5", "1,2,0,4", "1,2,-3,4", "a,b,c,d"] {
            assert!(text.parse::<ScreenRectangle>().is_err(), "{text}");
        }
    }

    #[test]
    fn opens_centred_above_clawd() {
        assert_eq!(
            panel_position(placement(near(700, 900), MONITOR), SIZE),
            (740, 592)
        );
    }

    #[test]
    fn opens_below_clawd_without_room_above() {
        assert_eq!(
            panel_position(placement(near(700, 100), MONITOR), SIZE),
            (740, 228)
        );
    }

    #[test]
    fn stays_inside_the_monitor_at_its_edges() {
        assert_eq!(
            panel_position(placement(near(-100, 900), MONITOR), SIZE),
            (0, 592)
        );
        assert_eq!(
            panel_position(placement(near(1800, 900), MONITOR), SIZE),
            (1520, 592)
        );
    }

    #[test]
    fn stays_above_on_a_monitor_too_short_for_either_side() {
        let short = ScreenRectangle {
            height_px: 400,
            ..MONITOR
        };

        assert_eq!(
            panel_position(placement(near(700, 150), short), SIZE),
            (740, 0)
        );
    }

    #[test]
    fn stays_inside_a_monitor_left_of_and_above_the_primary() {
        let upper_left = ScreenRectangle {
            x: -1920,
            y: -1080,
            ..MONITOR
        };

        assert_eq!(
            panel_position(placement(near(-2000, -200), upper_left), SIZE),
            (-1920, -508)
        );
        assert_eq!(
            panel_position(placement(near(-500, -1000), upper_left), SIZE),
            (-460, -872)
        );
    }

    #[test]
    fn a_placement_prints_as_the_arguments_it_is_read_from() {
        let placement = placement(near(-1820, 900), MONITOR);

        assert_eq!(
            placement.arguments(),
            ["--near=-1820,900,480,120", "--monitor=0,0,1920,1080"]
        );
    }
}
