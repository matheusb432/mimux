//! A straight-alpha RGBA raster.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub alpha: u8,
}

impl Rgba {
    pub const TRANSPARENT: Self = Self {
        red: 0,
        green: 0,
        blue: 0,
        alpha: 0,
    };

    pub const fn rgb(red: u8, green: u8, blue: u8) -> Self {
        Self {
            red,
            green,
            blue,
            alpha: 255,
        }
    }

    pub fn faded(self, opacity: f32) -> Self {
        Self {
            alpha: channel_from_unit(f32::from(self.alpha) / 255.0 * opacity),
            ..self
        }
    }
}

pub struct Canvas {
    width_px: usize,
    height_px: usize,
    bytes: Vec<u8>,
}

impl Canvas {
    pub fn new(width_px: usize, height_px: usize) -> Self {
        Self {
            width_px,
            height_px,
            bytes: vec![0; width_px * height_px * 4],
        }
    }

    pub fn width_px(&self) -> usize {
        self.width_px
    }

    pub fn height_px(&self) -> usize {
        self.height_px
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub(crate) fn clear(&mut self) {
        self.bytes.fill(0);
    }

    pub fn pixel(&self, x_px: usize, y_px: usize) -> Rgba {
        let start = (y_px * self.width_px + x_px) * 4;
        match self.bytes.get(start..start + 4) {
            Some(&[red, green, blue, alpha]) => Rgba {
                red,
                green,
                blue,
                alpha,
            },
            _ => Rgba::TRANSPARENT,
        }
    }

    pub fn fill_rect(&mut self, left: f32, top: f32, right: f32, bottom: f32, color: Rgba) {
        if color.alpha == 0 {
            return;
        }
        let columns = pixel_span(left, right, self.width_px);
        if columns.is_empty() {
            return;
        }
        let rows = pixel_span(top, bottom, self.height_px);
        if color.alpha == 255 {
            for y_px in rows {
                let row_start = y_px * self.width_px * 4;
                let row =
                    &mut self.bytes[row_start + columns.start * 4..row_start + columns.end * 4];
                row.as_chunks_mut::<4>()
                    .0
                    .fill([color.red, color.green, color.blue, 255]);
            }
            return;
        }
        for y_px in rows {
            for x_px in columns.clone() {
                self.blend(x_px, y_px, color);
            }
        }
    }

    fn blend(&mut self, x_px: usize, y_px: usize, color: Rgba) {
        let start = (y_px * self.width_px + x_px) * 4;
        let Some(destination) = self.bytes.get_mut(start..start + 4) else {
            return;
        };
        if color.alpha == 0 {
            return;
        }
        if color.alpha == 255 || destination[3] == 0 {
            destination.copy_from_slice(&[color.red, color.green, color.blue, color.alpha]);
            return;
        }
        let source_alpha = f32::from(color.alpha) / 255.0;
        let destination_alpha = f32::from(destination[3]) / 255.0;
        let alpha = source_alpha + destination_alpha * (1.0 - source_alpha);
        let source = [color.red, color.green, color.blue];
        for (channel, source_channel) in destination.iter_mut().zip(source) {
            let mixed = (f32::from(source_channel) * source_alpha
                + f32::from(*channel) * destination_alpha * (1.0 - source_alpha))
                / alpha;
            *channel = channel_from_unit(mixed / 255.0);
        }
        destination[3] = channel_from_unit(alpha);
    }
}

/// The pixels a span of fractional coordinates covers, each edge rounded to the nearest pixel
/// boundary and clipped to `0..limit`.
fn pixel_span(start: f32, end: f32, limit: usize) -> Range<usize> {
    to_pixel(start.round(), limit)..to_pixel(end.round(), limit)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is clamped to 0..=limit first"
)]
fn to_pixel(coordinate: f32, limit: usize) -> usize {
    coordinate.clamp(0.0, to_f32(limit)) as usize
}

#[expect(
    clippy::cast_precision_loss,
    reason = "canvas sizes stay far below f32's exact-integer range"
)]
pub fn to_f32(value: usize) -> f32 {
    value as f32
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is clamped to 0..=255 first"
)]
fn channel_from_unit(unit: f32) -> u8 {
    (unit * 255.0).round().clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORANGE: Rgba = Rgba::rgb(0xd7, 0x77, 0x57);

    #[test]
    fn fill_rect_rounds_its_edges_to_whole_pixels() {
        let mut canvas = Canvas::new(4, 2);
        canvas.fill_rect(0.6, 0.0, 2.6, 1.0, ORANGE);

        let filled: Vec<bool> = (0..4).map(|x| canvas.pixel(x, 0) == ORANGE).collect();
        assert_eq!(filled, [false, true, true, false]);
        assert_eq!(canvas.pixel(1, 1), Rgba::TRANSPARENT);
    }

    #[test]
    fn half_transparent_paint_over_nothing_keeps_its_color() {
        let mut canvas = Canvas::new(1, 1);
        canvas.fill_rect(0.0, 0.0, 1.0, 1.0, ORANGE.faded(0.5));

        assert_eq!(
            canvas.pixel(0, 0),
            Rgba {
                alpha: 128,
                ..ORANGE
            }
        );
    }
}
