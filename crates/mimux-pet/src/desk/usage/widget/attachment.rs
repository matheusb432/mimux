use serde::{Deserialize, Serialize};

use crate::{
    FrameSize,
    desk::place::{ScreenRect, WindowPosition},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Attachment {
    #[default]
    Free,
    PetFeet,
}

pub(in super::super::super) struct PetAnchor {
    pub feet: WindowPosition,
    pub top_px: i32,
    pub half_width_px: i32,
    pub monitor: ScreenRect,
}

pub(super) fn position(anchor: &PetAnchor, size: FrameSize) -> WindowPosition {
    let width = i32::from(size.width_px);
    let height = i32::from(size.height_px);
    let gap = 4;
    let bottom = i64::from(anchor.monitor.y) + i64::from(anchor.monitor.height);
    let right = i64::from(anchor.monitor.x) + i64::from(anchor.monitor.width);
    let centered_x = anchor.feet.x.saturating_sub(width / 2);
    let below_y = anchor.feet.y.saturating_add(gap);
    let beside_x = anchor.feet.x.saturating_add(anchor.half_width_px + gap);
    let before_x = anchor
        .feet
        .x
        .saturating_sub(anchor.half_width_px + gap + width);
    let position = if i64::from(below_y) + i64::from(height) <= bottom {
        WindowPosition {
            x: centered_x,
            y: below_y,
        }
    } else if i64::from(beside_x) + i64::from(width) <= right {
        WindowPosition {
            x: beside_x,
            y: anchor.feet.y.saturating_sub(height),
        }
    } else if before_x >= anchor.monitor.x {
        WindowPosition {
            x: before_x,
            y: anchor.feet.y.saturating_sub(height),
        }
    } else {
        WindowPosition {
            x: centered_x,
            y: anchor.top_px.saturating_sub(height + gap),
        }
    };
    anchor.monitor.fit(
        position,
        u32::from(size.width_px),
        u32::from(size.height_px),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachment_stays_below_the_feet_or_beside_them_at_the_screen_edge() {
        let mut anchor = PetAnchor {
            feet: WindowPosition { x: 500, y: 400 },
            top_px: 280,
            half_width_px: 60,
            monitor: ScreenRect {
                x: 0,
                y: 0,
                width: 1024,
                height: 768,
            },
        };
        let size = FrameSize {
            width_px: 200,
            height_px: 38,
        };
        assert_eq!(position(&anchor, size), WindowPosition { x: 400, y: 404 });
        anchor.feet.y = 768;
        assert_eq!(position(&anchor, size), WindowPosition { x: 564, y: 730 });
        anchor.feet.x = 1000;
        assert_eq!(position(&anchor, size), WindowPosition { x: 736, y: 730 });
    }
}
