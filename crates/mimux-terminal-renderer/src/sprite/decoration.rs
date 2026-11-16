//! Underlines, strikethrough, overline, and cursors.
//!
//! Ported from Ghostty 1.4.0's `src/font/sprite/draw/special.zig` (see `LICENSE-GHOSTTY`).

use std::f64::consts::{FRAC_1_SQRT_2, PI};

use tiny_skia::LineCap;

use super::{
    canvas::{Canvas, Shade, SpritePath, signed},
    geometry::whole,
};
use crate::metrics::CellMetrics;

/// The top of an underline `thickness` pixels tall: it may hang below the cell, but never past
/// the canvas's bottom padding.
fn underline_top(canvas: &Canvas, metrics: &CellMetrics, thickness: u32) -> u32 {
    metrics.underline_position.min(
        canvas
            .height()
            .saturating_add(canvas.padding_y())
            .saturating_sub(thickness),
    )
}

pub(super) fn underline(canvas: &mut Canvas, metrics: &CellMetrics) {
    let y = underline_top(canvas, metrics, metrics.underline_thickness);
    let width = signed(canvas.width());
    canvas.fill_rect(
        0,
        signed(y),
        width,
        signed(metrics.underline_thickness),
        Shade::ON,
    );
}

/// Two lines one thickness above and below the single underline's position.
pub(super) fn underline_double(canvas: &mut Canvas, metrics: &CellMetrics) {
    let thickness = metrics.underline_thickness;
    let y = underline_top(canvas, metrics, thickness.saturating_mul(2));
    let width = signed(canvas.width());
    for top in [y.saturating_sub(thickness), y.saturating_add(thickness)] {
        canvas.fill_rect(0, signed(top), width, signed(thickness), Shade::ON);
    }
}

/// Round dots about √2 underline thicknesses wide, centered in equal parts of the cell.
pub(super) fn underline_dotted(canvas: &mut Canvas, metrics: &CellMetrics) {
    let width = f64::from(canvas.width());
    let height = f64::from(canvas.height());
    let position = f64::from(metrics.underline_position);
    let thickness = f64::from(metrics.underline_thickness);
    let radius = FRAC_1_SQRT_2 * thickness;
    let padding = f64::from(canvas.padding_y());
    let y = (position + 0.5 * thickness).min(height + padding - radius.ceil());
    // Space dots by their diameter where possible, but never closer than their radius or one
    // pixel, and draw at least one.
    let dot_count = (width / (4.0 * radius))
        .ceil()
        .min((width / (3.0 * radius)).floor())
        .min((width / (2.0 * radius + 1.0)).floor())
        .max(1.0);
    let spacing = width / dot_count;
    let mut path = SpritePath::default();
    let mut x = spacing / 2.0;
    for _ in 0..whole(dot_count) {
        path.circle(x, y, radius);
        x += spacing;
    }
    canvas.fill_path(path, Shade::ON);
}

pub(super) fn underline_dashed(canvas: &mut Canvas, metrics: &CellMetrics) {
    let y = underline_top(canvas, metrics, metrics.underline_thickness);
    let width = canvas.width();
    let dash_width = width / 3 + 1;
    let dash_count = width / dash_width + 1;
    for dash in (0..dash_count).step_by(2) {
        canvas.fill_rect(
            signed(dash * dash_width),
            signed(y),
            signed(dash_width),
            signed(metrics.underline_thickness),
            Shade::ON,
        );
    }
}

/// One wave cycle peaking at the cell's center, stroked with round caps.
pub(super) fn underline_curly(canvas: &mut Canvas, metrics: &CellMetrics) {
    let width = f64::from(canvas.width());
    let height = f64::from(canvas.height());
    let position = f64::from(metrics.underline_position);
    let thickness = f64::from(metrics.underline_thickness);
    let amplitude = width / PI;
    let padding = f64::from(canvas.padding_y());
    // The wave may reach a quarter cell below the cell, but not past the canvas.
    let top = position.min(height + padding - amplitude - thickness);
    let bottom = top + amplitude;
    // How far the control points pull toward the peaks.
    let curvature = 0.4;
    let center = 0.5 * width;
    let mut path = SpritePath::default();
    path.move_to(0.0, bottom);
    path.curve_to(
        center * curvature,
        bottom,
        center - center * curvature,
        top,
        center,
        top,
    );
    path.curve_to(
        center + center * curvature,
        top,
        width - center * curvature,
        bottom,
        width,
        bottom,
    );
    canvas.stroke_path(path, thickness, LineCap::Round);
}

pub(super) fn strikethrough(canvas: &mut Canvas, metrics: &CellMetrics) {
    let width = signed(canvas.width());
    canvas.fill_rect(
        0,
        signed(metrics.strikethrough_position),
        width,
        signed(metrics.strikethrough_thickness),
        Shade::ON,
    );
}

/// An overline that may rise into the padding above the cell, but not past it.
pub(super) fn overline(canvas: &mut Canvas, metrics: &CellMetrics) {
    let y = metrics.overline_position.max(-signed(canvas.padding_y()));
    let width = signed(canvas.width());
    canvas.fill_rect(0, y, width, signed(metrics.overline_thickness), Shade::ON);
}

pub(super) fn cursor_rect(canvas: &mut Canvas) {
    let (width, height) = (signed(canvas.width()), signed(canvas.height()));
    canvas.fill_rect(0, 0, width, height, Shade::ON);
}

pub(super) fn cursor_hollow_rect(canvas: &mut Canvas, metrics: &CellMetrics) {
    let (width, height) = (canvas.width(), canvas.height());
    let thickness = metrics.cursor_thickness;
    canvas.fill_rect(0, 0, signed(width), signed(height), Shade::ON);
    canvas.fill_rect(
        signed(thickness),
        signed(thickness),
        signed(width.saturating_sub(thickness.saturating_mul(2))),
        signed(height.saturating_sub(thickness.saturating_mul(2))),
        Shade::OFF,
    );
}

/// A bar centered on the cell's left edge; an odd pixel goes to the left.
pub(super) fn cursor_bar(canvas: &mut Canvas, metrics: &CellMetrics) {
    let thickness = metrics.cursor_thickness;
    let height = signed(canvas.height());
    let x = -signed(thickness.saturating_add(1) / 2);
    canvas.fill_rect(x, 0, signed(thickness), height, Shade::ON);
}

pub(super) fn cursor_underline(canvas: &mut Canvas, metrics: &CellMetrics) {
    let y = underline_top(canvas, metrics, metrics.underline_thickness);
    let width = signed(canvas.width());
    canvas.fill_rect(
        0,
        signed(y),
        width,
        signed(metrics.cursor_thickness),
        Shade::ON,
    );
}
