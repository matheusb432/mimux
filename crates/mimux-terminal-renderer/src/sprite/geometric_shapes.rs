//! The corner triangles of Geometric Shapes: U+25E2 to U+25E5, U+25F8 to U+25FA, and U+25FF.
//!
//! Ported from Ghostty 1.4.0's `src/font/sprite/draw/geometric_shapes.zig` (see
//! `LICENSE-GHOSTTY`).

use super::{
    canvas::{Canvas, Shade, SpritePath},
    geometry::{Corner, Thickness},
};
use crate::metrics::CellMetrics;

pub(super) fn draw(codepoint: u32, canvas: &mut Canvas, metrics: &CellMetrics) {
    match codepoint {
        0x25E2 => corner_triangle_shade(metrics, canvas, Corner::BottomRight, Shade::ON),
        0x25E3 => corner_triangle_shade(metrics, canvas, Corner::BottomLeft, Shade::ON),
        0x25E4 => corner_triangle_shade(metrics, canvas, Corner::TopLeft, Shade::ON),
        0x25E5 => corner_triangle_shade(metrics, canvas, Corner::TopRight, Shade::ON),
        0x25F8 => corner_triangle_outline(metrics, canvas, Corner::TopLeft),
        0x25F9 => corner_triangle_outline(metrics, canvas, Corner::TopRight),
        0x25FA => corner_triangle_outline(metrics, canvas, Corner::BottomLeft),
        0x25FF => corner_triangle_outline(metrics, canvas, Corner::BottomRight),
        _ => {}
    }
}

/// The triangle filling the half of the cell at `corner`.
fn corner_triangle(metrics: &CellMetrics, corner: Corner) -> SpritePath {
    let width = f64::from(metrics.cell_width);
    let height = f64::from(metrics.cell_height);
    let points = match corner {
        Corner::TopLeft => [(0.0, 0.0), (0.0, height), (width, 0.0)],
        Corner::TopRight => [(0.0, 0.0), (width, height), (width, 0.0)],
        Corner::BottomLeft => [(0.0, 0.0), (0.0, height), (width, height)],
        Corner::BottomRight => [(0.0, height), (width, height), (width, 0.0)],
    };
    let mut path = SpritePath::default();
    for (x, y) in points {
        path.line_to(x, y);
    }
    path.close();
    path
}

pub(super) fn corner_triangle_shade(
    metrics: &CellMetrics,
    canvas: &mut Canvas,
    corner: Corner,
    shade: u8,
) {
    canvas.fill_path(corner_triangle(metrics, corner), shade);
}

fn corner_triangle_outline(metrics: &CellMetrics, canvas: &mut Canvas, corner: Corner) {
    canvas.inner_stroke_path(
        corner_triangle(metrics, corner),
        f64::from(Thickness::Light.pixels(metrics.box_thickness)),
    );
}
