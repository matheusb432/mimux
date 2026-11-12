use mimux_wire::pet::Scale;

use crate::FrameSize;

const ART_PIXEL_PX_AT_ONE: u16 = 6;

pub(super) trait ScaleLayout {
    fn pixel_repeat(self) -> PixelRepeat;
    fn canvas_size(self, frame: FrameSize) -> FrameSize;
    fn size(self, frame: FrameSize) -> anyhow::Result<FrameSize>;
}

impl ScaleLayout for Scale {
    /// How many window pixels each of Clawd's canvas pixels covers.
    fn pixel_repeat(self) -> PixelRepeat {
        match self {
            Self::Half | Self::TwoThirds | Self::One => PixelRepeat::One,
            Self::OneAndHalf => PixelRepeat::OneAndHalf,
            Self::Two => PixelRepeat::Two,
            Self::Three => PixelRepeat::Three,
        }
    }

    /// The canvas Clawd paints `frame` on. Below 100%, he paints at the window's own resolution
    /// with smaller art pixels, since dropping canvas pixels would leave his art pixels uneven.
    fn canvas_size(self, frame: FrameSize) -> FrameSize {
        let shrink = |length_px: u16| {
            let shrunk_px = u32::from(length_px) * u32::from(self.art_pixel_px())
                / u32::from(ART_PIXEL_PX_AT_ONE);
            u16::try_from(shrunk_px).unwrap_or(length_px).max(1)
        };
        if self.pixel_repeat() == PixelRepeat::One {
            FrameSize {
                width_px: shrink(frame.width_px),
                height_px: shrink(frame.height_px),
            }
        } else {
            frame
        }
    }

    /// The window that shows `frame` at this size.
    fn size(self, frame: FrameSize) -> anyhow::Result<FrameSize> {
        self.pixel_repeat().size(self.canvas_size(frame))
    }
}

/// How many window pixels each canvas pixel covers along each axis, in whole pixels or, at 150%,
/// alternating runs of one and two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PixelRepeat {
    One,
    OneAndHalf,
    Two,
    Three,
}

impl PixelRepeat {
    fn half_steps(self) -> u16 {
        match self {
            Self::One => 2,
            Self::OneAndHalf => 3,
            Self::Two => 4,
            Self::Three => 6,
        }
    }

    pub(super) fn factor(self) -> f32 {
        f32::from(self.half_steps()) / 2.0
    }

    pub(super) fn physical_px(self, canvas_px: i64) -> i64 {
        canvas_px * i64::from(self.half_steps()) / 2
    }

    pub(super) fn canvas_px(self, physical_px: i64) -> i64 {
        physical_px * 2 / i64::from(self.half_steps())
    }

    pub(super) fn size(self, canvas: FrameSize) -> anyhow::Result<FrameSize> {
        let width_px = self.physical_px(i64::from(canvas.width_px));
        let height_px = self.physical_px(i64::from(canvas.height_px));
        anyhow::ensure!(
            width_px <= i64::from(i16::MAX) && height_px <= i64::from(i16::MAX),
            "scaled window exceeds the X11 coordinate limit"
        );
        Ok(FrameSize {
            width_px: u16::try_from(width_px)?,
            height_px: u16::try_from(height_px)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_size_paints_whole_art_pixels_of_its_share_of_the_default_frame() {
        for scale in Scale::ALL {
            let canvas_art_pixel_px = scale.canvas_size(FrameSize::default()).layout().scale_px;
            let art_pixel_px = canvas_art_pixel_px * scale.pixel_repeat().factor();
            assert!(
                (art_pixel_px - f32::from(scale.art_pixel_px())).abs() < f32::EPSILON,
                "{}",
                scale.label()
            );
        }
    }

    #[test]
    fn small_sizes_paint_a_smaller_canvas_and_large_sizes_repeat_its_pixels() {
        let frame = FrameSize::default();
        for (scale, canvas, window) in [
            (Scale::Half, (240, 60), (240, 60)),
            (Scale::TwoThirds, (320, 80), (320, 80)),
            (Scale::One, (480, 120), (480, 120)),
            (Scale::OneAndHalf, (480, 120), (720, 180)),
            (Scale::Three, (480, 120), (1440, 360)),
        ] {
            let size = |(width_px, height_px)| FrameSize {
                width_px,
                height_px,
            };
            assert_eq!(scale.canvas_size(frame), size(canvas), "{}", scale.label());
            assert_eq!(
                scale.size(frame).unwrap(),
                size(window),
                "{}",
                scale.label()
            );
        }
    }

    #[test]
    fn scaling_rejects_dimensions_outside_the_x11_coordinate_range() {
        assert!(
            Scale::Three
                .size(FrameSize {
                    width_px: 10923,
                    height_px: 120
                })
                .is_err()
        );
        assert!(
            Scale::Two
                .size(FrameSize {
                    width_px: 480,
                    height_px: u16::MAX
                })
                .is_err()
        );
    }
}
