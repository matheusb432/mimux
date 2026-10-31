//! Canvas pixels in the form a depth-32 X window composites: premultiplied BGRA, repeated to the
//! window's pixel size, and uploaded in bands that each fit one request.

use x11rb::{
    protocol::xproto::{ConnectionExt as _, Drawable, Gcontext, ImageFormat, Rectangle},
    rust_connection::RustConnection,
};

use super::super::scale::PixelRepeat;
use crate::canvas::{Canvas, Rgba};

/// The bytes a `PutImage` request spends on its header rather than its pixel rows.
const PUT_IMAGE_HEADER_BYTES_MAX: usize = 64;

pub(super) fn put_bands(
    conn: &RustConnection,
    drawable: Drawable,
    graphics: Gcontext,
    max_request_bytes: usize,
    area: Rectangle,
    bgra: &[u8],
) -> anyhow::Result<()> {
    let width_px = area.width;
    let height_px = area.height;
    let row_bytes = usize::from(width_px) * 4;
    let rows_per_band =
        (max_request_bytes.saturating_sub(PUT_IMAGE_HEADER_BYTES_MAX) / row_bytes.max(1)).max(1);
    let height = usize::from(height_px);
    for top_row in (0..height).step_by(rows_per_band) {
        let band_rows = rows_per_band.min(height - top_row);
        let pixels = &bgra[top_row * row_bytes..(top_row + band_rows) * row_bytes];
        conn.put_image(
            ImageFormat::Z_PIXMAP,
            drawable,
            graphics,
            width_px,
            u16::try_from(band_rows)?,
            area.x,
            i16::try_from(i32::from(area.y) + i32::try_from(top_row)?)?,
            0,
            32,
            pixels,
        )?;
    }
    Ok(())
}

/// Converts straight RGBA into the premultiplied BGRA order a depth-32 X window composites.
pub(super) fn premultiplied_bgra(
    canvas: &Canvas,
    pixel_repeat: PixelRepeat,
    area: Rectangle,
    pixels: &mut Vec<u8>,
) -> anyhow::Result<()> {
    let left = usize::try_from(area.x)?;
    let top = usize::try_from(area.y)?;
    let width = usize::from(area.width);
    pixels.clear();
    for (y, row) in canvas
        .bytes()
        .chunks_exact(canvas.width_px() * 4)
        .skip(top)
        .take(usize::from(area.height))
        .enumerate()
    {
        let row = &row[left * 4..(left + width) * 4];
        let start = pixels.len();
        for (x, pixel) in row.as_chunks::<4>().0.iter().enumerate() {
            let alpha = pixel[3];
            let bgra = [
                premultiply(pixel[2], alpha),
                premultiply(pixel[1], alpha),
                premultiply(pixel[0], alpha),
                alpha,
            ];
            let x = i64::try_from(left + x)?;
            let repeat =
                usize::try_from(pixel_repeat.physical_px(x + 1) - pixel_repeat.physical_px(x))?;
            pixels.extend(std::iter::repeat_n(bgra, repeat).flatten());
        }
        let end = pixels.len();
        let y = i64::try_from(top + y)?;
        let repeat = pixel_repeat.physical_px(y + 1) - pixel_repeat.physical_px(y);
        for _ in 1..repeat {
            pixels.extend_from_within(start..end);
        }
    }
    Ok(())
}

/// `color` as the premultiplied pixel value core X drawing takes on a depth-32 window.
pub(super) fn argb_pixel(color: Rgba) -> u32 {
    u32::from_be_bytes([
        color.alpha,
        premultiply(color.red, color.alpha),
        premultiply(color.green, color.alpha),
        premultiply(color.blue, color.alpha),
    ])
}

pub(super) fn scaled_rect(rect: Rectangle, pixel_repeat: PixelRepeat) -> anyhow::Result<Rectangle> {
    let x = pixel_repeat.physical_px(i64::from(rect.x));
    let y = pixel_repeat.physical_px(i64::from(rect.y));
    Ok(Rectangle {
        x: i16::try_from(x)?,
        y: i16::try_from(y)?,
        width: u16::try_from(
            pixel_repeat.physical_px(i64::from(rect.x) + i64::from(rect.width)) - x,
        )?,
        height: u16::try_from(
            pixel_repeat.physical_px(i64::from(rect.y) + i64::from(rect.height)) - y,
        )?,
    })
}

pub(super) fn union_rects(left: Rectangle, right: Rectangle) -> Rectangle {
    let x = left.x.min(right.x);
    let y = left.y.min(right.y);
    Rectangle {
        x,
        y,
        width: (left.width + left.x.abs_diff(x)).max(right.width + right.x.abs_diff(x)),
        height: (left.height + left.y.abs_diff(y)).max(right.height + right.y.abs_diff(y)),
    }
}

fn premultiply(channel: u8, alpha: u8) -> u8 {
    let rounded = (u32::from(channel) * u32::from(alpha) + 127) / 255;
    u8::try_from(rounded).unwrap_or(u8::MAX)
}

#[cfg(test)]
mod tests {
    use super::{
        super::{
            input_shape::input_shape_rects,
            test_canvas::{canvas_with_opaque, covers},
        },
        *,
    };

    #[test]
    fn a_straight_alpha_pixel_becomes_premultiplied_bgra() -> anyhow::Result<()> {
        let mut canvas = Canvas::new(1, 1);
        canvas.fill_rect(
            0.0,
            0.0,
            1.0,
            1.0,
            Rgba {
                red: 255,
                green: 0,
                blue: 0,
                alpha: 128,
            },
        );

        let mut pixels = Vec::new();
        premultiplied_bgra(
            &canvas,
            PixelRepeat::One,
            Rectangle {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
            &mut pixels,
        )?;
        assert_eq!(pixels, [0, 0, 128, 128]);
        Ok(())
    }

    #[test]
    fn opaque_pixels_keep_their_channels_when_premultiplied() -> anyhow::Result<()> {
        let canvas = canvas_with_opaque(1, 1, |_, _| true);

        let mut pixels = Vec::new();
        premultiplied_bgra(
            &canvas,
            PixelRepeat::One,
            Rectangle {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
            &mut pixels,
        )?;
        assert_eq!(pixels, [0x57, 0x77, 0xd7, 255]);
        Ok(())
    }

    #[test]
    fn core_drawing_pixels_are_premultiplied_argb() {
        assert_eq!(argb_pixel(Rgba::rgb(0xcd, 0xd6, 0xf4)), 0xffcd_d6f4);
        assert_eq!(
            argb_pixel(Rgba {
                red: 255,
                green: 0,
                blue: 0,
                alpha: 128,
            }),
            0x8080_0000
        );
    }

    #[test]
    fn scaling_repeats_whole_pixels_and_preserves_transparency() -> anyhow::Result<()> {
        let mut canvas = canvas_with_opaque(4, 4, |x, y| x == y);
        canvas.fill_rect(2.0, 1.0, 3.0, 2.0, Rgba::rgb(255, 0, 0).faded(0.5));
        let mut original = Vec::new();
        let area = Rectangle {
            x: 1,
            y: 1,
            width: 2,
            height: 2,
        };
        premultiplied_bgra(&canvas, PixelRepeat::One, area, &mut original)?;
        assert_eq!(
            original,
            [
                0x57, 0x77, 0xd7, 255, 0, 0, 128, 128, 0, 0, 0, 0, 0x57, 0x77, 0xd7, 255
            ]
        );
        let mut scaled = Vec::new();
        for pixel_repeat in [PixelRepeat::Two, PixelRepeat::Three] {
            let factor = usize::try_from(pixel_repeat.physical_px(1))?;
            premultiplied_bgra(&canvas, pixel_repeat, area, &mut scaled)?;
            assert_eq!(scaled.len(), original.len() * factor * factor);
            for (index, pixel) in scaled.as_chunks::<4>().0.iter().enumerate() {
                let (x, y) = (index % (2 * factor), index / (2 * factor));
                let source = (y / factor * 2 + x / factor) * 4;
                assert_eq!(*pixel, original[source..source + 4]);
            }
        }
        Ok(())
    }

    #[test]
    fn fractional_scaling_aligns_partial_uploads_with_the_pixels_and_input_shape()
    -> anyhow::Result<()> {
        let canvas = canvas_with_opaque(5, 5, |x, y| x != 2 && y != 2);
        let pixel_repeat = PixelRepeat::OneAndHalf;
        let mut full = Vec::new();
        premultiplied_bgra(
            &canvas,
            pixel_repeat,
            Rectangle {
                x: 0,
                y: 0,
                width: 5,
                height: 5,
            },
            &mut full,
        )?;
        assert_eq!(full.len(), 7 * 7 * 4);
        let rects = input_shape_rects(&canvas)
            .unwrap()
            .into_iter()
            .map(|rect| scaled_rect(rect, pixel_repeat))
            .collect::<anyhow::Result<Vec<_>>>()?;
        for y in 0..7 {
            for x in 0..7 {
                assert_eq!(covers(&rects, x, y), full[(y * 7 + x) * 4 + 3] != 0);
            }
        }
        for area in [
            Rectangle {
                x: 1,
                y: 1,
                width: 2,
                height: 2,
            },
            Rectangle {
                x: 2,
                y: 0,
                width: 3,
                height: 5,
            },
        ] {
            let physical = scaled_rect(area, pixel_repeat)?;
            let mut partial = Vec::new();
            premultiplied_bgra(&canvas, pixel_repeat, area, &mut partial)?;
            assert_eq!(
                partial.len(),
                usize::from(physical.width) * usize::from(physical.height) * 4
            );
            for (index, pixel) in partial.as_chunks::<4>().0.iter().enumerate() {
                let x = usize::try_from(physical.x)? + index % usize::from(physical.width);
                let y = usize::try_from(physical.y)? + index / usize::from(physical.width);
                assert_eq!(*pixel, full[(y * 7 + x) * 4..(y * 7 + x + 1) * 4]);
            }
        }
        Ok(())
    }
}
