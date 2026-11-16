//! Ghostty's content scale and the resolution it sets for fonts and padding.
//!
//! Follows Ghostty 1.4.0's `src/Surface.zig` (see `LICENSE-GHOSTTY`): a surface's resolution is
//! its content scale times the default DPI, fonts use that resolution rounded to the nearest
//! whole DPI, and padding converts points at the unrounded resolution, rounding down to whole
//! pixels.

use thiserror::Error;

use super::{FontSize, FontSizeError};

/// Physical pixels per logical pixel of a surface, which sizes fonts and padding.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContentScale(f32);

/// The scale is not a positive finite number.
#[derive(Clone, Copy, Debug, Error, PartialEq)]
#[error("content scale must be a positive finite number, got {0}")]
pub struct ContentScaleError(f32);

impl ContentScale {
    /// One physical pixel per logical pixel, at the default DPI.
    pub const UNSCALED: Self = Self(1.0);

    /// Points per inch, which font sizes and padding are given in.
    const POINTS_PER_INCH: f32 = 72.0;

    pub fn new(scale: f32) -> Result<Self, ContentScaleError> {
        if !scale.is_finite() || scale <= 0.0 {
            return Err(ContentScaleError(scale));
        }
        Ok(Self(scale))
    }

    #[must_use]
    pub const fn get(self) -> f32 {
        self.0
    }

    /// The surface's resolution in dots per inch, before rounding.
    #[must_use]
    pub fn dpi(self) -> f32 {
        self.0 * f32::from(FontSize::DEFAULT_DPI)
    }

    /// `points` at this scale's resolution, rounded to the nearest whole DPI as Ghostty does.
    pub fn font_size(self, points: f32) -> Result<FontSize, FontSizeError> {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "Ghostty rounds the resolution to whole DPI; the cast saturates"
        )]
        let dpi = self.dpi().round() as u16;
        FontSize::new(points, dpi, dpi)
    }

    /// Padding of `points` in whole pixels, rounded down.
    #[must_use]
    pub fn padding_pixels(self, points: u32) -> u32 {
        #[expect(
            clippy::cast_precision_loss,
            reason = "Ghostty converts padding points in single precision"
        )]
        let points = points as f32;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the product is non-negative and the cast saturates"
        )]
        let pixels = (points * self.dpi() / Self::POINTS_PER_INCH).floor() as u32;
        pixels
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scale(value: f32) -> ContentScale {
        ContentScale::new(value).unwrap()
    }

    #[test]
    fn only_positive_finite_scales_exist() {
        for value in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert!(ContentScale::new(value).is_err(), "{value}");
        }
        assert_eq!(scale(1.25).get(), 1.25);
    }

    #[test]
    fn fonts_use_the_resolution_rounded_to_the_nearest_whole_dpi() {
        let size = |value: f32| {
            let size = scale(value).font_size(12.0).unwrap();
            (size.horizontal_dpi(), size.vertical_dpi())
        };
        assert_eq!(size(1.0), (96, 96));
        assert_eq!(size(2.0), (192, 192));
        assert_eq!(size(1.25), (120, 120));
        // 97.5 DPI, as a 1.015625 text scale gives at scale 1, rounds half away from zero.
        assert_eq!(size(1.015_625), (98, 98));
        // 105.6 DPI, as a 1.1 text scale gives at scale 1.
        assert_eq!(size(1.1), (106, 106));
        // 105.36 DPI rounds down.
        assert_eq!(size(1.0975), (105, 105));
        assert!(matches!(
            scale(0.001).font_size(12.0),
            Err(FontSizeError::Resolution { .. })
        ));
    }

    #[test]
    fn padding_converts_points_at_the_unrounded_resolution_and_rounds_down() {
        let padding = |value: f32, points| scale(value).padding_pixels(points);
        assert_eq!(
            [2, 3, 4, 12].map(|points| padding(1.0, points)),
            [2, 4, 5, 16]
        );
        assert_eq!(
            [2, 3, 4, 12].map(|points| padding(2.0, points)),
            [5, 8, 10, 32]
        );
        assert_eq!(padding(1.25, 2), 3);
        assert_eq!(padding(1.015_625, 3), 4);
        assert_eq!(padding(1.0, 0), 0);
    }
}
