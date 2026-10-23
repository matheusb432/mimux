//! Pixel differences between a reference and a candidate image.

use serde::Serialize;

use crate::image::RgbaImage;

/// How far a candidate may drift from its reference.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Tolerance {
    /// A pixel differs when any premultiplied channel differs by more than this.
    pub pixel_channel_delta_max: u8,
    /// The largest share of differing pixels, from 0 to 1, that still passes.
    pub differing_pixel_fraction_max: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct DiffMetrics {
    /// The largest difference of any channel of any pixel.
    pub channel_delta_max: u8,
    /// Pixels whose largest channel difference exceeds the tolerance.
    pub differing_pixels: u64,
    pub pixels: u64,
}

impl DiffMetrics {
    #[must_use]
    pub fn differing_pixel_fraction(&self) -> f64 {
        if self.pixels == 0 {
            return 0.0;
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "a fraction of at most 8192² pixels needs no exact integer"
        )]
        let fraction = self.differing_pixels as f64 / self.pixels as f64;
        fraction
    }

    #[must_use]
    pub fn passes(&self, tolerance: Tolerance) -> bool {
        self.differing_pixel_fraction() <= tolerance.differing_pixel_fraction_max
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Comparison {
    SizeMismatch {
        reference: (u32, u32),
        candidate: (u32, u32),
    },
    Compared {
        metrics: DiffMetrics,
        /// Red where pixels differ beyond the tolerance, yellow where they differ within it,
        /// and the reference dimmed to gray elsewhere.
        diff: RgbaImage,
    },
}

#[must_use]
pub fn compare(reference: &RgbaImage, candidate: &RgbaImage, tolerance: Tolerance) -> Comparison {
    let reference_size = (reference.width(), reference.height());
    let candidate_size = (candidate.width(), candidate.height());
    if reference_size != candidate_size {
        return Comparison::SizeMismatch {
            reference: reference_size,
            candidate: candidate_size,
        };
    }
    let mut channel_delta_max = 0;
    let mut differing_pixels = 0;
    let mut diff = Vec::with_capacity(reference.pixels().len());
    for (expected, actual) in reference
        .pixels()
        .as_chunks::<4>()
        .0
        .iter()
        .zip(candidate.pixels().as_chunks::<4>().0)
    {
        let delta = expected
            .iter()
            .zip(actual)
            .map(|(expected, actual)| expected.abs_diff(*actual))
            .max()
            .unwrap_or(0);
        channel_delta_max = channel_delta_max.max(delta);
        let marker = if delta > tolerance.pixel_channel_delta_max {
            differing_pixels += 1;
            [255, 0, 0, 255]
        } else if delta > 0 {
            [255, 200, 0, 255]
        } else {
            let gray = dimmed_gray(expected);
            [gray, gray, gray, 255]
        };
        diff.extend_from_slice(&marker);
    }
    let diff = RgbaImage::from_opaque_markers(reference.width(), reference.height(), diff);
    Comparison::Compared {
        metrics: DiffMetrics {
            channel_delta_max,
            differing_pixels,
            pixels: u64::from(reference.width()) * u64::from(reference.height()),
        },
        diff,
    }
}

/// A quarter-brightness gray of the pixel's luma, so markers stand out against the content.
fn dimmed_gray(pixel: &[u8]) -> u8 {
    let luma =
        (u32::from(pixel[0]) * 299 + u32::from(pixel[1]) * 587 + u32::from(pixel[2]) * 114) / 1000;
    u8::try_from(luma / 4).unwrap_or(u8::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOLERANCE: Tolerance = Tolerance {
        pixel_channel_delta_max: 4,
        differing_pixel_fraction_max: 0.25,
    };

    fn image(pixels: &[[u8; 4]]) -> RgbaImage {
        RgbaImage::new(u32::try_from(pixels.len()).unwrap(), 1, pixels.concat()).unwrap()
    }

    fn compared(comparison: Comparison) -> Option<(DiffMetrics, RgbaImage)> {
        match comparison {
            Comparison::Compared { metrics, diff } => Some((metrics, diff)),
            Comparison::SizeMismatch { .. } => None,
        }
    }

    #[test]
    fn identical_images_have_no_difference() {
        let reference = image(&[[1, 2, 3, 255], [0, 0, 0, 0]]);
        let (metrics, _) = compared(compare(&reference, &reference, TOLERANCE)).unwrap();
        assert_eq!(metrics.channel_delta_max, 0);
        assert_eq!(metrics.differing_pixels, 0);
        assert!(metrics.passes(TOLERANCE));
    }

    #[test]
    fn pixels_differ_only_beyond_the_channel_tolerance() {
        let reference = image(&[[10, 10, 10, 255]; 4]);
        let candidate = image(&[
            [10, 10, 10, 255],
            [14, 10, 10, 255],
            [10, 10, 15, 255],
            [10, 10, 10, 200],
        ]);
        let (metrics, diff) = compared(compare(&reference, &candidate, TOLERANCE)).unwrap();
        assert_eq!(metrics.channel_delta_max, 55);
        assert_eq!(metrics.differing_pixels, 2);
        assert!((metrics.differing_pixel_fraction() - 0.5).abs() < f64::EPSILON);
        assert!(!metrics.passes(TOLERANCE));
        assert_eq!(&diff.pixels()[4..8], [255, 200, 0, 255]);
        assert_eq!(&diff.pixels()[8..12], [255, 0, 0, 255]);
    }

    #[test]
    fn different_sizes_are_reported_without_metrics() {
        let comparison = compare(
            &image(&[[0, 0, 0, 255]]),
            &image(&[[0, 0, 0, 255]; 2]),
            TOLERANCE,
        );
        assert_eq!(
            comparison,
            Comparison::SizeMismatch {
                reference: (1, 1),
                candidate: (2, 1),
            }
        );
    }
}
