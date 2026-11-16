//! Scaling bitmap strikes, such as color emoji, to the size their cells give them.
//!
//! Ghostty 1.4.0 scales them with `stb_image_resize` 0.97's `stbir_resize_uint8` (public domain,
//! by Jorge L Rodriguez and Sean Barrett). This port keeps its coefficients, accumulation order,
//! and rounding, so the bytes match: every channel is filtered on its own in linear `f32`, edges
//! repeat the outermost pixels, and each axis uses Mitchell to shrink and Catmull-Rom to enlarge,
//! first horizontally and then vertically. Shrinking an axis to the same size still filters it.
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    reason = "the conversions mirror the C source's; bitmap sizes stay far below 2^24, where \
              f32 and i32 hold every position exactly, and positions are clamped before they index"
)]

use crate::atlas::{Bitmap, BitmapSizeError};

/// How far both filters reach from a pixel's center, in pixels of the smaller side.
const FILTER_SUPPORT: f32 = 2.0;
/// Coefficients stored per contributing pixel, `ceil(FILTER_SUPPORT * 2)`. A pixel that reaches
/// one more writes into the next pixel's coefficients until that pixel overwrites them, as in
/// the C source.
const COEFFICIENT_WIDTH: usize = 4;

/// Scales `source` to `width` by `height` pixels in the same format.
pub(crate) fn resize_strike(
    source: &Bitmap,
    width: u32,
    height: u32,
) -> Result<Bitmap, BitmapSizeError> {
    let format = source.format();
    let channels = format.bytes_per_pixel();
    let (output_width, output_height) = (width as usize, height as usize);
    let (input_width, input_height) = (source.width() as usize, source.height() as usize);
    if output_width == 0 || output_height == 0 || input_width == 0 || input_height == 0 {
        let pixels = vec![0; output_width * output_height * channels];
        return Bitmap::new(width, height, format, pixels);
    }
    let horizontal = AxisFilter::new(input_width, output_width);
    let vertical = AxisFilter::new(input_height, output_height);
    let rows: Vec<Vec<f32>> = source
        .pixels()
        .chunks_exact(input_width * channels)
        .map(|row| {
            let decoded: Vec<f32> = row.iter().map(|value| f32::from(*value) / 255.0).collect();
            horizontal.resample_row(&decoded, channels)
        })
        .collect();
    let row = |y: i32| rows[clamp_index(y, input_height)].as_slice();

    let row_length = output_width * channels;
    let mut sums = vec![0.0_f32; output_height * row_length];
    if vertical.enlarges() {
        for (y, output_row) in sums.chunks_exact_mut(row_length).enumerate() {
            for (input_y, coefficient) in vertical.weights(y) {
                add_weighted(output_row, row(input_y), coefficient);
            }
        }
    } else {
        for (contributor, input_y) in vertical.shrinking_inputs() {
            for (output_y, coefficient) in vertical.weights(contributor) {
                let start = output_y as usize * row_length;
                add_weighted(
                    &mut sums[start..start + row_length],
                    row(input_y),
                    coefficient,
                );
            }
        }
    }
    Bitmap::new(
        width,
        height,
        format,
        sums.into_iter().map(encode).collect(),
    )
}

/// Adds `values` scaled by `coefficient` to `sums`, element by element.
fn add_weighted(sums: &mut [f32], values: &[f32], coefficient: f32) {
    for (sum, value) in sums.iter_mut().zip(values) {
        *sum += value * coefficient;
    }
}

/// `stbir__encode_scanline` for linear 8-bit channels: saturate, scale, and round half up.
fn encode(value: f32) -> u8 {
    (f64::from(value.clamp(0.0, 1.0) * 255.0) + 0.5) as u8
}

/// A position clamped into `0..size`, as the edge mode repeats the outermost pixels.
fn clamp_index(position: i32, size: usize) -> usize {
    (position.max(0) as usize).min(size - 1)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Filter {
    Mitchell,
    CatmullRom,
}

impl Filter {
    fn kernel(self, x: f32) -> f32 {
        let x = x.abs();
        match self {
            Self::Mitchell if x < 1.0 => (16.0 + x * x * (21.0 * x - 36.0)) / 18.0,
            Self::Mitchell if x < 2.0 => (32.0 + x * (-60.0 + x * (36.0 - 7.0 * x))) / 18.0,
            Self::CatmullRom if x < 1.0 => 1.0 - x * x * (2.5 - 1.5 * x),
            Self::CatmullRom if x < 2.0 => 2.0 - x * (4.0 + x * (0.5 * x - 2.5)),
            Self::Mitchell | Self::CatmullRom => 0.0,
        }
    }
}

/// The first and last pixels, inclusive, that a contributor's coefficients apply to.
#[derive(Clone, Copy, Debug, Default)]
struct Contributor {
    first: i32,
    last: i32,
}

/// One axis's weights. Enlarging has one contributor per output pixel, weighing input pixels;
/// shrinking has one per input pixel, including `margin` repeated edge pixels on each side,
/// weighing the output pixels it adds to.
struct AxisFilter {
    scale: f32,
    output_size: usize,
    margin: i32,
    contributors: Vec<Contributor>,
    coefficients: Vec<f32>,
}

impl AxisFilter {
    fn new(input_size: usize, output_size: usize) -> Self {
        let scale = output_size as f32 / input_size as f32;
        let enlarges = scale > 1.0;
        let filter_pixels = if enlarges {
            f64::from(FILTER_SUPPORT * 2.0).ceil()
        } else {
            f64::from(FILTER_SUPPORT * 2.0 / scale).ceil()
        } as i32;
        let margin = filter_pixels / 2;
        let count = if enlarges {
            output_size
        } else {
            input_size + 2 * margin as usize
        };
        let mut axis = Self {
            scale,
            output_size,
            margin,
            contributors: vec![Contributor::default(); count],
            coefficients: vec![0.0; (count + 1) * COEFFICIENT_WIDTH],
        };
        for n in 0..count {
            let group = &mut axis.coefficients[n * COEFFICIENT_WIDTH..];
            axis.contributors[n] = if enlarges {
                enlarging_coefficients(scale, n as i32, group)
            } else {
                shrinking_coefficients(scale, n as i32 - margin, group)
            };
        }
        if !enlarges {
            axis.normalize_shrinking();
        }
        axis
    }

    fn enlarges(&self) -> bool {
        self.scale > 1.0
    }

    /// Each shrinking contributor's index and the input pixel it stands for.
    fn shrinking_inputs(&self) -> impl Iterator<Item = (usize, i32)> {
        (-self.margin..).take(self.contributors.len()).enumerate()
    }

    /// The pixels contributor `index` weighs, with their coefficients.
    fn weights(&self, index: usize) -> impl Iterator<Item = (i32, f32)> + '_ {
        let Contributor { first, last } = self.contributors[index];
        (first..=last)
            .zip(&self.coefficients[index * COEFFICIENT_WIDTH..])
            .map(|(position, coefficient)| (position, *coefficient))
    }

    /// One decoded row of `channels` interleaved values, resampled along this axis.
    fn resample_row(&self, row: &[f32], channels: usize) -> Vec<f32> {
        let mut output = vec![0.0_f32; self.output_size * channels];
        if self.enlarges() {
            self.enlarge_row(row, channels, &mut output);
        } else {
            self.shrink_row(row, channels, &mut output);
        }
        output
    }

    fn enlarge_row(&self, row: &[f32], channels: usize, output: &mut [f32]) {
        let input_width = row.len() / channels;
        for (x, output_pixel) in output.chunks_exact_mut(channels).enumerate() {
            for (input_x, coefficient) in self.weights(x) {
                let input_pixel = &row[clamp_index(input_x, input_width) * channels..];
                add_weighted(output_pixel, input_pixel, coefficient);
            }
        }
    }

    fn shrink_row(&self, row: &[f32], channels: usize, output: &mut [f32]) {
        let input_width = row.len() / channels;
        for (contributor, input_x) in self.shrinking_inputs() {
            let input_pixel = &row[clamp_index(input_x, input_width) * channels..][..channels];
            for (output_x, coefficient) in self.weights(contributor) {
                let output_pixel = &mut output[output_x as usize * channels..][..channels];
                add_weighted(output_pixel, input_pixel, coefficient);
            }
        }
    }

    /// `stbir__normalize_downsample_coefficients`: scales each output pixel's weights to sum to
    /// one, then drops leading zero weights and those of pixels outside the output.
    fn normalize_shrinking(&mut self) {
        let output_size = self.output_size as i32;
        for output in 0..output_size {
            let indices: Vec<usize> = self
                .contributors
                .iter()
                .enumerate()
                .take_while(|(_, contributor)| output >= contributor.first)
                .filter(|(_, contributor)| output <= contributor.last)
                .map(|(index, contributor)| {
                    index * COEFFICIENT_WIDTH + (output - contributor.first) as usize
                })
                .collect();
            let total = indices
                .iter()
                .fold(0.0_f32, |total, index| total + self.coefficients[*index]);
            let normalization = 1.0 / total;
            for index in indices {
                self.coefficients[index] *= normalization;
            }
        }
        for (index, contributor) in self.contributors.iter_mut().enumerate() {
            let group = &mut self.coefficients[index * COEFFICIENT_WIDTH..];
            let mut skip = group
                .iter()
                .position(|coefficient| *coefficient != 0.0)
                .unwrap_or(group.len());
            contributor.first += skip as i32;
            if contributor.first < 0 {
                skip += contributor.first.unsigned_abs() as usize;
                contributor.first = 0;
            }
            let kept = COEFFICIENT_WIDTH
                .min((contributor.last - contributor.first + 1).max(0) as usize)
                .min(COEFFICIENT_WIDTH.saturating_sub(skip));
            for position in 0..kept {
                group[position] = group[position + skip];
            }
            contributor.last = contributor.last.min(output_size - 1);
        }
    }
}

/// `stbir__calculate_coefficients_upsample` for output pixel `output`: the input pixels the
/// Catmull-Rom filter covers, normalized to sum to one, without zero weights at either end.
fn enlarging_coefficients(scale: f32, output: i32, group: &mut [f32]) -> Contributor {
    let output_center = output as f32 + 0.5;
    let radius = FILTER_SUPPORT * scale;
    let input_lower = (output_center - radius) / scale;
    let input_upper = (output_center + radius) / scale;
    let input_center = output_center / scale;
    let mut first = (f64::from(input_lower) + 0.5).floor() as i32;
    let last = (f64::from(input_upper) - 0.5).floor() as i32;

    let mut total = 0.0_f32;
    let mut offset = 0;
    while offset <= last - first {
        let input_pixel_center = (first + offset) as f32 + 0.5;
        let coefficient = Filter::CatmullRom.kernel(input_center - input_pixel_center);
        group[offset as usize] = coefficient;
        if offset == 0 && coefficient == 0.0 {
            first += 1;
            continue;
        }
        total += coefficient;
        offset += 1;
    }
    let normalization = 1.0 / total;
    let count = (last - first + 1).max(0) as usize;
    for coefficient in &mut group[..count] {
        *coefficient *= normalization;
    }
    without_trailing_zeros(first, &group[..count])
}

/// `stbir__calculate_coefficients_downsample` for input pixel `input`: the output pixels the
/// Mitchell filter covers, before normalization, without zero weights at the end.
fn shrinking_coefficients(scale: f32, input: i32, group: &mut [f32]) -> Contributor {
    let input_center = input as f32 + 0.5;
    let radius = FILTER_SUPPORT / scale;
    let output_lower = (input_center - radius) * scale;
    let output_upper = (input_center + radius) * scale;
    let output_center = input_center * scale;
    let first = (f64::from(output_lower) + 0.5).floor() as i32;
    let last = (f64::from(output_upper) - 0.5).floor() as i32;

    let count = (last - first + 1).max(0) as usize;
    for (offset, coefficient) in group[..count].iter_mut().enumerate() {
        let output_pixel_center = (first + offset as i32) as f32 + 0.5;
        *coefficient = Filter::Mitchell.kernel(output_pixel_center - output_center) * scale;
    }
    without_trailing_zeros(first, &group[..count])
}

/// The contributor from `first` over `coefficients`, ending at its last nonzero coefficient.
fn without_trailing_zeros(first: i32, coefficients: &[f32]) -> Contributor {
    let trailing_zeros = coefficients
        .iter()
        .rev()
        .take_while(|coefficient| **coefficient == 0.0)
        .count();
    Contributor {
        first,
        last: first + (coefficients.len() - trailing_zeros) as i32 - 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atlas::AtlasFormat;

    /// Invented pixels from a linear congruential generator, so the expected bytes can be
    /// reproduced with `stbir_resize_uint8` from the C source.
    fn generated(width: u32, height: u32, format: AtlasFormat, seed: u32) -> Bitmap {
        let mut state = seed;
        let length = width as usize * height as usize * format.bytes_per_pixel();
        let pixels = (0..length)
            .map(|_| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                (state >> 16) as u8
            })
            .collect();
        Bitmap::new(width, height, format, pixels).unwrap()
    }

    fn resized(source: &Bitmap, width: u32, height: u32) -> Vec<u8> {
        resize_strike(source, width, height)
            .unwrap()
            .pixels()
            .to_vec()
    }

    // Expected bytes are `stbir_resize_uint8` 0.97's output, from Ghostty 1.4.0's
    // `src/stb/stb_image_resize.h` compiled with GCC for x86-64, for the same generated input.

    #[test]
    fn shrinking_color_matches_stb_image_resize() {
        let source = generated(9, 7, AtlasFormat::Rgba, 11);
        assert_eq!(
            resized(&source, 4, 3),
            [
                117, 157, 111, 142, 90, 79, 141, 117, 127, 174, 156, 103, 95, 133, 131, 71, 164,
                138, 137, 103, 126, 146, 166, 123, 120, 163, 136, 150, 107, 117, 119, 88, 162, 138,
                173, 114, 142, 144, 179, 105, 137, 119, 144, 135, 170, 81, 160, 88,
            ]
        );
    }

    #[test]
    fn enlarging_matches_stb_image_resize() {
        let source = generated(3, 2, AtlasFormat::Grayscale, 12);
        assert_eq!(
            resized(&source, 7, 5),
            [
                63, 72, 95, 128, 179, 231, 250, 79, 84, 96, 119, 165, 215, 233, 130, 123, 99, 90,
                122, 165, 180, 180, 161, 103, 61, 79, 116, 127, 196, 173, 104, 52, 65, 100, 110,
            ]
        );
    }

    #[test]
    fn shrinking_one_axis_while_enlarging_the_other_matches_stb_image_resize() {
        let source = generated(6, 2, AtlasFormat::Grayscale, 14);
        assert_eq!(
            resized(&source, 3, 5),
            [
                217, 209, 87, 202, 191, 94, 154, 134, 117, 106, 78, 140, 91, 60, 148
            ]
        );
    }

    #[test]
    fn an_unchanged_size_is_still_filtered() {
        let source = generated(4, 4, AtlasFormat::Grayscale, 13);
        let expected = [
            29, 36, 102, 176, 190, 84, 103, 101, 26, 77, 200, 89, 2, 23, 234, 244,
        ];
        assert_eq!(resized(&source, 4, 4), expected);
        assert_ne!(source.pixels(), expected);
    }

    #[test]
    fn empty_sizes_give_empty_bitmaps() {
        let source = generated(4, 4, AtlasFormat::Rgba, 15);
        let empty = resize_strike(&source, 0, 3).unwrap();
        assert_eq!((empty.width(), empty.height()), (0, 3));
    }
}
