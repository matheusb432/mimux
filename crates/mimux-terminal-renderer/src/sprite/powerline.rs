//! The geometric Powerline and Powerline Extra symbols: U+E0B0 to U+E0BF, U+E0D2, and U+E0D4.
//!
//! Ported from Ghostty 1.4.0's `src/font/sprite/draw/powerline.zig` (see `LICENSE-GHOSTTY`).

use std::f64::consts::SQRT_2;

use tiny_skia::LineCap;

use super::{
    box_drawing::{
        light_diagonal_upper_left_to_lower_right, light_diagonal_upper_right_to_lower_left,
    },
    canvas::{Canvas, Shade, SpritePath},
    geometry::Thickness,
};
use crate::metrics::CellMetrics;

/// Control point distance, as a fraction of the radius, of a cubic approximating a quarter circle.
const ARC_CONTROL: f64 = (SQRT_2 - 1.0) * 4.0 / 3.0;

pub(super) fn draw(codepoint: u32, canvas: &mut Canvas, metrics: &CellMetrics) {
    let width = f64::from(canvas.width());
    let height = f64::from(canvas.height());
    match codepoint {
        0xE0B0 => canvas.triangle(
            [(0.0, 0.0), (width, height / 2.0), (0.0, height)],
            Shade::ON,
        ),
        0xE0B1 => right_angle(canvas, metrics),
        0xE0B2 => canvas.triangle(
            [(width, 0.0), (0.0, height / 2.0), (width, height)],
            Shade::ON,
        ),
        0xE0B3 => {
            right_angle(canvas, metrics);
            canvas.flip_horizontal();
        }
        0xE0B4 => canvas.fill_path(half_circle(width, height), Shade::ON),
        0xE0B5 => half_circle_outline(canvas, metrics, width, height),
        0xE0B6 => {
            canvas.fill_path(half_circle(width, height), Shade::ON);
            canvas.flip_horizontal();
        }
        0xE0B7 => {
            half_circle_outline(canvas, metrics, width, height);
            canvas.flip_horizontal();
        }
        0xE0B8 => canvas.triangle([(0.0, 0.0), (width, height), (0.0, height)], Shade::ON),
        0xE0B9 | 0xE0BF => light_diagonal_upper_left_to_lower_right(metrics, canvas),
        0xE0BA => canvas.triangle([(width, 0.0), (width, height), (0.0, height)], Shade::ON),
        0xE0BB | 0xE0BD => light_diagonal_upper_right_to_lower_left(metrics, canvas),
        0xE0BC => canvas.triangle([(0.0, 0.0), (width, 0.0), (0.0, height)], Shade::ON),
        0xE0BE => canvas.triangle([(0.0, 0.0), (width, 0.0), (width, height)], Shade::ON),
        0xE0D2 => notched_block(canvas, metrics, width, height),
        0xE0D4 => {
            notched_block(canvas, metrics, width, height);
            canvas.flip_horizontal();
        }
        _ => {}
    }
}

/// The outline of U+E0B0: two strokes meeting at the right edge's middle.
fn right_angle(canvas: &mut Canvas, metrics: &CellMetrics) {
    let width = f64::from(canvas.width());
    let height = f64::from(canvas.height());
    let mut path = SpritePath::default();
    path.move_to(0.0, 0.0);
    path.line_to(width, height / 2.0);
    path.line_to(0.0, height);
    canvas.stroke_path(
        path,
        f64::from(Thickness::Light.pixels(metrics.box_thickness)),
        LineCap::Butt,
    );
}

/// The right half of a circle as tall as the cell, or of a stadium when the cell is taller than
/// twice its width; the path is open along the left edge.
fn half_circle(width: f64, height: f64) -> SpritePath {
    let radius = width.min(height / 2.0);
    let control = radius * ARC_CONTROL;
    let mut path = SpritePath::default();
    path.move_to(0.0, 0.0);
    path.curve_to(control, 0.0, radius, radius - control, radius, radius);
    path.line_to(radius, height - radius);
    path.curve_to(
        radius,
        height - radius + control,
        control,
        height,
        0.0,
        height,
    );
    path
}

/// The outline of [`half_circle`]. A pixel of horizontal line leads into and out of the curves,
/// so the inset stroke ends square against the left edge rather than on the curves' slight
/// slopes.
fn half_circle_outline(canvas: &mut Canvas, metrics: &CellMetrics, width: f64, height: f64) {
    let radius = width.min(height / 2.0);
    let control = radius * ARC_CONTROL;
    let mut path = SpritePath::default();
    path.move_to(0.0, 0.0);
    path.line_to(1.0, 0.0);
    path.curve_to(control, 0.0, radius, radius - control, radius, radius);
    path.line_to(radius, height - radius);
    path.curve_to(
        radius,
        height - radius + control,
        control,
        height,
        1.0,
        height,
    );
    path.line_to(0.0, height);
    canvas.inner_stroke_path(path, f64::from(metrics.box_thickness));
}

/// U+E0D2: the cell filled but for a band along its middle that opens into a wedge at the right
/// edge.
fn notched_block(canvas: &mut Canvas, metrics: &CellMetrics, width: f64, height: f64) {
    let thick = f64::from(metrics.box_thickness);
    for (edge, inner) in [
        (0.0, height / 2.0 - thick / 2.0),
        (height, height / 2.0 + thick / 2.0),
    ] {
        let mut path = SpritePath::default();
        path.move_to(0.0, edge);
        path.line_to(width, edge);
        path.line_to(width / 2.0, inner);
        path.line_to(0.0, inner);
        path.close();
        canvas.fill_path(path, Shade::ON);
    }
}
